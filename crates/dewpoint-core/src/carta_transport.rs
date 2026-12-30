//! Telemetry-only CARTA control surface, not a zero-write BLE link. Subscription
//! changes CCCD state; the only application command is the existing UTC clock-sync
//! handshake (0xdd) after subscription. No heater, settings, LED, pairing probe,
//! session or firmware commands are exposed.
use crate::{
    ble::map_ble_error,
    carta_log::{brief, record, Event},
    carta_protocol::{self, Telemetry},
    error::CoreError,
};
use btleplug::{
    api::{CharPropFlags, Characteristic, Peripheral as _, Service, ValueNotification, WriteType},
    platform::Peripheral,
};
use futures::{future::{Fuse, FusedFuture}, FutureExt, Stream, StreamExt};
use std::future::Future;
use std::time::{Duration, Instant};
use tokio::{
    sync::{oneshot, watch},
    task::JoinHandle,
    time::{timeout, MissedTickBehavior},
};
use uuid::Uuid;

const OP_TIMEOUT: Duration = Duration::from_secs(5);
const CHECK_INTERVAL: Duration = Duration::from_millis(1500);
// Bound the number of ready frames inspected before applying a failed probe.
// An endless malformed stream must not starve link health or Stop.
const READY_STATUS_BUDGET: usize = 16;
const READ_FALLBACK_INTERVAL: Duration = Duration::from_secs(2);
const READ_FALLBACK_ATTEMPTS: usize = 3;

/// Connected means the verified transport is up, not that fresh status has arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CartaMonitorState {
    pub connected: bool,
    pub telemetry: Option<Telemetry>,
    pub received_at: Option<Instant>,
}

impl CartaMonitorState {
    fn waiting() -> Self {
        Self {
            connected: true,
            telemetry: None,
            received_at: None,
        }
    }

    fn accept(&mut self, value: &[u8], received_at: Instant) -> bool {
        let Ok(telemetry) = carta_protocol::parse_status(value) else {
            return false;
        };
        self.telemetry = Some(telemetry);
        self.received_at = Some(received_at);
        true
    }

    fn mark_disconnected(&mut self) {
        self.connected = false;
        self.telemetry = None;
        self.received_at = None;
    }
}

/// Owns one monitor task; dropping signals it to unsubscribe and disconnect.
/// Explicit disconnect waits for owned cleanup before another transport starts.
pub struct CartaMonitor {
    pub name: String,
    pub model_hint: Option<String>,
    state: watch::Receiver<CartaMonitorState>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl CartaMonitor {
    #[cfg(test)]
    pub(crate) fn fixture() -> (Self, oneshot::Receiver<()>) {
        let (stop, stopped) = oneshot::channel();
        let monitor = Self {
            name: "Fixture".into(),
            model_hint: None,
            state: watch::channel(CartaMonitorState::waiting()).1,
            stop: Some(stop),
            task: None,
        };
        (monitor, stopped)
    }

    #[cfg(test)]
    pub(crate) fn fixture_with_cleanup(task: JoinHandle<()>) -> (Self, oneshot::Receiver<()>) {
        let (mut monitor, stopped) = Self::fixture();
        monitor.task = Some(task);
        (monitor, stopped)
    }

    pub fn subscribe(&self) -> watch::Receiver<CartaMonitorState> {
        self.state.clone()
    }

    pub async fn disconnect(mut self) {
        self.signal_stop();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }

    fn signal_stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

impl Drop for CartaMonitor {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

async fn bounded<T>(
    f: impl std::future::Future<Output = Result<T, btleplug::Error>>,
) -> Result<T, CoreError> {
    timeout(OP_TIMEOUT, f)
        .await
        .map_err(|_| CoreError::Timeout)?
        .map_err(map_ble_error)
}

/// A connection and its exact notification characteristic are owned only after
/// successful platform operations. This guard covers error and cancellation paths.
struct OwnedConnection {
    peripheral: Option<Peripheral>,
    notification: Option<Characteristic>,
}

impl OwnedConnection {
    fn new(peripheral: Peripheral) -> Self {
        Self {
            peripheral: Some(peripheral),
            notification: None,
        }
    }

    async fn cleanup(&mut self) {
        if let Some(p) = self.peripheral.take() {
            cleanup(p, self.notification.take()).await;
        }
    }
}

impl Drop for OwnedConnection {
    fn drop(&mut self) {
        if let Some(p) = self.peripheral.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(cleanup(p, self.notification.take()));
            }
        }
    }
}

async fn cleanup(peripheral: Peripheral, notification: Option<Characteristic>) {
    if let Some(ch) = notification {
        let _ = bounded(peripheral.unsubscribe(&ch)).await;
    }
    let _ = bounded(peripheral.disconnect()).await;
}

fn exact_channel(services: impl IntoIterator<Item = Service>) -> Result<Characteristic, CoreError> {
    let service = crate::protocol::uuid(carta_protocol::SERVICE_UUID);
    let notify = crate::protocol::uuid(carta_protocol::NOTIFY_UUID);
    let mut found = None;
    for svc in services {
        // Do not route an ambiguous table containing other supported control protocols.
        if [
            crate::protocol::SVC_LORAX,
            crate::protocol::SVC_LEGACY,
            crate::protocol::SVC_PUP,
        ]
        .iter()
        .any(|known| svc.uuid == crate::protocol::uuid(known))
        {
            return Err(CoreError::Unsupported("Ambiguous BLE service table".into()));
        }
        if svc.uuid != service {
            if svc.characteristics.iter().any(|ch| ch.uuid == notify) {
                return Err(CoreError::Unsupported(
                    "CARTA notification UUID under unexpected service".into(),
                ));
            }
            continue;
        }
        for ch in svc.characteristics {
            if ch.uuid != notify {
                continue;
            }
            if ch.service_uuid != service
                || found.is_some()
                || !ch
                    .properties
                    .intersects(CharPropFlags::NOTIFY | CharPropFlags::INDICATE)
            {
                return Err(CoreError::Unsupported(
                    "Invalid CARTA notification characteristic".into(),
                ));
            }
            found = Some(ch);
        }
    }
    found.ok_or_else(|| {
        CoreError::Unsupported("CARTA status service/notification characteristic missing".into())
    })
}

fn exact_write_channel(services: impl IntoIterator<Item = Service>) -> Result<Characteristic, CoreError> {
    let service = crate::protocol::uuid(carta_protocol::SERVICE_UUID);
    let write = crate::protocol::uuid(carta_protocol::WRITE_UUID);
    let mut found = None;
    for svc in services {
        if svc.uuid != service {
            continue;
        }
        for ch in svc.characteristics {
            if ch.uuid != write {
                continue;
            }
            if ch.service_uuid != service
                || found.is_some()
                || !ch
                    .properties
                    .intersects(CharPropFlags::WRITE_WITHOUT_RESPONSE | CharPropFlags::WRITE)
            {
                return Err(CoreError::Unsupported("Invalid CARTA write characteristic".into()));
            }
            found = Some(ch);
        }
    }
    found.ok_or_else(|| CoreError::Unsupported("CARTA write characteristic missing".into()))
}

async fn handshake(peripheral: &Peripheral, write: &Characteristic) -> Result<(), CoreError> {
    use chrono::{Datelike, Timelike};
    let now = chrono::Utc::now();
    let frame = carta_protocol::time_sync_utc(
        now.year().clamp(0, i32::from(u16::MAX)) as u16,
        now.month() as u8,
        now.day() as u8,
        now.hour() as u8,
        now.minute() as u8,
    );
    let write_type = if write.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE) {
        WriteType::WithoutResponse
    } else {
        WriteType::WithResponse
    };
    bounded(peripheral.write(write, &frame, write_type)).await.map(|_| ())
}

fn status_notification(state: &mut CartaMonitorState, uuid: Uuid, bytes: &[u8]) -> bool {
    uuid == crate::protocol::uuid(carta_protocol::NOTIFY_UUID)
        && state.accept(bytes, Instant::now())
}

fn observe_monitor_notification(
    n: ValueNotification, service: Uuid, state: &mut CartaMonitorState,
    first_other: &mut bool, first_malformed: &mut bool, status_count: &mut u8,
) -> bool {
    if n.service_uuid != service { return false; }
    let previous = state.received_at;
    if status_notification(state, n.uuid, &n.value) {
        *status_count = (*status_count).saturating_add(1);
        if *status_count == 1 {
            record(Event::FirstStatus);
        } else if *status_count == 2 {
            record(Event::Streaming);
        } else if previous.is_some_and(|time| time.elapsed() >= Duration::from_secs(4)) {
            record(Event::StatusResumed);
        }
        return true;
    }
    if n.uuid == crate::protocol::uuid(carta_protocol::NOTIFY_UUID) {
        if n.value.first() == Some(&0x99) {
            if std::mem::take(first_malformed) { record(Event::MalformedStatus); }
        } else if std::mem::take(first_other) {
            record(Event::OtherNotification);
        }
    }
    false
}

async fn monitor_stream<F>(
    mut stream: impl Stream<Item = ValueNotification> + Unpin,
    tx: watch::Sender<CartaMonitorState>,
    mut stop_rx: oneshot::Receiver<()>,
    check_link: impl Fn() -> F,
    fallback: impl Future<Output = Result<Vec<u8>, CoreError>>,
    check_interval: Duration,
) where
    F: Future<Output = Result<bool, CoreError>>,
{
    let mut state = CartaMonitorState::waiting();
    let mut check =
        tokio::time::interval_at(tokio::time::Instant::now() + check_interval, check_interval);
    check.set_missed_tick_behavior(MissedTickBehavior::Delay);
    // Health checks may await OS GATT work. Poll them beside the stream,
    // rather than blocking notification receipt (and its freshness timestamp).
    let probe = Fuse::<F>::terminated();
    tokio::pin!(probe);
    let mut status_epoch = 0u64;
    let mut probe_epoch = 0u64;
    let service = crate::protocol::uuid(carta_protocol::SERVICE_UUID);
    let mut misses = 0;
    let mut first_other = true;
    let mut first_malformed = true;
    let mut status_count = 0u8;
    let fallback = fallback.fuse();
    tokio::pin!(fallback);
    'monitor: loop {
        tokio::select! {
            biased;
            _ = &mut stop_rx => break,
            _ = tx.closed() => break,
            _ = check.tick(), if probe.is_terminated() => {
                probe_epoch = status_epoch;
                probe.set(check_link().fuse());
            }
            result = &mut probe => {
                if matches!(result, Ok(true)) {
                    misses = 0;
                } else if probe_epoch == status_epoch {
                    // A newer valid status is stronger evidence of current
                    // receipt than a delayed health probe begun before it.
                    // If completion and receipt are ready together, consume
                    // a bounded ready prefix so the valid status wins. Never
                    // wait here or let malformed traffic starve health/Stop.
                    for _ in 0..READY_STATUS_BUDGET {
                        match stream.next().now_or_never() {
                            Some(Some(n)) => {
                                if observe_monitor_notification(n, service, &mut state,
                                    &mut first_other, &mut first_malformed, &mut status_count)
                                {
                                    misses = 0;
                                    status_epoch = status_epoch.wrapping_add(1);
                                    fallback.set(Fuse::terminated());
                                    tx.send_replace(state.clone());
                                    break;
                                }
                            }
                            Some(None) => { record(Event::StreamEnded); break 'monitor; }
                            None => break,
                        }
                    }
                    if probe_epoch == status_epoch {
                        misses += 1;
                        if misses >= 2 { record(Event::LinkLost); break; }
                    }
                }
            }
            notification = stream.next() => {
                let Some(n) = notification else { record(Event::StreamEnded); break };
                if observe_monitor_notification(n, service, &mut state,
                    &mut first_other, &mut first_malformed, &mut status_count)
                {
                    misses = 0;
                    status_epoch = status_epoch.wrapping_add(1);
                    fallback.set(Fuse::terminated());
                    tx.send_replace(state.clone());
                }
            }
            result = &mut fallback => {
                match result {
                    Ok(bytes) if state.accept(&bytes, Instant::now()) => {
                        misses = 0;
                        status_epoch = status_epoch.wrapping_add(1);
                        record(Event::ReadStatus);
                        tx.send_replace(state.clone());
                    }
                    Ok(_) => record(Event::ReadNoStatus),
                    Err(err) => record(Event::ReadFailed(brief(err.to_string()))),
                }
            }
        }
    }
    state.mark_disconnected();
    tx.send_replace(state);
}

/// Receives the exact registered candidate selected by the UI. The advertisement
/// alone does not authorize anything: discovery must identify the status channel.
pub(crate) async fn connect(
    peripheral: Peripheral,
    name: String,
    model_hint: Option<String>,
) -> Result<CartaMonitor, CoreError> {
    for attempt in 0..2 {
        if bounded(peripheral.is_connected())
            .await
            .inspect_err(|err| record(Event::LinkFailed(brief(err.to_string()))))?
        {
            record(Event::LinkBusy);
            return Err(CoreError::Ble(
                "CARTA is already connected. Disconnect the other app and try again.".into(),
            ));
        }
        record(Event::LinkAttempt);
        match peripheral
            .connect_with_timeout(Duration::from_secs(12))
            .await
        {
            Ok(()) => break,
            Err(_) if attempt == 0 => {
                record(Event::LinkRetry);
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
            Err(err) => {
                record(Event::LinkFailed(brief(err.to_string())));
                return Err(map_ble_error(err));
            }
        }
    }
    record(Event::Connected);
    let mut owned = OwnedConnection::new(peripheral.clone());
    let result = async {
        peripheral
            .discover_services_with_timeout(Duration::from_secs(12))
            .await
            .inspect_err(|err| record(Event::DiscoveryFailed(brief(err.to_string()))))
            .map_err(map_ble_error)?;
        let characteristic = exact_channel(peripheral.services())
            .inspect_err(|err| record(Event::ChannelRejected(brief(err.to_string()))))?;
        let stream = bounded(peripheral.notifications())
            .await
            .inspect_err(|err| record(Event::StreamFailed(brief(err.to_string()))))?;
        owned.notification = Some(characteristic.clone());
        bounded(peripheral.subscribe(&characteristic))
            .await
            .inspect_err(|err| record(Event::SubscribeFailed(brief(err.to_string()))))?;
        record(Event::Subscribed);
        match exact_write_channel(peripheral.services()) {
            Ok(write) => match handshake(&peripheral, &write).await {
                Ok(()) => record(Event::HandshakeSent),
                Err(err) => record(Event::HandshakeFailed(brief(err.to_string()))),
            },
            Err(err) => record(Event::HandshakeFailed(brief(err.to_string()))),
        }
        Ok::<_, CoreError>((stream, characteristic))
    }
    .await;
    let (stream, characteristic) = match result {
        Ok(value) => value,
        Err(err) => {
            owned.cleanup().await;
            return Err(err);
        }
    };

    let (tx, rx) = watch::channel(CartaMonitorState::waiting());
    let (stop_tx, stop_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let read = async {
            if !characteristic.properties.contains(CharPropFlags::READ) {
                return std::future::pending().await;
            }
            for _ in 0..READ_FALLBACK_ATTEMPTS {
                tokio::time::sleep(READ_FALLBACK_INTERVAL).await;
                record(Event::ReadFallback);
                match bounded(peripheral.read(&characteristic)).await {
                    Ok(bytes) if carta_protocol::parse_status(&bytes).is_ok() => return Ok(bytes),
                    Ok(_) => record(Event::ReadNoStatus),
                    Err(err) => record(Event::ReadFailed(brief(err.to_string()))),
                }
            }
            std::future::pending::<Result<Vec<u8>, CoreError>>().await
        };
        monitor_stream(
            stream,
            tx,
            stop_rx,
            || bounded(peripheral.is_connected()),
            read,
            CHECK_INTERVAL,
        )
        .await;
        owned.cleanup().await;
        record(Event::Closed);
    });
    Ok(CartaMonitor {
        name,
        model_hint,
        state: rx,
        stop: Some(stop_tx),
        task: Some(task),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn characteristic(service: Uuid, uuid: Uuid, properties: CharPropFlags) -> Characteristic {
        Characteristic {
            uuid,
            service_uuid: service,
            properties,
            descriptors: BTreeSet::new(),
        }
    }

    fn service(uuid: Uuid, characteristics: Vec<Characteristic>) -> Service {
        Service {
            uuid,
            primary: true,
            characteristics: characteristics.into_iter().collect(),
        }
    }

    #[test]
    fn only_exact_status_service_and_characteristic_are_admitted() {
        let svc = crate::protocol::uuid(carta_protocol::SERVICE_UUID);
        let notify = crate::protocol::uuid(carta_protocol::NOTIFY_UUID);
        let unexpected = Uuid::nil();
        let exact = characteristic(svc, notify, CharPropFlags::READ | CharPropFlags::NOTIFY);
        assert_eq!(
            exact_channel([service(svc, vec![exact.clone()])]).unwrap(),
            exact
        );
        assert!(exact_channel([service(
            unexpected,
            vec![characteristic(unexpected, notify, CharPropFlags::NOTIFY)]
        )])
        .is_err());
        assert!(exact_channel([service(
            svc,
            vec![characteristic(svc, notify, CharPropFlags::WRITE)]
        )])
        .is_err());
        assert!(exact_channel([service(
            svc,
            vec![characteristic(unexpected, notify, CharPropFlags::NOTIFY)]
        )])
        .is_err());
        assert!(exact_channel([service(svc, vec![])]).is_err());
        assert!(exact_channel([
            service(svc, vec![exact]),
            service(crate::protocol::uuid(crate::protocol::SVC_LORAX), vec![])
        ])
        .is_err());
    }

    #[test]
    fn only_exact_write_characteristic_is_admitted_for_handshake() {
        let svc = crate::protocol::uuid(carta_protocol::SERVICE_UUID);
        let write = crate::protocol::uuid(carta_protocol::WRITE_UUID);
        let unexpected = Uuid::nil();
        let exact = characteristic(svc, write, CharPropFlags::READ | CharPropFlags::WRITE_WITHOUT_RESPONSE);
        assert_eq!(exact_write_channel([service(svc, vec![exact.clone()])]).unwrap(), exact);
        assert!(exact_write_channel([service(svc, vec![characteristic(svc, write, CharPropFlags::READ)])]).is_err());
        assert!(exact_write_channel([service(unexpected, vec![characteristic(unexpected, write, CharPropFlags::WRITE)])]).is_err());
        assert!(exact_write_channel([service(svc, vec![characteristic(unexpected, write, CharPropFlags::WRITE)])]).is_err());
        assert!(exact_write_channel([service(svc, vec![exact.clone(), characteristic(svc, write, CharPropFlags::WRITE)])]).is_err());
        assert_eq!(
            exact_write_channel([service(svc, vec![characteristic(svc, write, CharPropFlags::WRITE)])]).unwrap().properties,
            CharPropFlags::WRITE
        );
        assert!(exact_write_channel([service(svc, vec![])]).is_err());
    }

    #[test]
    fn malformed_and_foreign_notifications_do_not_refresh_status() {
        let notify = crate::protocol::uuid(carta_protocol::NOTIFY_UUID);
        let packet = [
            0x99, 20, 0x40, 0x22, 0x13, 42, 0, 25, 0, 100, 1, 0, 84, 0, 30, 60, 1, 0, 0, 0x99,
        ];
        let mut state = CartaMonitorState::waiting();
        assert!(!status_notification(&mut state, Uuid::nil(), &packet));
        assert!(state.received_at.is_none());
        assert!(status_notification(&mut state, notify, &packet));
        let latest = state.clone();
        assert!(!status_notification(&mut state, notify, &packet[..19]));
        assert_eq!(state, latest);
        state.mark_disconnected();
        assert!(!state.connected);
        assert!(state.received_at.is_none());
        assert!(state.telemetry.is_none());
    }
}

#[cfg(test)]
mod monitor_replay_tests {
    use super::*;
    use futures::channel::mpsc;

    fn notification() -> ValueNotification {
        ValueNotification {
            service_uuid: crate::protocol::uuid(carta_protocol::SERVICE_UUID),
            uuid: crate::protocol::uuid(carta_protocol::NOTIFY_UUID),
            value: vec![
                0x99, 20, 0x40, 0x22, 0x11, 0, 0, 25, 0, 165, 0, 230, 82, 88, 180, 60, 1, 32, 239,
                0x99,
            ],
        }
    }

    #[tokio::test]
    async fn replay_filters_other_services_and_cancels_slow_read_on_first_status() {
        let (feed, stream) = mpsc::unbounded();
        let (read_tx, read_rx) = oneshot::channel();
        let (_stop, stop_rx) = oneshot::channel();
        let (tx, mut rx) = watch::channel(CartaMonitorState::waiting());
        let task = tokio::spawn(monitor_stream(
            stream,
            tx,
            stop_rx,
            || async { Ok(true) },
            async move { read_rx.await.map_err(|_| CoreError::Interrupted) },
            CHECK_INTERVAL,
        ));
        let mut foreign = notification();
        foreign.service_uuid = Uuid::nil();
        feed.unbounded_send(foreign).unwrap();
        let mut broken = notification();
        broken.value.pop();
        feed.unbounded_send(broken).unwrap();
        let mut other = notification();
        other.value[0] = 0xaa;
        feed.unbounded_send(other).unwrap();
        tokio::task::yield_now().await;
        assert!(!rx.has_changed().unwrap());
        feed.unbounded_send(notification()).unwrap();
        timeout(Duration::from_secs(1), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert!(read_tx.send(notification().value).is_err());
        assert_eq!(rx.borrow().telemetry.as_ref().unwrap().battery_percent, Some(82));
        let mut second = notification();
        second.value[12] = 81;
        feed.unbounded_send(second).unwrap();
        timeout(Duration::from_secs(1), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rx.borrow().telemetry.as_ref().unwrap().battery_percent, Some(81));
        drop(feed);
        timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(!rx.borrow().connected);
        assert!(rx.borrow().telemetry.is_none());
    }

    struct ProbeFixture {
        feed: mpsc::UnboundedSender<ValueNotification>,
        stop: oneshot::Sender<()>,
        rx: watch::Receiver<CartaMonitorState>,
        probes: tokio::sync::mpsc::UnboundedReceiver<oneshot::Sender<Result<bool, CoreError>>>,
        task: JoinHandle<()>,
    }

    fn probe_fixture() -> ProbeFixture {
        let (feed, stream) = mpsc::unbounded();
        let (stop, stop_rx) = oneshot::channel();
        let (tx, rx) = watch::channel(CartaMonitorState::waiting());
        let (probe_tx, probes) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(monitor_stream(
            stream, tx, stop_rx,
            move || {
                let (reply, result) = oneshot::channel();
                let _ = probe_tx.send(reply);
                async move { result.await.unwrap_or(Err(CoreError::Interrupted)) }
            },
            std::future::pending::<Result<Vec<u8>, CoreError>>(),
            Duration::from_millis(10),
        ));
        ProbeFixture { feed, stop, rx, probes, task }
    }

    #[tokio::test]
    async fn pending_health_probe_does_not_stall_status_or_monitor_stop() {
        let ProbeFixture { feed, stop, mut rx, mut probes, task } = probe_fixture();
        let pending = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        // Keep the health probe blocked. Actual data and stop must not wait for
        // a health response or be stamped afresh after its eventual timeout.
        let arrival = Instant::now();
        feed.unbounded_send(notification()).unwrap();
        timeout(Duration::from_secs(1), rx.changed()).await.unwrap().unwrap();
        assert!(rx.borrow().received_at.is_some_and(|at| at >= arrival));
        assert_eq!(rx.borrow().telemetry.as_ref().unwrap().battery_percent, Some(82));
        stop.send(()).unwrap();
        timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
        assert!(pending.send(Ok(true)).is_err(), "pending health probe must be dropped");
        assert!(!rx.borrow().connected);
        assert!(rx.borrow().received_at.is_none());
    }

    #[tokio::test]
    async fn delayed_health_failure_cannot_cancel_newer_valid_status() {
        let ProbeFixture { feed, stop: _stop, mut rx, mut probes, task } = probe_fixture();
        let first = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        first.send(Ok(false)).unwrap();
        let second = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        feed.unbounded_send(notification()).unwrap();
        timeout(Duration::from_secs(1), rx.changed()).await.unwrap().unwrap();
        let status = rx.borrow().clone();
        assert!(status.connected && status.telemetry.is_some());
        second.send(Ok(false)).unwrap(); // stale: began before valid status
        let third = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        third.send(Ok(false)).unwrap();
        let fourth = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        assert_eq!(*rx.borrow(), status, "stale health result must not count against newer receipt");
        fourth.send(Ok(false)).unwrap(); // two real misses without newer evidence
        timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
        assert!(!rx.borrow().connected);
        assert!(rx.borrow().telemetry.is_none());
    }

    #[tokio::test]
    async fn simultaneous_valid_status_wins_over_second_health_miss() {
        let ProbeFixture { feed, stop, mut rx, mut probes, task } = probe_fixture();
        let first = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        first.send(Ok(false)).unwrap();
        let second = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        let mut foreign = notification();
        foreign.service_uuid = Uuid::nil();
        feed.unbounded_send(foreign).unwrap();
        feed.unbounded_send(notification()).unwrap();
        // Both the stream and the failing probe are ready before yielding.
        second.send(Ok(false)).unwrap();
        timeout(Duration::from_secs(1), rx.changed()).await.unwrap().unwrap();
        assert!(rx.borrow().connected && rx.borrow().telemetry.is_some());
        stop.send(()).unwrap();
        timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn ready_invalid_notifications_do_not_starve_health_failure() {
        let ProbeFixture { feed, stop: _stop, rx, mut probes, task } = probe_fixture();
        let first = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        first.send(Ok(false)).unwrap();
        let second = timeout(Duration::from_secs(1), probes.recv()).await.unwrap().unwrap();
        let mut malformed = notification();
        malformed.value.pop();
        for _ in 0..(READY_STATUS_BUDGET + 1) {
            feed.unbounded_send(malformed.clone()).unwrap();
        }
        second.send(Ok(false)).unwrap();
        timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
        assert!(!rx.borrow().connected);
        assert!(rx.borrow().telemetry.is_none());
    }

    #[tokio::test]
    async fn failed_read_fallback_keeps_monitor_waiting_for_notifications() {
        let (feed, stream) = mpsc::unbounded();
        let (stop, stop_rx) = oneshot::channel();
        let (tx, mut rx) = watch::channel(CartaMonitorState::waiting());
        let task = tokio::spawn(monitor_stream(
            stream,
            tx,
            stop_rx,
            || async { Ok(true) },
            async { Err::<Vec<u8>, CoreError>(CoreError::Timeout) },
            CHECK_INTERVAL,
        ));
        tokio::task::yield_now().await;
        assert!(!rx.has_changed().unwrap());
        feed.unbounded_send(notification()).unwrap();
        timeout(Duration::from_secs(1), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rx.borrow().telemetry.as_ref().unwrap().battery_percent, Some(82));
        stop.send(()).unwrap();
        timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(!rx.borrow().connected);
    }

    #[tokio::test]
    async fn read_fallback_yields_to_fresh_notification_and_stop() {
        let (feed, stream) = mpsc::unbounded();
        let (stop, stop_rx) = oneshot::channel();
        let (tx, mut rx) = watch::channel(CartaMonitorState::waiting());
        let task = tokio::spawn(monitor_stream(
            stream,
            tx,
            stop_rx,
            || async { Ok(true) },
            async { Ok(notification().value) },
            CHECK_INTERVAL,
        ));
        timeout(Duration::from_secs(1), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rx.borrow().telemetry.as_ref().unwrap().charging, Some(true));
        let mut unplugged = notification();
        unplugged.value[16] = 0;
        feed.unbounded_send(unplugged).unwrap();
        timeout(Duration::from_secs(1), rx.changed())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rx.borrow().telemetry.as_ref().unwrap().charging, Some(false));
        stop.send(()).unwrap();
        timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(!rx.borrow().connected);
    }
}
