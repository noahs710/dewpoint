use super::*;
use crate::protocol::{OP_READ_SHORT, OP_WRITE_SHORT};
use tokio::sync::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Poll,
    Ordinary,
    Profile,
    Activation,
    Selection,
    CurveSelection,
    CurveFinalSelection,
    Start,
}

#[derive(Default)]
struct Trace {
    frames: Vec<(String, Instant)>,
    pending: VecDeque<(tokio::time::Instant, bool)>,
}

struct ReplyLink {
    inner: Arc<dyn crate::link::Link>,
    gate: Gate,
    delay: Duration,
    enabled: AtomicBool,
    entered: Notify,
    release: Notify,
    trace: StdMutex<Trace>,
}

#[async_trait::async_trait]
impl crate::link::Link for ReplyLink {
    async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
        if self.enabled.load(SeqCst) {
            let mut trace = self.trace.lock().unwrap();
            let event = match packet[2] {
                OP_READ_SHORT => String::from_utf8(packet[7..].to_vec()).unwrap(),
                OP_WRITE_SHORT => {
                    assert!(trace.pending.is_empty(), "write overtook an outstanding reply");
                    let path = packet[6..].split(|b| *b == 0).next().unwrap();
                    format!("{}={}", String::from_utf8_lossy(path), packet.last().unwrap())
                }
                _ => "stat".into(),
            };
            let pause = !trace.frames.iter().any(|(name, _)| name == "/p/app/mc=7") && match self.gate {
                Gate::Poll => event == "/p/app/htr/tcmd",
                Gate::Profile | Gate::Ordinary => event == "/u/app/hc/0/name",
                Gate::Activation => event == "/u/app/hc/0/intn"
                    && trace.frames.iter().any(|(name, _)| name == &event),
                Gate::Selection => event == "/p/app/hcs=0",
                Gate::CurveSelection => event == "/p/app/hcs=3"
                    && !trace.frames.iter().any(|(name, _)| name == &event),
                Gate::CurveFinalSelection => event == "/p/app/hcs=3"
                    && trace.frames.iter().any(|(name, _)| name == &event),
                Gate::Start => event == "/p/app/mc=7",
            };
            trace.frames.push((event, Instant::now()));
            trace.pending.push_back((tokio::time::Instant::now() + self.delay, pause));
        }
        self.inner.send(packet).await
    }

    async fn recv(&self) -> Result<Vec<u8>, CoreError> {
        let frame = self.inner.recv().await?;
        let pending = self.trace.lock().unwrap().pending.pop_front();
        if let Some((due, pause)) = pending {
            if pause {
                self.entered.notify_one();
                self.release.notified().await;
            }
            if !self.delay.is_zero() {
                tokio::time::sleep_until(due).await;
            }
            self.trace.lock().unwrap().frames.push(("reply".into(), Instant::now()));
        }
        Ok(frame)
    }

    async fn disconnect(&self) { self.inner.disconnect().await }
}

async fn exercise(family: Family, gate: Gate, delay: Duration) -> serde_json::Value {
    let link = Arc::new(ReplyLink {
        inner: virtual_link(family, "Command fixture"),
        gate, delay, enabled: AtomicBool::new(false),
        entered: Default::default(), release: Default::default(), trace: Default::default(),
    });
    let dev = PuffcoDevice::open(link.clone()).await.unwrap();
    let mut observed = fixture();
    let device = observed.device.as_mut().unwrap();
    device.family = family;
    device.serial = dev.identity.serial.clone();
    device.chamber = dev.read_chamber_type().await.unwrap();
    observed.profiles[0] = dev.read_profile_verified(0).await.unwrap();
    observed.live.updated_ms = now_ms();
    let store = Arc::new(StdMutex::new(Store::load_in_memory()));
    let (events, ev_rx) = mpsc::unbounded_channel();
    let (snap_tx, snap_rx) = watch::channel(Arc::new(observed.clone()));
    let mut host = Host::new(store.clone(), snap_tx, events);
    let epoch = (*host.temp_display_tx.borrow()).cut();
    host.temp_display_tx.send_replace(epoch);
    observed.live.temp_display_epoch = epoch.epoch();
    host.dev = Some(dev.clone());
    host.connection = observed.connection.clone();
    host.device_info = observed.device.clone();
    host.active_slot = observed.active_slot;
    host.profiles = observed.profiles.clone();
    host.live = observed.live.clone();
    host.poll_due = if gate == Gate::Poll { Instant::now() } else { Instant::now() + Duration::from_secs(60) };
    host.last_slot_observation_at = Some(Instant::now());
    host.last_diag_ms = now_ms();
    host.last_slow_ms = now_ms();
    let (tx, rx) = command_channel();
    let engine = Engine { tx, snap_rx, temp_display_rx: host.temp_display_tx.subscribe(), store };
    let start = || {
        let (reply, result) = oneshot::channel();
        let scope = idle_scope(&observed, observed.profiles[0].clone());
        let op = if gate == Gate::Selection && family == Family::Proxy {
            Op::StartTimed { slot: Some(0), duration_s: 60.0 }
        } else {
            Op::Start { slot: Some(0) }
        };
        engine.submit_command(Cmd::new(Some(ScopedAdmission::Control(scope)), op, Some(reply))).unwrap();
        result
    };
    link.enabled.store(true, SeqCst);
    let actor = tokio::spawn(host.run(rx, ev_rx));
    let mut pending = (gate != Gate::Poll).then(start);
    tokio::time::timeout(Duration::from_secs(3), link.entered.notified()).await.unwrap();
    let queued_at = link.trace.lock().unwrap().frames.len();
    let queued = Instant::now();
    let (result, target) = if gate == Gate::Ordinary {
        engine.submit_command(Cmd::new(None, Op::DismissResult, None)).unwrap();
        (pending.take().unwrap(), "/p/app/mc=7")
    } else if pending.is_some() {
        let (reply, result) = oneshot::channel();
        let scope = PhysicalControlScope::new(PhysicalDeviceScope::from_snapshot(&observed).unwrap(),
            PhysicalControlGuard::EmergencyStop, observed.live.updated_ms);
        engine.submit_command(Cmd::new(Some(ScopedAdmission::Control(scope)), Op::Stop, Some(reply))).unwrap();
        (result, "/p/app/mc=8")
    } else {
        (start(), "/p/app/mc=7")
    };
    link.release.notify_one();
    tokio::time::timeout(Duration::from_secs(4), result).await.unwrap().unwrap().unwrap();
    let ack_us = queued.elapsed().as_micros() as u64;
    let cancelled = pending.map(|mut receipt| receipt.try_recv());
    link.enabled.store(false, SeqCst);
    let frames = link.trace.lock().unwrap().frames.clone();
    drop(engine);
    tokio::time::timeout(Duration::from_secs(3), actor).await.unwrap().unwrap();
    dev.client.shutdown().await;
    let at = frames.iter().position(|(event, _)| event == target).unwrap();
    let wire_us = frames[at].1.duration_since(queued).as_micros() as u64;
    let extra = frames[queued_at..at].iter().filter(|(name, _)| name.starts_with('/') && !name.contains('=')).count();
    let writes: Vec<_> = frames.iter().filter(|(event, _)| event.contains('=')).map(|(event, _)| event.as_str()).collect();
    let cancelled = cancelled.map(|r| r.unwrap().is_err_and(|err| err.to_string().contains("superseded by Stop")));
    serde_json::json!({"family":format!("{family:?}"),"gate":format!("{gate:?}"),"wire_us":wire_us,
        "ack_us":ack_us,"extra_reads":extra,"writes":writes,"cancelled":cancelled})
}

#[tokio::test]
async fn ordinary_queue_wake_does_not_cancel_or_repeat_admission() {
    let sample = exercise(Family::Peak, Gate::Ordinary, Duration::ZERO).await;
    assert_eq!(sample["extra_reads"], 11, "{sample}");
    assert_eq!(sample["writes"], serde_json::json!(["/p/app/hcs=0", "/p/app/mc=7"]));
}

#[tokio::test]
async fn stop_during_profile_reads_skips_unsent_checks() {
    for family in [Family::Peak, Family::Proxy] {
        let sample = exercise(family, Gate::Profile, Duration::ZERO).await;
        assert_eq!(sample["cancelled"], true, "{sample}");
        assert_eq!(sample["extra_reads"], 0, "{sample}");
        assert_eq!(sample["writes"], serde_json::json!(["/p/app/mc=8", "/p/app/mc=2"]));
    }
}

#[tokio::test]
async fn stop_during_final_intensity_check_prevents_slot_and_heat_writes() {
    let sample = exercise(Family::Peak, Gate::Activation, Duration::ZERO).await;
    assert_eq!(sample["cancelled"], true, "{sample}");
    assert_eq!(sample["writes"], serde_json::json!(["/p/app/mc=8", "/p/app/mc=2"]));
}

#[tokio::test]
async fn stop_during_slot_selection_prevents_heat_without_replaying_selection() {
    for family in [Family::Peak, Family::Proxy] {
        let sample = exercise(family, Gate::Selection, Duration::ZERO).await;
        assert_eq!(sample["cancelled"], true, "{sample}");
        assert_eq!(sample["writes"], serde_json::json!(["/p/app/hcs=0", "/p/app/mc=8", "/p/app/mc=2"]));
    }
}

#[tokio::test]
async fn stop_during_curve_setup_preserves_vault_and_blocks_heat_dispatch() {
    for family in [Family::Peak, Family::Proxy] {
        for gate in [Gate::CurveSelection, Gate::CurveFinalSelection] {
            let link = Arc::new(ReplyLink {
                inner: virtual_link(family, "Curve setup Stop fixture"),
                gate, delay: Duration::ZERO, enabled: AtomicBool::new(false),
                entered: Default::default(), release: Default::default(), trace: Default::default(),
            });
            let dev = PuffcoDevice::open(link.clone()).await.unwrap();
            let mut observed = fixture();
            let info = observed.device.as_mut().unwrap();
            info.family = family;
            info.serial = dev.identity.serial.clone();
            info.chamber = dev.read_chamber_type().await.unwrap();
            let store = Arc::new(StdMutex::new(Store::load_in_memory()));
            let curve = store.lock().unwrap().data.all_curves()[0].clone();
            let mut leaves = Vec::new();
            for leaf in CURVE_VAULT_LEAVES {
                leaves.push((leaf.to_string(), dev.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap()));
            }
            let (snap_tx, _) = watch::channel(Arc::new(observed.clone()));
            let mut host = Host::new(store.clone(), snap_tx, mpsc::unbounded_channel().0);
            host.dev = Some(dev.clone());
            host.device_info = observed.device.clone();
            host.live = observed.live.clone();
            let owner = PhysicalDeviceScope::from_snapshot(&observed).unwrap();
            let queue = CommandQueue::default();
            let guard = StopGuard(Some((&queue, CommandOwner::Physical(owner.clone()))));
            link.enabled.store(true, SeqCst);
            {
                let run = host.op_run_curve_with_backup(&curve.id, Some((0, leaves.clone())), &guard);
                tokio::pin!(run);
                tokio::select! {
                    result = &mut run => panic!("curve setup did not reach {gate:?}: {result:?}"),
                    reached = tokio::time::timeout(Duration::from_secs(5), link.entered.notified()) => reached.unwrap(),
                }
                queue.submit(Cmd::new(Some(ScopedAdmission::Control(PhysicalControlScope::new(
                    owner, PhysicalControlGuard::EmergencyStop, observed.live.updated_ms))), Op::Stop, None),
                    || Arc::new(observed.clone())).unwrap();
                let queued_at = link.trace.lock().unwrap().frames.len();
                link.release.notify_one();
                let result = tokio::time::timeout(Duration::from_secs(5), &mut run).await.unwrap();
                assert!(result.unwrap_err().to_string().contains("superseded by Stop"));
                let trace = link.trace.lock().unwrap();
                assert!(trace.frames.iter().all(|(event, _)| event != "/p/app/mc=7"));
                assert!(trace.frames[queued_at..].iter().all(|(event, _)| event == "reply"),
                    "no extra read/restore/heat after Stop: {:?}", trace.frames);
            }
            link.enabled.store(false, SeqCst);
            assert!(host.curve_run.is_none());
            assert!(matches!(queue.take_urgent().unwrap().op, Op::Stop));
            let vault = store.lock().unwrap().data.curve_vault.clone().expect("durable recovery journal");
            assert_eq!(vault.leaves, leaves);
            assert!(vault.expected_scratch.is_some());
            // The automatic idle recovery remains available without touching an
            // unrelated session; restore only exact attempted scratch bytes.
            host.recover_pending_vault(&dev).await.unwrap();
            assert!(store.lock().unwrap().data.curve_vault.is_none());
            assert_eq!(dev.read_f("active_slot").await.unwrap(), 0.0);
            dev.client.shutdown().await;
        }
    }
}

#[tokio::test]
async fn stop_after_heat_dispatch_drains_start_once() {
    let sample = exercise(Family::Peak, Gate::Start, Duration::ZERO).await;
    assert_eq!(sample["cancelled"], false, "{sample}");
    assert_eq!(sample["writes"], serde_json::json!(["/p/app/hcs=0", "/p/app/mc=7", "/p/app/mc=8", "/p/app/mc=2"]));
}

#[tokio::test]
async fn idle_poll_overlaps_both_required_heater_replies_before_start() {
    for family in [Family::Peak, Family::Proxy] {
        let sample = exercise(family, Gate::Poll, Duration::ZERO).await;
        assert_eq!(sample["extra_reads"], if family == Family::Peak { 14 } else { 13 }, "{sample}");
        assert_eq!(sample["writes"], serde_json::json!(["/p/app/hcs=0", "/p/app/mc=7"]));
    }
}

#[tokio::test]
#[ignore = "Timed virtual Peak and Proxy host commands with delayed Lorax replies"]
async fn measure_delayed_replies() {
    let mut samples = Vec::new();
    for _ in 0..12 {
        for family in [Family::Peak, Family::Proxy] {
            for gate in [Gate::Profile, Gate::Poll] {
                samples.push(exercise(family, gate, Duration::from_millis(12)).await);
            }
        }
    }
    println!("REPLY_RESULTS {}", serde_json::json!({"delay_ms":12,"samples":samples}));
}
