use crate::core_bridge::{ActionEvidence, ActionId, ActionOutcome, CommandAckTiming};
use crate::{DIM, MUTED, Palette, TEXT, ca, label, panel, pill};
use dewpoint_core::snapshot::{ConnStatus, Snapshot, TemperatureCadence};
use rune::{El, col, el, row};
use std::{
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};

/// This is a bounded, in-memory host timing ledger, not device telemetry or
/// sensor rate. It neither dispatches operations nor persists identifiers.
const HISTORY_LIMIT: usize = 60;
const GRAPH_LIMIT: usize = 12;
const STALE_THRESHOLD_MS: u64 = 4000;

#[derive(Debug, Default)]
pub struct DiagnosticsHistory {
    epoch: Option<u64>,
    last_sequence: Option<u64>,
    measurements: VecDeque<TemperatureCadence>,
    command_acks: VecDeque<CommandAckTiming>,
    last_command_id: Option<ActionId>,
}

impl DiagnosticsHistory {
    pub fn observe(&mut self, snapshot: &Snapshot, live_owned: bool) {
        let Some(epoch) = physical_epoch(snapshot, live_owned) else {
            *self = Self::default();
            return;
        };
        if self.epoch != Some(epoch) {
            *self = Self {
                epoch: Some(epoch),
                ..Default::default()
            };
        }
        let l = &snapshot.live;
        if l.stale || l.updated_ms == 0 {
            return;
        }
        let (Some(sequence), Some(cadence)) = (l.temp_display_sequence, &l.temp_cadence) else {
            return;
        };
        if cadence.received_unix_ms == 0 || sequence == 0 {
            return;
        }
        if self
            .last_sequence
            .is_some_and(|previous| sequence <= previous)
        {
            // A later publication may complete the same poll. Do not add
            // another observation, but fill in the real completed cycle time.
            if self.last_sequence == Some(sequence)
                && let Some(last) = self.measurements.back_mut()
                && last.received_unix_ms == cadence.received_unix_ms
                && last.poll_cycle_ms.is_none()
            {
                last.poll_cycle_ms = cadence.poll_cycle_ms;
            }
            return;
        }
        self.last_sequence = Some(sequence);
        if self.measurements.len() == HISTORY_LIMIT {
            self.measurements.pop_front();
        }
        self.measurements.push_back(cadence.clone());
    }

    /// Consume an exact UI receipt only if it still belongs to this real,
    /// currently connected scope. Unknown and rejected calls are not samples.
    pub(crate) fn observe_command_ack(
        &mut self,
        evidence: &ActionEvidence,
        s: &Snapshot,
        live_owned: bool,
    ) {
        let Some(epoch) = physical_epoch(s, live_owned) else {
            return;
        };
        if self.epoch != Some(epoch) || evidence.result.outcome != Ok(ActionOutcome::EngineAccepted)
        {
            return;
        }
        let Some(sample) = evidence.command_ack else {
            return;
        };
        let Some(post) = evidence.snapshot_after_ack.as_deref() else {
            return;
        };
        let same_connection = dewpoint_core::engine::PhysicalDeviceScope::from_snapshot(post)
            .is_some_and(|scope| scope.matches_snapshot(s));
        if sample.epoch != epoch
            || !same_connection
            || self
                .last_command_id
                .is_some_and(|id| evidence.result.id <= id)
        {
            return;
        }
        self.last_command_id = Some(evidence.result.id);
        if self.command_acks.len() == HISTORY_LIMIT {
            self.command_acks.pop_front();
        }
        self.command_acks.push_back(sample);
    }

    fn current_commands(
        &self,
        s: &Snapshot,
        live_owned: bool,
    ) -> Option<&VecDeque<CommandAckTiming>> {
        let epoch = physical_epoch(s, live_owned)?;
        (self.epoch == Some(epoch)).then_some(&self.command_acks)
    }

    fn current(&self, s: &Snapshot, live_owned: bool) -> Option<&VecDeque<TemperatureCadence>> {
        let epoch = physical_epoch(s, live_owned)?;
        (self.epoch == Some(epoch)).then_some(&self.measurements)
    }
}

fn physical_epoch(s: &Snapshot, live_owned: bool) -> Option<u64> {
    if !live_owned
        || s.connection.status != ConnStatus::Connected
        || s.carta.is_some()
        || s.device.as_ref().is_none_or(|d| d.is_demo)
    {
        return None;
    }
    s.live.temp_display_epoch.filter(|epoch| *epoch != 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    Inactive,
    Disconnected,
    Connecting,
    ConnectionError,
    Waiting,
    Stale,
    Receiving,
    ClockUnavailable,
}

impl Health {
    fn classify(s: &Snapshot, live_owned: bool, now_ms: u64) -> Self {
        if !live_owned || s.device.as_ref().is_some_and(|d| d.is_demo) {
            return Self::Inactive;
        }
        match s.connection.status {
            ConnStatus::Disconnected => Self::Disconnected,
            ConnStatus::Connecting => Self::Connecting,
            ConnStatus::Error => Self::ConnectionError,
            ConnStatus::Connected => {
                if let Some(carta) = &s.carta {
                    if !carta.connected || carta.stale {
                        return Self::Stale;
                    }
                    return match carta.sample.as_ref() {
                        None => Self::Waiting,
                        Some(sample) if sample.age_ms > STALE_THRESHOLD_MS => Self::Stale,
                        Some(_) => Self::Receiving,
                    };
                }
                if s.device.is_none() {
                    return Self::Waiting;
                }
                if s.live.stale {
                    return Self::Stale;
                }
                if s.live.updated_ms == 0 {
                    return Self::Waiting;
                }
                match now_ms.checked_sub(s.live.updated_ms) {
                    Some(age) if age <= STALE_THRESHOLD_MS => Self::Receiving,
                    Some(_) => Self::Stale,
                    None => Self::ClockUnavailable,
                }
            }
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Inactive => "Device-free mode",
            Self::Disconnected => "Disconnected",
            Self::Connecting => "Connecting",
            Self::ConnectionError => "Connection error",
            Self::Waiting => "Waiting for first sample",
            Self::Stale => "Telemetry stale",
            Self::Receiving => "Receiving telemetry",
            Self::ClockUnavailable => "Sample age unavailable",
        }
    }

    fn guidance(self, s: &Snapshot) -> &'static str {
        // Do not print firmware/OS errors verbatim: backend strings may
        // contain device names, addresses or serials. Select safe categories.
        match self {
            Self::Inactive => {
                "Live Bluetooth timings are intentionally unavailable in preview and simulator modes."
            }
            Self::Disconnected | Self::ConnectionError => {
                let detail = s
                    .scan
                    .error
                    .as_deref()
                    .unwrap_or(&s.connection.detail)
                    .to_ascii_lowercase();
                if detail.contains("turned off")
                    || detail.contains("no adapter")
                    || detail.contains("radio")
                {
                    "Bluetooth appears unavailable. Check Windows Bluetooth settings and that an adapter is enabled."
                } else if detail.contains("permission")
                    || detail.contains("denied")
                    || detail.contains("access")
                {
                    "Check Windows Bluetooth permissions and close other apps that may be using the device, then reconnect."
                } else if detail.contains("paired")
                    || detail.contains("pairing")
                    || detail.contains("auth")
                {
                    "Open the device picker and follow the pairing instructions for the device."
                } else if detail.contains("respond")
                    || detail.contains("timeout")
                    || detail.contains("timed out")
                {
                    "The device may be out of reach or busy. Move it closer, check its own indicators and reconnect."
                } else if detail.contains("not found") || detail.contains("disappeared") {
                    "Make sure the device is awake and within Bluetooth range, then open the device picker."
                } else {
                    "Check that the device is awake and in range, then use the device picker to connect."
                }
            }
            Self::Connecting => {
                "Waiting for the connection and initial readback. Controls may be unavailable until verified."
            }
            Self::Waiting => {
                "The link is connected but a confirmed telemetry sample has not arrived yet."
            }
            Self::Stale => {
                "A current reading cannot be verified. Do not rely on old readings; check the device itself and reconnect if the link does not recover."
            }
            Self::Receiving => {
                "The host is receiving reported telemetry. This is not proof of firmware sample rate, physical operation or measurement accuracy."
            }
            Self::ClockUnavailable => {
                "The host clock moved backward. Sample age cannot be computed until the clock and a new reading agree."
            }
        }
    }
}

/// Current connection evidence only; do not promote a remembered family or
/// advertised marketed variant to verified identity. The monitor path verifies
/// a status channel, not CARTA generation. Raw advertisement strings stay out
/// of this privacy-safe diagnostics panel.
fn identity(s: &Snapshot, health: Health) -> (&'static str, &'static str) {
    if health == Health::Inactive || s.device.as_ref().is_some_and(|d| d.is_demo) {
        return ("Not measured", "No physical identity verified in device-free mode.");
    }
    if s.carta.is_some() {
        return if s.connection.status == ConnStatus::Connected && s.carta.as_ref().is_some_and(|c| c.connected) {
            ("CARTA", "Monitor only; exact marketed model not verified.")
        } else {
            ("CARTA (last monitor)", "Monitor not connected; exact marketed model not verified.")
        };
    }
    if s.connection.status != ConnStatus::Connected {
        return ("Not identified", "Awaiting a verified current connection.");
    }
    match s.device.as_ref().map(|d| d.family) {
        Some(dewpoint_core::fields::Family::Peak) => ("Peak Pro", "Lorax firmware API family verified; generation and colorway not verified."),
        Some(dewpoint_core::fields::Family::Proxy) => ("Proxy", "Lorax firmware API family verified; exact marketed model not verified."),
        None => ("Not identified", "Awaiting a verified current connection."),
    }
}

fn transport_label(s: &Snapshot, health: Health) -> &'static str {
    if health == Health::Inactive || s.device.as_ref().is_some_and(|d| d.is_demo) {
        "Not measured in device-free mode"
    } else if s.carta.is_some() {
        // The read-only limitation applies while waiting or stale as well as
        // while reporting fresh telemetry. Connection loss is not connected.
        if s.connection.status == ConnStatus::Connected && s.carta.as_ref().is_some_and(|c| c.connected) {
            "Bluetooth LE - read-only monitor"
        } else {
            "Bluetooth LE - monitor disconnected"
        }
    } else if s.connection.status == ConnStatus::Connected {
        "Bluetooth LE - connected"
    } else if s.scan.scanning {
        "Bluetooth discovery in progress"
    } else if s.scan.last_scan.is_some() && s.scan.bluetooth_on {
        "Adapter available at last scan"
    } else {
        "Adapter status not yet verified"
    }
}

fn ms(value: Option<u64>) -> String {
    value.map_or_else(|| "Not measured".to_owned(), |v| format!("{v} ms"))
}

fn percentile(values: impl Iterator<Item = u64>, percent: usize) -> Option<u64> {
    let mut values = values.collect::<Vec<_>>();
    values.sort_unstable();
    let rank = (values.len() * percent).div_ceil(100);
    rank.checked_sub(1)
        .and_then(|index| values.get(index))
        .copied()
}

fn value_row(title: &'static str, value: impl Into<String>, p: Palette) -> El {
    col()
        .gap(2.)
        .min_w(0.)
        .w_full()
        .child(label(title, 11.5, 550., MUTED).wrap_anywhere())
        .child(label(value, 15., 650., p.primary).wrap_anywhere())
}

fn note(value: impl Into<String>) -> El {
    label(value, 12., 450., MUTED).wrap_anywhere().min_w(0.)
}

fn card(title: &str, p: Palette) -> El {
    panel(p)
        .padding(18.)
        .gap(10.)
        .w_full()
        .min_w(0.)
        .child(label(title, 11.5, 700., p.secondary).wrap_anywhere())
}

fn graph(history: &VecDeque<TemperatureCadence>, p: Palette) -> El {
    let mut display = col().gap(6.).w_full().min_w(0.);
    let recent = history.iter().rev().take(GRAPH_LIMIT).collect::<Vec<_>>();
    let scale = recent.iter().map(|v| v.temp_request_ms).max().unwrap_or(0);
    for (i, sample) in recent.into_iter().enumerate() {
        let ratio = if scale > 0 {
            (sample.temp_request_ms as f64 / scale as f64) as f32
        } else {
            0.0
        };
        let mut track = row()
            .h(8.)
            .grow(1.)
            .min_w(0.)
            .radius(4.)
            .fill(ca(0xffffff, 0.10));
        if ratio > 0. {
            track = track.child(
                el().grow(ratio)
                    .h_full()
                    .radius(4.)
                    .fill(ca(p.primary, 0.85)),
            );
        }
        if ratio < 1. {
            track = track.child(el().grow(1. - ratio).h_full());
        }
        display = display.child(
            row()
                .gap(8.)
                .center_y()
                .w_full()
                .min_w(0.)
                .role("group")
                .label(format!(
                    "Accepted sample {}, {} ms",
                    i + 1,
                    sample.temp_request_ms
                ))
                .child(track)
                .child(label(
                    format!("{} ms", sample.temp_request_ms),
                    11.5,
                    600.,
                    TEXT,
                )),
        );
    }
    display
}

fn command_panel(
    p: Palette,
    snap: &Snapshot,
    history: &DiagnosticsHistory,
    live_owned: bool,
) -> El {
    let mut display = card("UI COMMAND ACKNOWLEDGMENT", p)
        .child(note("Host time from the admitted UI request entering the bridge queue to successful Engine acknowledgment. Includes queuing and engine work, not physical actuation or a guaranteed state change."))
        .child(note("Only scoped, accepted device requests on this connection are included; failed, unknown, preview and over-five-minute outcomes are excluded. Mixed action types are not directly comparable."));
    if let Some(samples) = history
        .current_commands(snap, live_owned)
        .filter(|v| !v.is_empty())
    {
        let recent = samples.iter().rev().take(GRAPH_LIMIT).collect::<Vec<_>>();
        let largest = recent.iter().map(|v| v.elapsed_ms).max().unwrap_or(0);
        display = display
            .child(note(format!(
                "{} accepted UI acknowledgments retained, newest first.",
                samples.len()
            )))
            .child(value_row(
                "Median accepted acknowledgment (mixed actions)",
                ms(percentile(samples.iter().map(|v| v.elapsed_ms), 50)),
                p,
            ))
            .child(value_row(
                "95th percentile acknowledgment (mixed actions)",
                ms(percentile(samples.iter().map(|v| v.elapsed_ms), 95)),
                p,
            ));
        for sample in recent {
            let ratio = if largest > 0 {
                (sample.elapsed_ms as f64 / largest as f64) as f32
            } else {
                0.0
            };
            let mut track = row()
                .h(8.)
                .grow(1.)
                .min_w(0.)
                .radius(4.)
                .fill(ca(0xffffff, 0.10));
            if ratio > 0. {
                track = track.child(
                    el().grow(ratio)
                        .h_full()
                        .radius(4.)
                        .fill(ca(p.primary, 0.85)),
                );
            }
            if ratio < 1. {
                track = track.child(el().grow(1. - ratio).h_full());
            }
            display = display.child(
                col()
                    .gap(3.)
                    .min_w(0.)
                    .w_full()
                    .child(note(format!(
                        "{} - host acknowledged",
                        sample.action.caption()
                    )))
                    .child(
                        row()
                            .gap(8.)
                            .w_full()
                            .center_y()
                            .min_w(0.)
                            .child(track)
                            .child(label(ms(Some(sample.elapsed_ms)), 11.5, 600., TEXT)),
                    ),
            );
        }
    } else {
        display = display.child(note(
            "No accepted scoped UI acknowledgments have been measured in this connection yet.",
        ));
    }
    display
}

pub fn view(p: Palette, snap: &Snapshot, history: &DiagnosticsHistory, live_owned: bool) -> El {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or_default();
    let health = Health::classify(snap, live_owned, now_ms);
    let level = match health {
        Health::Receiving => p.primary,
        Health::Stale | Health::ConnectionError | Health::ClockUnavailable => 0xfbbf24,
        _ => DIM,
    };
    let transport = transport_label(snap, health);
    let (family, provenance) = identity(snap, health);
    let mut current = card("CONNECTION HEALTH", p)
        .child(pill(health.title(), level).key("diagnostic-health"))
        .child(value_row("Transport", transport, p))
        .child(value_row("Device family", family, p))
        .child(note(provenance))
        .child(note(health.guidance(snap)))
        .child(note(
            "No device names, addresses or serial numbers are included in this panel.",
        ));
    if health == Health::Receiving {
        if let Some(carta) = &snap.carta {
            current = current.child(value_row("Monitor sample age", ms(carta.sample.as_ref().map(|s| s.age_ms)), p))
                .child(note("Command and temperature-request timings are not available for this monitor-only connection."));
        } else if let Some(cadence) = &snap.live.temp_cadence {
            current = current.child(value_row("Last accepted sample age", ms(now_ms.checked_sub(cadence.received_unix_ms).filter(|_| cadence.received_unix_ms > 0)), p))
                .child(value_row("Temperature request", ms(Some(cadence.temp_request_ms)), p))
                .child(value_row("Host sample interval", ms(cadence.sample_interval_ms), p))
                .child(value_row("Live-read batch", ms(Some(cadence.read_batch_ms)), p))
                .child(value_row("Full poll work", ms(cadence.poll_cycle_ms), p))
                .child(note("These are distinct host timings, not Bluetooth radio latency or device firmware timing."));
        } else {
            current = current.child(note(
                "No host request timing is available for the current sample.",
            ));
        }
    } else {
        current = current.child(note(
            "Current timings unavailable until fresh reported telemetry returns.",
        ));
    }

    let mut timing = card("HOST LATENCY HISTORY", p)
        .child(note("Temperature request wait, last 12 accepted samples (newest first). Bars scale to the largest displayed observation; exact times are shown."))
        .child(note("Device-command and physical actuation latency are not measured by this chart."));
    if let Some(measurements) = history.current(snap, live_owned).filter(|m| !m.is_empty()) {
        timing = timing.child(note(format!("{} accepted host samples retained, at most {}. History is cleared on disconnect or connection change.", measurements.len(), HISTORY_LIMIT)))
            .child(value_row("Median temperature request", ms(percentile(measurements.iter().map(|v| v.temp_request_ms), 50)), p))
            .child(value_row("95th percentile temperature request", ms(percentile(measurements.iter().map(|v| v.temp_request_ms), 95)), p))
            .child(graph(measurements, p))
            .child(note("UI observes admitted snapshots, not every Bluetooth transaction. This history may skip intermediate samples."));
    } else {
        timing = timing.child(note(
            "No accepted physical timing observations in this connection yet.",
        ));
    }
    col()
        .w_full()
        .min_w(0.)
        .gap(12.)
        .key("connect-diagnostics")
        .child(current)
        .child(timing)
        .child(command_panel(p, snap, history, live_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::{DeviceInfo, LiveTelemetry};

    fn sample(epoch: u64, sequence: u64) -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.device = Some(DeviceInfo::default());
        s.live = LiveTelemetry {
            updated_ms: sequence + 1000,
            temp_display_epoch: Some(epoch),
            temp_display_sequence: Some(sequence),
            temp_cadence: Some(TemperatureCadence {
                received_unix_ms: sequence + 999,
                sample_interval_ms: Some(130),
                temp_request_ms: sequence,
                read_batch_ms: sequence + 20,
                poll_cycle_ms: None,
            }),
            ..Default::default()
        };
        s
    }

    #[test]
    fn diagnostics_retains_bounded_distinct_current_epoch_history_only() {
        let mut history = DiagnosticsHistory::default();
        for sequence in 1..=80 {
            let s = sample(4, sequence);
            history.observe(&s, true);
            history.observe(&s, true);
        }
        assert_eq!(history.measurements.len(), HISTORY_LIMIT);
        assert_eq!(history.measurements.front().unwrap().temp_request_ms, 21);
        assert_eq!(history.measurements.back().unwrap().temp_request_ms, 80);
        let mut duplicate = sample(4, 80);
        duplicate.live.temp_cadence.as_mut().unwrap().poll_cycle_ms = Some(111);
        history.observe(&duplicate, true);
        assert_eq!(history.measurements.len(), HISTORY_LIMIT);
        assert_eq!(
            history.measurements.back().unwrap().poll_cycle_ms,
            Some(111)
        );
        history.observe(&sample(4, 79), true);
        assert_eq!(history.measurements.back().unwrap().temp_request_ms, 80);
        let mut stale = sample(4, 81);
        stale.live.stale = true;
        history.observe(&stale, true);
        assert_eq!(history.measurements.back().unwrap().temp_request_ms, 80);
        history.observe(&sample(5, 1), true);
        assert_eq!(history.measurements.len(), 1);
        history.observe(&Snapshot::default(), true);
        assert!(history.measurements.is_empty());
    }

    #[test]
    fn diagnostics_excludes_preview_simulator_and_unknown_epoch() {
        let mut history = DiagnosticsHistory::default();
        let mut s = sample(1, 1);
        history.observe(&s, false);
        assert!(history.measurements.is_empty());
        s.device.as_mut().unwrap().is_demo = true;
        history.observe(&s, true);
        assert!(history.measurements.is_empty());
        s.device.as_mut().unwrap().is_demo = false;
        s.live.temp_display_epoch = None;
        history.observe(&s, true);
        assert!(history.measurements.is_empty());
        assert!(history.current(&s, true).is_none());
    }

    #[test]
    fn diagnostics_command_history_requires_exact_accepted_current_scope() {
        use crate::core_bridge::{ActionResult, PendingDevice};
        use std::sync::Arc;
        let mut s = sample(1, 1);
        s.connection.device_id = Some("fixture transport".into());
        s.device.as_mut().unwrap().serial = "fixture serial".into();
        let mut history = DiagnosticsHistory::default();
        history.observe(&s, true);
        for id in 1..=80 {
            let receipt = ActionEvidence {
                result: ActionResult {
                    id: ActionId(id),
                    outcome: Ok(ActionOutcome::EngineAccepted),
                },
                snapshot_after_ack: Some(Arc::new(s.clone())),
                session_observation: None,
                device_action: None,
                command_ack: Some(CommandAckTiming {
                    epoch: 1,
                    action: PendingDevice::SelectSlot(2),
                    elapsed_ms: id,
                }),
            };
            history.observe_command_ack(&receipt, &s, true);
            history.observe_command_ack(&receipt, &s, true);
        }
        assert_eq!(history.command_acks.len(), HISTORY_LIMIT);
        assert_eq!(history.command_acks.front().unwrap().elapsed_ms, 21);
        assert_eq!(history.command_acks.back().unwrap().elapsed_ms, 80);
        let mut different = s.clone();
        different.device.as_mut().unwrap().serial = "different fixture serial".into();
        let mut receipt = ActionEvidence {
            result: ActionResult {
                id: ActionId(81),
                outcome: Ok(ActionOutcome::EngineAccepted),
            },
            snapshot_after_ack: Some(Arc::new(different)),
            session_observation: None,
            device_action: None,
            command_ack: Some(CommandAckTiming {
                epoch: 1,
                action: PendingDevice::SelectSlot(2),
                elapsed_ms: 81,
            }),
        };
        history.observe_command_ack(&receipt, &s, true);
        receipt.snapshot_after_ack = Some(Arc::new(s.clone()));
        history.observe_command_ack(&receipt, &s, false);
        receipt.result.outcome = Err("fixture rejected".into());
        history.observe_command_ack(&receipt, &s, true);
        assert_eq!(history.command_acks.back().unwrap().elapsed_ms, 80);
        s.live.temp_display_epoch = Some(2);
        history.observe(&s, true);
        assert!(history.command_acks.is_empty());
        history.observe(&Snapshot::default(), true);
        assert!(history.command_acks.is_empty());
    }

    #[test]
    fn diagnostics_identity_and_transport_keep_monitor_only_when_waiting_or_stale() {
        use dewpoint_core::{fields::Family, snapshot::CartaPreviewInfo};
        let mut s=sample(1,1);
        s.device.as_mut().unwrap().model="Unverified marketed model".into();
        assert_eq!(identity(&s,Health::Receiving).0,"Peak Pro");
        assert!(identity(&s,Health::Receiving).1.contains("generation and colorway not verified"));
        s.device.as_mut().unwrap().family=Family::Proxy;
        assert_eq!(identity(&s,Health::Waiting).0,"Proxy");
        s.device.as_mut().unwrap().is_demo=true;
        assert_eq!(identity(&s,Health::Receiving).0,"Not measured");
        assert_eq!(transport_label(&s,Health::Receiving),"Not measured in device-free mode");
        s.device.as_mut().unwrap().is_demo=false;
        s.connection.status=ConnStatus::Error;
        assert_eq!(identity(&s,Health::ConnectionError).0,"Not identified");
        assert_eq!(identity(&s,Health::Inactive).0,"Not measured");
        s.device=None;
        s.connection.status=ConnStatus::Connected;
        s.carta=Some(CartaPreviewInfo{name:"private fixture alias".into(),model_hint:Some("private fixture model".into()),connected:true,stale:false,sample:None});
        for (stale,health) in [(false,Health::Waiting),(true,Health::Stale)] {
            s.carta.as_mut().unwrap().stale=stale;
            assert_eq!(Health::classify(&s,true,0),health);
            assert_eq!(transport_label(&s,health),"Bluetooth LE - read-only monitor");
            assert_eq!(identity(&s,health),("CARTA","Monitor only; exact marketed model not verified."));
        }
        s.carta.as_mut().unwrap().connected=false;
        assert_eq!(transport_label(&s,Health::Stale),"Bluetooth LE - monitor disconnected");
        assert_eq!(identity(&s,Health::Stale).0,"CARTA (last monitor)");
        assert_eq!(transport_label(&s,Health::Inactive),"Not measured in device-free mode");
    }

    #[test]
    fn diagnostics_health_is_not_optimistic_and_errors_remain_private() {
        let mut s = sample(1, 1);
        let now = s.live.updated_ms + 100;
        assert_eq!(Health::classify(&s, false, now), Health::Inactive);
        assert_eq!(Health::classify(&s, true, now), Health::Receiving);
        assert_eq!(
            Health::classify(&s, true, s.live.updated_ms - 1),
            Health::ClockUnavailable
        );
        assert_eq!(
            Health::classify(&s, true, s.live.updated_ms + 4001),
            Health::Stale
        );
        s.live.stale = true;
        assert_eq!(Health::classify(&s, true, now), Health::Stale);
        s.connection.status = ConnStatus::Error;
        s.connection.detail = "PRIVATE-DEVICE-ID did not respond".into();
        let guidance = Health::ConnectionError.guidance(&s);
        assert!(guidance.contains("reach"));
        assert!(!guidance.contains("PRIVATE-DEVICE-ID"));
        assert_eq!(ms(None), "Not measured");
        assert_eq!(ms(Some(0)), "0 ms");
        assert_eq!(percentile([0, 5, 10, 90].into_iter(), 95), Some(90));
        assert_eq!(percentile([0, 5, 10, 90].into_iter(), 50), Some(5));
        assert_eq!(percentile([].into_iter(), 50), None);
    }
}
