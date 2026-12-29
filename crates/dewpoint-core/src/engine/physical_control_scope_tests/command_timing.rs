use super::*;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

/// Deterministically witness negotiated overlap without wall-clock timing.
/// Only synthetic, read-only commands issued after device opening are traced.
struct ReadWindowWitness {
    inner: Arc<dyn crate::link::Link>,
    enabled: AtomicBool,
    events: StdMutex<Vec<String>>,
}

#[async_trait::async_trait]
impl crate::link::Link for ReadWindowWitness {
    async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
        if self.enabled.load(SeqCst) {
            assert_eq!(packet.get(2), Some(&crate::protocol::OP_READ_SHORT));
            self.events.lock().unwrap().push(String::from_utf8(packet[7..].to_vec()).unwrap());
        }
        self.inner.send(packet).await
    }
    async fn recv(&self) -> Result<Vec<u8>, CoreError> {
        let reply = self.inner.recv().await;
        if self.enabled.load(SeqCst) && reply.is_ok() {
            self.events.lock().unwrap().push("reply".into());
        }
        reply
    }
    async fn disconnect(&self) { self.inner.disconnect().await }
}

#[tokio::test]
async fn active_session_pairs_preserve_values_and_limit_read_overlap() {
    for family in [Family::Peak, Family::Proxy] {
        let witness = Arc::new(ReadWindowWitness {
            inner: virtual_link(family, "Polling fixture"),
            enabled: AtomicBool::new(false),
            events: Default::default(),
        });
        let dev = PuffcoDevice::open(witness.clone()).await.unwrap();
        assert!(dev.client.can_group_reads());
        let previous = LiveTelemetry::default();
        let power = dev.read_f("heater_power").await.unwrap();
        let target = if family == Family::Proxy { 515.0 } else { dev.read_f("session_target").await.unwrap_or(previous.session_target_f) };
        let elapsed = dev.read_f("elapsed").await.unwrap();
        let total = dev.read_f("total_time").await.unwrap();
        witness.enabled.store(true, SeqCst);
        let candidate = Host::read_active_session_fields(&dev, &previous, Some(515.0)).await;
        witness.enabled.store(false, SeqCst);
        assert_eq!(candidate, (power, target, elapsed, total));
        let expected = if family == Family::Peak {
            vec!["/p/htr/pwr", "/p/app/thc/temp", "reply", "reply", "/p/app/stat/elap", "/p/app/stat/tott", "reply", "reply"]
        } else {
            // Proxy reuses its already observed target; no extra target wire read.
            vec!["/p/htr/pwr", "reply", "/p/app/stat/elap", "/p/app/stat/tott", "reply", "reply"]
        };
        assert_eq!(witness.events.lock().unwrap().as_slice(), expected.as_slice());
        dev.client.shutdown().await;
        assert!(!dev.client.can_group_reads());
    }
}

#[test]
fn host_command_latency_labels_do_not_include_arguments() {
    assert_eq!(command_latency_kind(&Op::Connect { id: "sensitive-id".into() }), "connect");
    assert_eq!(command_latency_kind(&Op::ConnectDiscovered { id: "sensitive-id".into() }), "connect");
    assert_eq!(command_latency_kind(&Op::Start { slot: Some(2) }), "start");
    assert_eq!(command_latency_kind(&Op::Stop), "stop");
    let cmd = Cmd::new(None, Op::Stop, None);
    let started = cmd.queued_at + Duration::from_millis(12);
    let finished = started + Duration::from_millis(34);
    assert_eq!(host_duration_ms(started, cmd.queued_at), 12);
    assert_eq!(host_duration_ms(finished, started), 34);
    assert_eq!(host_duration_ms(finished, cmd.queued_at), 46);
}

struct TimedLink {
    inner: Arc<dyn crate::link::Link>,
    trigger: &'static str,
    enabled: AtomicBool,
    reached: tokio::sync::Notify,
    reads: StdMutex<Vec<String>>,
}

#[async_trait::async_trait]
impl crate::link::Link for TimedLink {
    async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
        if self.enabled.load(SeqCst) {
            if packet.get(2) == Some(&crate::protocol::OP_READ_SHORT) {
                let path = String::from_utf8_lossy(&packet[7..]).into_owned();
                if path == self.trigger {
                    self.reached.notify_one();
                }
                self.reads.lock().unwrap().push(path);
            }
            tokio::time::sleep(Duration::from_millis(12)).await;
        }
        self.inner.send(packet).await
    }
    async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
    async fn disconnect(&self) { self.inner.disconnect().await }
}

async fn probe(trigger: &'static str) -> serde_json::Value {
    let link = Arc::new(TimedLink {
        inner: virtual_link(Family::Peak, "Response timing"),
        trigger, enabled: AtomicBool::new(false),
        reached: Default::default(), reads: Default::default(),
    });
    let dev = PuffcoDevice::open(link.clone()).await.unwrap();
    let mut observed = fixture();
    observed.device.as_mut().unwrap().serial = dev.identity.serial.clone();
    observed.device.as_mut().unwrap().chamber = dev.read_chamber_type().await.unwrap();
    let profile = dev.read_profile_verified(0).await.unwrap();
    observed.profiles[0] = profile.clone();
    observed.live.updated_ms = now_ms();
    let scope = idle_scope(&observed, profile);
    let store = Arc::new(StdMutex::new(Store::load_in_memory()));
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let (snap_tx, snap_rx) = watch::channel(Arc::new(observed.clone()));
    let mut host = Host::new(store.clone(), snap_tx, ev_tx);
    let epoch = (*host.temp_display_tx.borrow()).cut();
    host.temp_display_tx.send_replace(epoch);
    host.dev = Some(dev.clone());
    host.connection = observed.connection;
    host.device_info = observed.device;
    host.active_slot = observed.active_slot;
    host.profiles = observed.profiles;
    host.live = observed.live;
    host.poll_due = Instant::now();
    host.last_slot_observation_at = Some(Instant::now());
    if trigger != "/p/bat/soc" { host.last_diag_ms = now_ms(); }
    if trigger != "/p/app/info/dtot" { host.last_slow_ms = now_ms(); }
    let (tx, rx) = mpsc::unbounded_channel();
    let engine = Engine { tx, snap_rx, temp_display_rx: host.temp_display_tx.subscribe(), store };
    link.enabled.store(true, SeqCst);
    let actor = tokio::spawn(host.run(rx, ev_rx));
    tokio::time::timeout(Duration::from_secs(3), link.reached.notified()).await.unwrap();
    let initial = link.reads.lock().unwrap().len();
    let start = Instant::now();
    engine.call_control_scoped(scope, Op::Start { slot: Some(0) }).await.unwrap();
    let ack_us = start.elapsed().as_micros() as u64;
    let reads = link.reads.lock().unwrap().clone();
    let waiting = reads[initial..].iter().position(|p| p.starts_with("/u/app/hc/")).unwrap();
    link.enabled.store(false, SeqCst);
    assert!(dev.read_state().await.unwrap().is_heating());
    drop(engine);
    tokio::time::timeout(Duration::from_secs(3), actor).await.unwrap().unwrap();
    serde_json::json!({"trigger":trigger,"ack_us":ack_us,"background_reads":waiting,"trace":reads})
}

#[tokio::test]
#[ignore = "Runs a timed virtual-link trace. No Bluetooth access."]
async fn measure_command_response() {
    const REPEATS: usize = 12;
    let mut samples = Vec::new();
    for _ in 0..REPEATS {
        for trigger in ["/p/app/htr/tcmd","/p/bat/soc","/p/app/info/dtot"] {
            samples.push(probe(trigger).await);
        }
    }
    println!("COMMAND_RESULTS {}", serde_json::json!({"platform":std::env::consts::OS,"repeats":REPEATS,"delay_ms":12,"samples":samples}));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Read-only timing on a selected, idle Puffco peripheral"]
async fn measure_read_response() {
    tokio::time::timeout(Duration::from_secs(75), async {
        let address = std::env::var("DEWPOINT_TEST_BLE_ADDRESS").expect("exact address required");
        let devices = crate::ble::scan(Duration::from_secs(5)).await.unwrap();
        let target = devices.iter().find(|d| d.is_puffco && d.address.eq_ignore_ascii_case(&address)).expect("selected device unavailable");
        let (link, _) = crate::ble::connect(&target.id).await.unwrap();
        let dev = PuffcoDevice::open(link).await.unwrap();
        let mut samples = Vec::new();
        for i in 0..44 {
            let start = Instant::now();
            let state = dev.read_state().await.unwrap();
            if state.is_heating() {
                dev.client.shutdown().await;
                panic!("active device");
            }
            if i >= 4 { samples.push(start.elapsed().as_micros() as u64); }
        }
        let mut preflight = Vec::new();
        let mut observed = fixture();
        observed.device.as_mut().unwrap().family = dev.family;
        observed.device.as_mut().unwrap().serial = dev.identity.serial.clone();
        observed.device.as_mut().unwrap().chamber = dev.read_chamber_type().await.unwrap();
        let slot = dev.read_f("active_slot").await.unwrap() as u8;
        observed.active_slot = Some(slot);
        let profile = dev.read_profile_verified(slot).await.unwrap();
        let scope = idle_scope(&observed, profile);
        let (tx, _) = watch::channel(Arc::new(observed));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), tx, mpsc::unbounded_channel().0);
        host.dev = Some(dev.clone());
        for _ in 0..4 {
            let start = Instant::now();
            let checked = host.read_control_wire(&scope, &Op::Start { slot: Some(slot) }).await;
            if let Err(err) = checked {
                eprintln!("Preflight stopped: {err}");
                break;
            }
            preflight.push(start.elapsed().as_micros() as u64);
        }
        dev.client.shutdown().await;
        println!("READ_RESULTS {}",serde_json::json!({"platform":std::env::consts::OS,"family":format!("{:?}",dev.family),"repeats":samples.len(),"read_us":samples,"preflight_us":preflight}));
    }).await.unwrap();
}

async fn compare_independent_reads(dev: &PuffcoDevice, slot: u8, repeats: usize) -> Vec<(u64,u64)> {
    let paths = ["name", "temp", "time"].map(|leaf| crate::fields::profile_path(slot, leaf));
    let serial = || async {
        (
            dev.read_raw(&paths[0], 120).await.unwrap(),
            dev.read_raw(&paths[1], 48).await.unwrap(),
            dev.read_raw(&paths[2], 48).await.unwrap(),
        )
    };
    let grouped = || async {
        let (a, b, c) = tokio::join!(biased;
            dev.read_raw(&paths[0], 120),
            dev.read_raw(&paths[1], 48),
            dev.read_raw(&paths[2], 48),
        );
        (a.unwrap(), b.unwrap(), c.unwrap())
    };
    let mut timings = Vec::with_capacity(repeats);
    for i in 0..repeats {
        // Alternate order to reduce systematic BLE/warm-cache bias. Never
        // compare live telemetry here: flash fields must be byte-identical.
        let (a, b, ta, tb) = if i % 2 == 0 {
            let start = Instant::now();
            let a = serial().await;
            let ta = start.elapsed().as_micros() as u64;
            let start = Instant::now();
            let b = grouped().await;
            (a, b, ta, start.elapsed().as_micros() as u64)
        } else {
            let start = Instant::now();
            let b = grouped().await;
            let tb = start.elapsed().as_micros() as u64;
            let start = Instant::now();
            let a = serial().await;
            (a, b, start.elapsed().as_micros() as u64, tb)
        };
        assert!(a == b, "independent reads do not match; inspect connection before retrying");
        assert!(!a.0.is_empty() && !a.1.is_empty() && !a.2.is_empty(), "missing register");
        timings.push((ta,tb));
    }
    timings
}

#[tokio::test]
async fn grouped_reads_preserve_flash_values_on_both_virtual_families() {
    for family in [Family::Peak, Family::Proxy] {
        let dev = PuffcoDevice::open(virtual_link(family, "Read grouping receipt")).await.unwrap();
        for slot in 0..4 {
            let timings = compare_independent_reads(&dev, slot, 2).await;
            assert_eq!(timings.len(), 2);
        }
        dev.client.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Read-only grouped-versus-serial flash timing; run only with the selected device idle and no other client"]
async fn measure_grouped_read_response() {
    tokio::time::timeout(Duration::from_secs(90), async {
        let address = std::env::var("DEWPOINT_TEST_BLE_ADDRESS").expect("exact address required");
        let devices = crate::ble::scan(Duration::from_secs(5)).await.unwrap();
        let target = devices.iter().find(|d| d.is_puffco && d.address.eq_ignore_ascii_case(&address)).expect("selected device unavailable");
        let (link, _) = crate::ble::connect(&target.id).await.unwrap();
        let dev = PuffcoDevice::open(link).await.unwrap();
        let state = dev.read_state().await.unwrap();
        if state != OpState::Idle {
            dev.client.shutdown().await;
            panic!("device not confirmed idle");
        }
        let slot = dev.read_f("active_slot").await.unwrap();
        if !slot.is_finite() || slot.fract() != 0. || !(0. ..=3.).contains(&slot) {
            dev.client.shutdown().await;
            panic!("invalid active profile");
        }
        let pairs = compare_independent_reads(&dev, slot as u8, 20).await;
        let state_after = dev.read_state().await;
        dev.client.shutdown().await;
        assert_eq!(state_after.unwrap(), OpState::Idle);
        println!("GROUPED_READ_RESULTS {}", serde_json::json!({
            "platform":std::env::consts::OS,"family":format!("{:?}",dev.family),
            "advertised_max_commands":dev.limits.max_commands,
            "pairs_us":pairs,"registers_per_sample":3
        }));
    }).await.unwrap();
}
