use crate::carta_log::{record, Event};
use crate::carta_protocol;
use crate::error::CoreError;
use crate::link::Link;
use crate::protocol::{
    COMPANY_PUFFCO, CHAR_CMD, CHAR_EVENT, CHAR_OTA_VERSION, CHAR_PUP_VERSION, CHAR_REPLY, CHAR_VERSION, SVC_LEGACY,
    SVC_LORAX, SVC_PUP, SVC_SILABS_OTA,
};
use async_trait::async_trait;
use btleplug::api::{
    Central, CentralEvent, CentralState, CharPropFlags, Characteristic, ConnectionParameterPreset, Manager as _,
    Peripheral as _, PeripheralProperties, ScanFilter, ValueNotification, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral, PeripheralId};
use futures::StreamExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Duration;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;
const CONNECT_ATTEMPTS: u32 = 3;
const CONNECT_RETRY_DELAY: Duration = Duration::from_millis(700);
const CONNECT_FAILURE_CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const BOND_POLL_INTERVAL: Duration = Duration::from_millis(500);
const BOND_MAX_POLLS: u32 = 24;
const BOND_FAIL_AFTER: u32 = 8;
/// Check the current GATT generation even while idle. Confirmed disconnect
/// retires it permanently; ambiguous health-query failures get a short grace.
const LINK_CHECK_MS: u64 = 1500;
const LINK_HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
const LINK_HEALTH_ERRORS_BEFORE_RETIRE: u32 = 2;
/// Minimum spacing between streamed (non-Puffco / RSSI) scan updates.
const EMIT_INTERVAL: Duration = Duration::from_millis(150);
/// Poll cadence if the adapter event stream ever ends mid-scan.
const POLL_INTERVAL: Duration = Duration::from_millis(300);
/// RSSI change (dB) that counts as a visible update worth streaming.
const RSSI_REPORT_DELTA: i16 = 6;

/// Discovery lookup and radio cleanup have separate budgets. Cleanup is not
/// skipped just because the discovery interval elapsed.
const ADAPTER_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const SCAN_STOP_TIMEOUT: Duration = Duration::from_millis(1500);
/// A completed picker result is a short-lived observation, not a permanent
/// authorization to connect. An established Link independently owns its handle.
const SCAN_RESULT_LIFETIME: Duration = Duration::from_secs(120);

struct DiscoveryRegistry<T> {
    generation: u64,
    completed: Option<(Instant, HashMap<String, T>)>,
}
impl<T> Default for DiscoveryRegistry<T> {
    fn default() -> Self { Self { generation: 0, completed: None } }
}
impl<T> DiscoveryRegistry<T> {
    fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.completed = None;
        self.generation
    }
    fn complete(&mut self, generation: u64, now: Instant, devices: HashMap<String, T>) -> bool {
        if generation != self.generation { return false; }
        self.completed = Some((now + SCAN_RESULT_LIFETIME, devices));
        true
    }
    fn lookup(&mut self, id: &str, now: Instant) -> Option<&T> {
        if self.completed.as_ref().is_some_and(|(expires, _)| now >= *expires) {
            self.completed = None;
        }
        self.completed.as_ref()?.1.get(id)
    }
}
fn registry() -> &'static StdMutex<DiscoveryRegistry<Peripheral>> {
    static REG: OnceLock<StdMutex<DiscoveryRegistry<Peripheral>>> = OnceLock::new();
    REG.get_or_init(|| StdMutex::new(DiscoveryRegistry::default()))
}

/// Public scan callers share one discovery owner and one registry. A concurrent
/// caller may wait only within its own deadline, never replace an in-flight scan.
fn scan_serial() -> &'static AsyncMutex<()> {
    static SERIAL: OnceLock<AsyncMutex<()>> = OnceLock::new();
    SERIAL.get_or_init(|| AsyncMutex::new(()))
}
fn registry_error() -> CoreError { CoreError::Other("registry lock poisoned".into()) }

async fn bounded_until<T>(deadline: Instant, f: impl std::future::Future<Output = Result<T, CoreError>>) -> Result<T, CoreError> {
    if Instant::now() >= deadline { return Err(CoreError::Timeout); }
    let result = tokio::time::timeout_at(deadline, f).await.map_err(|_| CoreError::Timeout)?;
    // Some Windows backend calls perform synchronous work inside the future.
    // A late ready result must not be admitted as meeting the deadline.
    if Instant::now() >= deadline { return Err(CoreError::Timeout); }
    result
}

async fn confirm_scan_stop<T>(reg: &StdMutex<DiscoveryRegistry<T>>, generation: u64,
    handles: HashMap<String, T>, deadline: Instant,
    stop: impl std::future::Future<Output = Result<(), CoreError>>) -> Result<(), CoreError> {
    bounded_until(deadline, stop).await?;
    if !reg.lock().map_err(|_| registry_error())?.complete(generation, Instant::now(), handles) {
        return Err(CoreError::Invalid("Bluetooth discovery was superseded. Scan again.".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScannedDevice {
    pub id: String,
    pub name: String,
    pub address: String,
    pub rssi: Option<i16>,
    pub is_puffco: bool,
    /// "lorax", "proxy", "legacy", "puffco", "carta", or "ble"
    pub hint: String,
    /// Display-only model from a validated vendor advertisement; never transport admission.
    #[serde(default)]
    pub model_label: Option<String>,
    pub services: Vec<String>,
}

/// Discovery evidence, not an authorization to control a device. Only a
/// successful protocol handshake and verified family can admit control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceCandidateSupport {
    LoraxCandidate,
    PuffcoCandidate,
    CartaMonitorCandidate,
    LegacyFirmware,
    Unrecognized,
}

impl DeviceCandidateSupport {
    pub fn can_attempt_connection(self) -> bool {
        matches!(self, Self::LoraxCandidate | Self::PuffcoCandidate | Self::CartaMonitorCandidate)
    }

    pub fn is_puffco_candidate(self) -> bool {
        matches!(self, Self::LoraxCandidate | Self::PuffcoCandidate)
    }

    /// Keep the discovery label honest about capabilities and evidence.
    pub fn description(self) -> &'static str {
        match self {
            Self::LoraxCandidate => "Lorax advertised; verify family on connect",
            Self::PuffcoCandidate => "Puffco candidate; verify protocol on connect",
            Self::CartaMonitorCandidate => "Telemetry monitor; clock-sync handshake on connect",
            Self::LegacyFirmware => "Legacy firmware; official update required",
            Self::Unrecognized => "Not identified as a supported device",
        }
    }
}

pub fn map_ble_error(e: btleplug::Error) -> CoreError {
    match e {
        btleplug::Error::TimedOut(_) => CoreError::Timeout,
        btleplug::Error::NotConnected => CoreError::NotConnected,
        other => CoreError::Ble(other.to_string()),
    }
}

pub async fn adapter() -> Result<Adapter, CoreError> {
    let manager = Manager::new().await.map_err(map_ble_error)?;
    let adapters = manager.adapters().await.map_err(map_ble_error)?;
    adapters
        .into_iter()
        .next()
        .ok_or_else(|| CoreError::Ble("no Bluetooth adapter found".into()))
}

pub(crate) async fn powered_adapter() -> Result<Adapter, CoreError> {
    bounded_until(Instant::now() + ADAPTER_PROBE_TIMEOUT, async {
        let a = adapter().await?;
        if !matches!(a.adapter_state().await.map_err(map_ble_error)?, CentralState::PoweredOn) {
            return Err(CoreError::Ble("Bluetooth is turned off or no adapter was found.".into()));
        }
        Ok(a)
    }).await
}

pub async fn bluetooth_enabled() -> bool { powered_adapter().await.is_ok() }

/// A name is only weak discovery evidence. Match whole product/brand words,
/// not substrings of unrelated device names (for example "speaker" contains
/// "peak"). Preserve the existing service and manufacturer evidence priority.
fn name_contains_product_word(name: &str, word: &str) -> bool {
    name.match_indices(word).any(|(start, _)| {
        let before = name[..start].chars().next_back();
        let after = name[start + word.len()..].chars().next();
        before.is_none_or(|ch| !ch.is_alphanumeric())
            && after.is_none_or(|ch| !ch.is_alphanumeric())
    })
}

pub fn classify(name: &str, manufacturer: &HashMap<u16, Vec<u8>>, services: &[Uuid]) -> (bool, String) {
    let has = |u: &str| services.iter().any(|s| *s == crate::protocol::uuid(u));
    let lower = name.to_ascii_lowercase();
    let name_hit = ["puffco", "peak", "peakpro", "proxy", "pivot", "hot knife"].iter()
        .any(|word| name_contains_product_word(&lower, word));
    // A manufacturer hint is a candidate, not authenticated identity. The CARTA
    // transport must independently verify the service and characteristic after connecting.
    if has(carta_protocol::SERVICE_UUID) || carta_advertisement(manufacturer).is_some() {
        return (false, "carta".into());
    }
    if has(SVC_LORAX) {
        return (true, "lorax".into());
    }
    if has(SVC_PUP) {
        return (true, "proxy".into());
    }
    if has(SVC_LEGACY) {
        return (true, "legacy".into());
    }
    if manufacturer.contains_key(&COMPANY_PUFFCO) || name_hit {
        return (true, "puffco".into());
    }
    (false, "ble".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanMode {
    /// Compatible Puffco and CARTA candidates (historical variant name preserved).
    PuffcoOnly,
    /// Every advertising BLE device, compatible candidates first.
    All,
}

fn carta_advertisement(manufacturer: &HashMap<u16, Vec<u8>>) -> Option<carta_protocol::Advertisement<'_>> {
    manufacturer.get(&carta_protocol::MANUFACTURER).and_then(|payload| {
        carta_protocol::parse_advertisement(carta_protocol::MANUFACTURER, payload)
    })
}

/// Puffco Connect public web asset `index-f296f3f31006d636657b0f51640db143.js`,
/// modules 2290 (broadcast versions) and 1407 (product mapping). The company
/// identifier is already stripped by btleplug. V0 battery-only frames have no
/// product code; V1 needs its whole header, V2 also has eight battery bytes.
fn puffco_product_label(payload: &[u8]) -> Option<&'static str> {
    if payload.len() == 6 && payload[0] >> 4 == 0 {
        return None;
    }
    let [version, connectability, product, ..] = payload else { return None };
    if *connectability > 3 || !matches!((*version, payload.len()), (1, 3) | (2, 11..)) {
        return None;
    }
    Some(match product {
        21 => "Peak Pro V1",
        22 => "Peak Pro V1 · Opal",
        25 => "Peak Pro V1 · Indiglow",
        26 => "Peak Pro V1 · Guardian",
        51 => "Peak Pro", // official raichu family, exact marketed generation unknown
        71 | 79 => "Peak Pro V2 · Onyx",
        72 | 80 => "Peak Pro V2 · Pearl",
        74 => "Peak Pro V2 · Desert",
        75 => "Peak Pro V2 · Flourish",
        78 => "Peak Pro V2 · Storm",
        81 => "Peak Pro V2 · Daybreak",
        83 => "Peak Pro V2 · Plasma",
        84 => "Peak Pro V2 · Glacier",
        10 => "Proxy · Onyx",
        11 => "Proxy · Haze",
        14 => "Proxy · Pine",
        12 => "Proxy · Onyx Core",
        13 => "Proxy · Pine Core",
        17 => "Proxy · Haze Core",
        _ => return None,
    })
}

fn advertisement_model_label(hint: &str, manufacturer: &HashMap<u16, Vec<u8>>) -> Option<&'static str> {
    if hint == "carta" {
        let model = carta_advertisement(manufacturer)?.model_hint;
        // OpenCarta PROTOCOL.md records S3BL on a physical CARTA Sport.
        // Do not extrapolate that mapping to unobserved S3 suffixes.
        if model.eq_ignore_ascii_case("S3BL") || model.eq_ignore_ascii_case("Carta Sport") {
            return Some("CARTA Sport");
        }
        if model.eq_ignore_ascii_case("Carta 2") {
            return Some("CARTA 2");
        }
        return None;
    }
    if matches!(hint, "puffco" | "lorax" | "proxy" | "legacy") {
        return puffco_product_label(manufacturer.get(&COMPANY_PUFFCO)?);
    }
    None
}

impl ScannedDevice {
    /// The configured Bluetooth name is not a device model. Keep unknowns honest.
    pub fn display_model(&self) -> &str {
        self.model_label.as_deref().unwrap_or(match self.hint.as_str() {
            "carta" => "CARTA · model unknown",
            "legacy" => "Puffco · legacy protocol",
            _ if self.is_puffco => "Puffco · model unknown",
            _ => "Bluetooth device",
        })
    }

    /// Includes firmware-update candidates for discovery visibility, but not
    /// permission to attempt a connection (see `candidate_support`).
    pub fn is_compatible_candidate(&self) -> bool {
        self.is_puffco || self.hint == "carta"
    }

    pub fn candidate_support(&self) -> DeviceCandidateSupport {
        match self.hint.as_str() {
            "carta" => DeviceCandidateSupport::CartaMonitorCandidate,
            "legacy" if self.is_puffco => DeviceCandidateSupport::LegacyFirmware,
            "lorax" if self.is_puffco => DeviceCandidateSupport::LoraxCandidate,
            _ if self.is_puffco => DeviceCandidateSupport::PuffcoCandidate,
            _ => DeviceCandidateSupport::Unrecognized,
        }
    }
}

fn sort_devices(out: &mut [ScannedDevice]) {
    out.sort_by(|a, b| {
        b.is_compatible_candidate()
            .cmp(&a.is_compatible_candidate())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn scanned_from_props(p: &Peripheral, props: &PeripheralProperties) -> ScannedDevice {
    let name = props
        .local_name
        .iter()
        .chain(props.advertisement_name.iter())
        .map(|v| v.trim_matches(char::from(0)).trim())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
        .to_owned();
    let services = props.services.clone();
    let (is_puffco, hint) = classify(&name, &props.manufacturer_data, &services);
    let model_label = advertisement_model_label(&hint, &props.manufacturer_data).map(str::to_owned);
    ScannedDevice {
        id: p.id().to_string(),
        name,
        address: props.address.to_string(),
        rssi: props.rssi,
        is_puffco,
        hint,
        model_label,
        services: services.iter().map(|u| u.to_string()).collect(),
    }
}

fn advertisement_id(event: &CentralEvent) -> Option<&PeripheralId> {
    match event {
        CentralEvent::DeviceDiscovered(id)
        | CentralEvent::DeviceUpdated(id)
        | CentralEvent::ManufacturerDataAdvertisement { id, .. }
        | CentralEvent::ServiceDataAdvertisement { id, .. }
        | CentralEvent::ServicesAdvertisement { id, .. }
        | CentralEvent::RssiUpdate { id, .. } => Some(id),
        _ => None,
    }
}

struct ScanState<H = Peripheral> {
    found: HashMap<String, ScannedDevice>,
    handles: HashMap<String, H>,
    /// A compatible candidate appeared or changed its visible identity; emit without waiting for the throttle.
    compatible_changed: bool,
    /// Anything visible changed (new device, name/hint/services, notable RSSI move).
    dirty: bool,
    compatible_count: usize,
    saw_advertisement: bool,
    saw_vendor: bool,
    vendor_rejected: bool,
    saw_carta: bool,
}

impl<H> Default for ScanState<H> {
    fn default() -> Self {
        Self { found: HashMap::new(), handles: HashMap::new(), compatible_changed: false,
            dirty: false, compatible_count: 0, saw_advertisement: false,
            saw_vendor: false, vendor_rejected: false, saw_carta: false }
    }
}

impl<H> ScanState<H> {
    /// A remembered target may be displayed before its advertisement has
    /// enough evidence for a connection (or as legacy/update advice). Only
    /// an actually selectable observation may end targeted discovery.
    fn target_selectable(&self, id: &str) -> bool {
        self.handles.contains_key(id)
    }

    fn snapshot(&self) -> Vec<ScannedDevice> {
        let mut out: Vec<ScannedDevice> = self.found.values().cloned().collect();
        sort_devices(&mut out);
        out
    }

}

impl ScanState<Peripheral> {
    /// Fold one peripheral's cached advertisement into the scan state.
    /// Returns true when this is the first compatible candidate seen in this scan.
    async fn consider(&mut self, p: &Peripheral, mode: ScanMode) -> bool {
        let Ok(Some(props)) = p.properties().await else {
            return false;
        };
        let dev = scanned_from_props(p, &props);
        self.saw_advertisement = true;
        if let Some(payload) = props.manufacturer_data.get(&carta_protocol::MANUFACTURER) {
            self.saw_vendor = true;
            if !self.vendor_rejected
                && carta_protocol::parse_advertisement(carta_protocol::MANUFACTURER, payload).is_none()
            {
                record(Event::UnrecognizedVendorData);
                self.vendor_rejected = true;
            }
        }
        if dev.hint == "carta" && !self.saw_carta {
            record(Event::CartaAdvertisement);
            self.saw_carta = true;
        }
        self.fold(dev, p.clone(), mode)
    }
}

impl<H> ScanState<H> {
    /// Shared pure observation fold: display and selectable transport provenance
    /// always come from the same observation, including identity loss.
    fn fold(&mut self, dev: ScannedDevice, handle: H, mode: ScanMode) -> bool {
        let id = dev.id.clone();
        if mode == ScanMode::PuffcoOnly && !dev.is_compatible_candidate() {
            // A row that loses its supported identity is not a valid stale picker
            // target. Remove both its visible evidence and its transport handle.
            if let Some(prev) = self.found.remove(&id) {
                if prev.is_compatible_candidate() {
                    self.compatible_count = self.compatible_count.saturating_sub(1);
                    self.compatible_changed = true;
                }
                self.handles.remove(&id);
                self.dirty = true;
            }
            return false;
        }
        if dev.candidate_support().can_attempt_connection() {
            self.handles.insert(id.clone(), handle);
        } else {
            self.handles.remove(&id);
        }
        let first_compatible = dev.is_compatible_candidate() && self.compatible_count == 0;
        let Some(prev) = self.found.get(&id) else {
            if dev.is_compatible_candidate() {
                self.compatible_count += 1;
                self.compatible_changed = true;
            }
            self.found.insert(id, dev);
            self.dirty = true;
            return first_compatible;
        };
        let identity_changed =
            prev.is_puffco != dev.is_puffco || prev.name != dev.name || prev.hint != dev.hint
            || prev.model_label != dev.model_label;
        let services_changed = prev.services != dev.services;
        let rssi_moved = match (prev.rssi, dev.rssi) {
            (Some(a), Some(b)) => a.abs_diff(b) >= RSSI_REPORT_DELTA as u16,
            (a, b) => a != b,
        };
        if !identity_changed && !services_changed && !rssi_moved {
            if let Some(slot) = self.found.get_mut(&id) {
                slot.rssi = dev.rssi;
            }
            return false;
        }
        let was_compatible = prev.is_compatible_candidate();
        let now_compatible = dev.is_compatible_candidate();
        if was_compatible != now_compatible {
            if now_compatible {
                self.compatible_count += 1;
            } else {
                self.compatible_count = self.compatible_count.saturating_sub(1);
            }
        }
        if identity_changed && (was_compatible || now_compatible) {
            self.compatible_changed = true;
        }
        self.found.insert(id, dev);
        self.dirty = true;
        first_compatible
    }
}

fn emit_if_changed(
    state: &ScanState,
    last: &mut Vec<ScannedDevice>,
    on_update: &mut impl FnMut(Vec<ScannedDevice>),
) {
    let list = state.snapshot();
    if list != *last {
        on_update(list.clone());
        *last = list;
    }
}

/// Owner drop also cancels ongoing discovery; None preserves public scans.
async fn wait_scan_cancel(cancel: &mut Option<watch::Receiver<bool>>) {
    match cancel {
        Some(rx) => loop {
            if *rx.borrow_and_update() { return; }
            if rx.changed().await.is_err() { return; }
        },
        None => std::future::pending::<()>().await,
    }
}

/// Scan for devices, streaming results through on_update and finishing early once
/// a compatible candidate has been seen and settle has elapsed since that hit (or timeout
/// is reached). Returns the final list sorted compatible-first.
///
/// Windows backend note: btleplug 0.13.7 applies a service-UUID ScanFilter in software
/// and real Puffco advertisements carry only company id 3075 (no service UUIDs), so a
/// filtered scan discovers nothing. The scan is unfiltered and PuffcoOnly filters in
/// software from the same advertisement fields the official app reads.
pub async fn scan_streaming(
    timeout: Duration,
    mode: ScanMode,
    settle: Duration,
    on_update: impl FnMut(Vec<ScannedDevice>) + Send,
) -> Result<Vec<ScannedDevice>, CoreError> {
    scan_until(timeout, mode, settle, None, None, on_update).await
}

pub(crate) async fn scan_until(
    timeout: Duration,
    mode: ScanMode,
    settle: Duration,
    target: Option<&str>,
    cancel: Option<watch::Receiver<bool>>,
    on_update: impl FnMut(Vec<ScannedDevice>) + Send,
) -> Result<Vec<ScannedDevice>, CoreError> {
    scan_until_with_adapter(None, timeout, mode, settle, target, cancel, on_update).await
}

/// Reuse the adapter that was already probed by the owning engine. None is the
/// public scan entry point, which acquires an adapter within its own deadline.
pub(crate) async fn scan_until_with_adapter(
    supplied: Option<Adapter>,
    timeout: Duration,
    mode: ScanMode,
    settle: Duration,
    target: Option<&str>,
    mut cancel: Option<watch::Receiver<bool>>,
    mut on_update: impl FnMut(Vec<ScannedDevice>) + Send,
) -> Result<Vec<ScannedDevice>, CoreError> {
    let deadline = Instant::now() + timeout;
    let _owner = tokio::select! {
        biased;
        _ = wait_scan_cancel(&mut cancel) => return Err(CoreError::Invalid("Bluetooth discovery was cancelled before ownership. Scan again.".into())),
        owner = tokio::time::timeout_at(deadline, scan_serial().lock()) => owner.map_err(|_| CoreError::Timeout)?,
    };
    let generation = registry().lock().map_err(|_| registry_error())?.begin();
    let setup = async {
        let adapter = match supplied { Some(a) => a, None => adapter().await? };
        let events = adapter.events().await.map_err(map_ble_error)?;
        Ok((adapter, events))
    };
    let (adapter, mut events) = tokio::select! {
        biased;
        _ = wait_scan_cancel(&mut cancel) => return Ok(Vec::new()),
        result = bounded_until(deadline, setup) => result?,
    };
    // Start and stop are owned operations. Even a failed/timed-out start may
    // have changed the adapter state; make a bounded stop attempt before exit.
    if let Err(start_error) = bounded_until(deadline, async { adapter.start_scan(ScanFilter::default()).await.map_err(map_ble_error) }).await {
        bounded_until(Instant::now() + SCAN_STOP_TIMEOUT, async { adapter.stop_scan().await.map_err(map_ble_error) }).await?;
        return Err(start_error);
    }

    let mut settle_deadline: Option<Instant> = None;
    let mut state = ScanState::default();
    let mut last_emitted: Vec<ScannedDevice> = Vec::new();
    let mut poll_mode = false;
    let mut poll_tick = tokio::time::interval(POLL_INTERVAL);
    poll_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    poll_tick.tick().await;
    let mut flush_tick = tokio::time::interval(EMIT_INTERVAL);
    flush_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    flush_tick.tick().await;

    // Cancellation may retire a read-only advertisement lookup or a wait for
    // additional advertisements, but never the owned start/stop operations.
    // The caller may connect only after this function returns successfully.
    let scan_work = async {
        loop {
            let now = Instant::now();
            if now >= deadline || target.is_some_and(|id| state.target_selectable(id))
                || (target.is_none() && settle_deadline.is_some_and(|s| now >= s)) {
                break;
            }
            let wake = settle_deadline.filter(|_| target.is_none()).map_or(deadline, |s| s.min(deadline));
            tokio::select! {
                ev = events.next(), if !poll_mode => match ev {
                    Some(ev) => {
                        if let Some(id) = advertisement_id(&ev) {
                            if let Ok(p) = adapter.peripheral(id).await {
                                let first = state.consider(&p, mode).await;
                                if first {
                                    settle_deadline = Some(Instant::now() + settle);
                                }
                                if state.compatible_changed {
                                    state.compatible_changed = false;
                                    state.dirty = false;
                                    emit_if_changed(&state, &mut last_emitted, &mut on_update);
                                }
                            }
                        }
                    }
                    None => poll_mode = true,
                },
                _ = flush_tick.tick() => {
                    if state.dirty {
                        state.dirty = false;
                        emit_if_changed(&state, &mut last_emitted, &mut on_update);
                    }
                }
                _ = poll_tick.tick(), if poll_mode => {
                    if let Ok(peripherals) = adapter.peripherals().await {
                        for p in peripherals {
                            if state.consider(&p, mode).await {
                                settle_deadline.get_or_insert_with(|| Instant::now() + settle);
                            }
                        }
                        if state.dirty || state.compatible_changed {
                            state.dirty = false;
                            state.compatible_changed = false;
                            emit_if_changed(&state, &mut last_emitted, &mut on_update);
                        }
                    }
                }
                _ = tokio::time::sleep_until(wake) => {
                    // Deadline wake-up; completion is checked at the top of the loop.
                }
            }
        }
    };
    tokio::select! {
        biased;
        _ = wait_scan_cancel(&mut cancel) => {}
        // A lookup or an event-stream poll can stall inside scan_work. This
        // outer deadline covers the entire discovery future, not just waiting
        // for the next advertisement.
        _ = tokio::time::sleep_until(deadline) => {}
        _ = scan_work => {}
    }
    // A failed or timed-out stop is not evidence that the radio is released;
    // the generation remains unsealed and cannot authorize any connection.
    confirm_scan_stop(registry(), generation, std::mem::take(&mut state.handles),
        Instant::now() + SCAN_STOP_TIMEOUT,
        async { adapter.stop_scan().await.map_err(map_ble_error) }).await?;
    drop(events);
    emit_if_changed(&state, &mut last_emitted, &mut on_update);
    if !state.saw_carta {
        if state.saw_vendor {
            if !state.vendor_rejected {
                record(Event::UnrecognizedVendorData);
            }
        } else {
            record(if state.saw_advertisement {
                Event::NoCartaFound
            } else {
                Event::NoAdvertisements
            });
        }
    }
    Ok(last_emitted)
}

/// Scan every advertising BLE device for the full timeout, compatible candidates first.
pub async fn scan(timeout: Duration) -> Result<Vec<ScannedDevice>, CoreError> {
    scan_streaming(timeout, ScanMode::All, timeout, |_| {}).await
}

/// Forget previously scanned peripheral handles (call when the UI closes or rescans).
pub fn clear_registry() {
    if let Ok(mut reg) = registry().lock() {
        reg.begin();
    }
}

fn find_char(chars: &[Characteristic], uuid_str: &str) -> Option<Characteristic> {
    let want = crate::protocol::uuid(uuid_str);
    chars.iter().find(|c| c.uuid == want).cloned()
}

fn find_lorax_char(chars: &[Characteristic], uuid_str: &str) -> Option<Characteristic> {
    let want = crate::protocol::uuid(uuid_str);
    let service = crate::protocol::uuid(SVC_LORAX);
    let mut candidates = chars.iter().filter(|c| c.uuid == want && c.service_uuid == service);
    let selected = candidates.next()?;
    (candidates.next().is_none()).then(|| selected.clone())
}

fn has_service(p: &Peripheral, uuid_str: &str) -> bool {
    let want = crate::protocol::uuid(uuid_str);
    p.services().iter().any(|s| s.uuid == want)
}

async fn connect_and_discover(p: &Peripheral) -> Result<(), CoreError> {
    let mut last_err: Option<CoreError> = None;
    for attempt in 0..CONNECT_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(CONNECT_RETRY_DELAY).await;
            let _ = p.disconnect().await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let connected = match p.connect_with_timeout(Duration::from_secs(12)).await {
            Ok(()) => true,
            Err(e) => {
                // "Already connected" or similar surfaces as an error on some stacks; check state.
                if p.is_connected().await.unwrap_or(false) {
                    true
                } else {
                    last_err = Some(map_ble_error(e));
                    false
                }
            }
        };
        if !connected {
            continue;
        }
        match p.discover_services_with_timeout(Duration::from_secs(12)).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(map_ble_error(e));
                continue;
            }
        }
    }
    Err(last_err.unwrap_or_else(|| CoreError::Ble("could not connect to device".into())))
}

fn looks_like_encryption_error(e: &btleplug::Error) -> bool {
    let s = e.to_string().to_ascii_lowercase();
    s.contains("encrypt") || s.contains("0x0f") || s.contains("insufficient authentication") || s.contains("access denied") || s.contains("0x05")
}

/// Poll a protected characteristic to make the OS bond with the device.
/// Returns Ok(()) once reading succeeds (or when no bonding characteristics exist).
async fn ensure_bonded(p: &Peripheral, chars: &[Characteristic]) -> Result<(), CoreError> {
    let mut probes: Vec<Characteristic> = Vec::new();
    if let Some(c) = find_char(chars, CHAR_OTA_VERSION) {
        probes.push(c);
    }
    if let Some(c) = find_char(chars, CHAR_PUP_VERSION) {
        probes.push(c);
    }
    if probes.is_empty() {
        return Ok(());
    }
    let mut errors_seen = 0u32;
    for poll in 0..BOND_MAX_POLLS {
        let mut all_ok = 0usize;
        let mut last_is_enc = false;
        for c in &probes {
            match p.read(c).await {
                Ok(_) => all_ok += 1,
                Err(e) => last_is_enc = looks_like_encryption_error(&e),
            }
        }
        if all_ok > 0 {
            return Ok(());
        }
        if last_is_enc {
            errors_seen += 1;
            if errors_seen >= BOND_FAIL_AFTER && poll + 1 >= BOND_FAIL_AFTER {
                // Keep trying a little longer on the first poll window, but give up eventually.
                if errors_seen >= BOND_FAIL_AFTER + 1 {
                    return Err(CoreError::NotPaired(
                        "Windows could not bond with the device. Put the Puffco in pairing mode and try again.".into(),
                    ));
                }
            }
        }
        let _ = SVC_SILABS_OTA;
        tokio::time::sleep(BOND_POLL_INTERVAL).await;
    }
    Err(CoreError::NotPaired(
        "Bonding timed out. Put the Puffco in pairing mode (hold the button until it blinks blue), then connect again.".into(),
    ))
}

/// Hold a Windows GATT session with MaintainConnection set for the lifetime of the link.
/// btleplug opens its own session but leaves MaintainConnection false, so Windows may idle the
/// BLE link down between operations (or after its own idle window) and force a reconnect.
#[cfg(windows)]
struct GattKeepAlive {
    device: windows::Devices::Bluetooth::BluetoothLEDevice,
    session: windows::Devices::Bluetooth::GenericAttributeProfile::GattSession,
}

#[cfg(windows)]
impl GattKeepAlive {
    async fn open(address: u64) -> Result<Self, String> {
        use windows::Devices::Bluetooth::{GenericAttributeProfile::GattSession, BluetoothLEDevice};
        let device = BluetoothLEDevice::FromBluetoothAddressAsync(address)
            .map_err(|e| e.to_string())?
            .await
            .map_err(|e| e.to_string())?;
        let id = device.BluetoothDeviceId().map_err(|e| e.to_string())?;
        let session = GattSession::FromDeviceIdAsync(&id)
            .map_err(|e| e.to_string())?
            .await
            .map_err(|e| e.to_string())?;
        session.SetMaintainConnection(true).map_err(|e| e.to_string())?;
        Ok(Self { device, session })
    }
}

#[cfg(windows)]
impl Drop for GattKeepAlive {
    fn drop(&mut self) {
        let _ = self.session.SetMaintainConnection(false);
        let _ = self.session.Close();
        let _ = self.device.Close();
    }
}

#[cfg(not(windows))]
struct GattKeepAlive;

#[cfg(windows)]
async fn open_gatt_keepalive(address: u64) -> Option<GattKeepAlive> {
    match tokio::time::timeout(Duration::from_secs(3), GattKeepAlive::open(address)).await {
        Ok(Ok(keep_alive)) => {
            tracing::debug!("Windows GATT session keep-alive enabled");
            Some(keep_alive)
        }
        Ok(Err(error)) => {
            tracing::warn!("Windows GATT session keep-alive unavailable: {error}");
            None
        }
        Err(_) => {
            tracing::warn!("Windows GATT session keep-alive timed out");
            None
        }
    }
}

#[cfg(not(windows))]
async fn open_gatt_keepalive(_address: u64) -> Option<GattKeepAlive> {
    None
}

#[cfg(windows)]
type KeepAliveSlot = Arc<StdMutex<Option<GattKeepAlive>>>;
#[cfg(not(windows))]
type KeepAliveSlot = Arc<StdMutex<Option<()>>>;

fn keepalive_present(slot: &KeepAliveSlot) -> bool {
    slot.lock().map(|slot| slot.is_some()).unwrap_or(true)
}

/// Retry the OS keep-alive without blocking the notification pump.
fn schedule_keepalive(slot: &KeepAliveSlot, retrying: &Arc<AtomicBool>, address: u64, stop: &Arc<AtomicBool>) {
    #[cfg(not(windows))]
    let _ = (slot, retrying, address, stop);
    #[cfg(windows)]
    {
        if stop.load(Ordering::Acquire) || keepalive_present(slot) || retrying.swap(true, Ordering::AcqRel) {
            return;
        }
        let slot = slot.clone();
        let retrying = retrying.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            let keep_alive = open_gatt_keepalive(address).await;
            if let Ok(mut current) = slot.lock() {
                if !stop.load(Ordering::Acquire) && current.is_none() {
                    *current = keep_alive;
                }
            }
            retrying.store(false, Ordering::Release);
        });
    }
}

async fn tune_control_link(peripheral: &Peripheral) {
    if peripheral.request_connection_parameters(ConnectionParameterPreset::ThroughputOptimized).await.is_err() {
        if let Err(error) = peripheral.request_connection_parameters(ConnectionParameterPreset::Balanced).await {
            tracing::debug!("BLE connection parameters unavailable: {error}");
        }
    }
}

/// Monotonic ownership of one subscribed Lorax connection. A lost link can
/// never become ready again, because its actor still holds old sequence numbers,
/// negotiated window and access state. A new owner must create a new handshake.
struct LinkGeneration {
    retired: Arc<AtomicBool>,
    disconnect_started: AtomicBool,
    terminal: watch::Sender<bool>,
}

impl Default for LinkGeneration {
    fn default() -> Self {
        let (terminal, _) = watch::channel(false);
        Self { retired: Arc::new(AtomicBool::new(false)), disconnect_started: AtomicBool::new(false), terminal }
    }
}

impl LinkGeneration {
    fn ensure_live(&self) -> Result<(), CoreError> {
        if self.retired.load(Ordering::Acquire) {
            Err(CoreError::NotConnected)
        } else {
            Ok(())
        }
    }

    fn retire(&self) {
        self.retired.store(true, Ordering::Release);
        self.terminal.send_replace(true);
    }

    async fn send(&self, write: impl std::future::Future<Output = Result<(), btleplug::Error>>) -> Result<(), CoreError> {
        let mut terminal = self.terminal.subscribe();
        self.ensure_live()?;
        let result = tokio::select! {
            biased;
            _ = terminal.changed() => return Err(CoreError::NotConnected),
            result = write => result,
        };
        match result {
            Ok(()) => self.ensure_live(),
            Err(error) => {
                self.retire();
                Err(map_ble_error(error))
            }
        }
    }

    /// Only the owning link's explicit shutdown may disconnect the peripheral.
    /// The supervisor never launches a delayed disconnect or reconnect.
    fn claim_disconnect(&self) -> bool {
        self.retire();
        !self.disconnect_started.swap(true, Ordering::AcqRel)
    }
}

/// `CHAR_EVENT` has a different wire contract. Until a validated event decoder
/// exists, keep it out of the transaction actor, regardless of payload/sequence.
fn is_reply_notification(notification: &ValueNotification) -> bool {
    notification.uuid == crate::protocol::uuid(CHAR_REPLY)
        && notification.service_uuid == crate::protocol::uuid(SVC_LORAX)
}

pub struct BleLink {
    peripheral: Peripheral,
    cmd_char: Characteristic,
    write_without_response: bool,
    rx: AsyncMutex<mpsc::Receiver<Vec<u8>>>,
    keep_alive: KeepAliveSlot,
    generation: Arc<LinkGeneration>,
}

impl std::fmt::Debug for BleLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BleLink").field("id", &self.peripheral.id().to_string()).finish()
    }
}

#[async_trait]
impl Link for BleLink {
    fn mtu(&self) -> Option<u16> { Some(self.peripheral.mtu()) }
    async fn send(&self, data: Vec<u8>) -> Result<(), CoreError> {
        let wt = if self.write_without_response { WriteType::WithoutResponse } else { WriteType::WithResponse };
        self.generation.send(self.peripheral.write(&self.cmd_char, &data, wt)).await
    }

    async fn recv(&self) -> Result<Vec<u8>, CoreError> {
        self.generation.ensure_live()?;
        let mut rx = self.rx.lock().await;
        self.generation.ensure_live()?;
        let frame = rx.recv().await.ok_or(CoreError::NotConnected)?;
        // Replies queued just before a cut may not complete an old request.
        self.generation.ensure_live()?;
        Ok(frame)
    }

    async fn disconnect(&self) {
        if !self.generation.claim_disconnect() { return; }
        if let Ok(mut keep_alive) = self.keep_alive.lock() {
            keep_alive.take();
        }
        let _ = self.peripheral.disconnect().await;
    }
}

fn registered_device(id: &str) -> Result<Peripheral, CoreError> {
    let mut reg = registry().lock().map_err(|_| registry_error())?;
    reg.lookup(id, Instant::now()).cloned().ok_or_else(|| CoreError::Invalid("Device discovery expired or was not completed. Scan again.".into()))
}

/// CARTA classification is only a discovery hint; no BLE connection is made here.
pub async fn is_carta_candidate(id: &str) -> Result<bool, CoreError> {
    let peripheral = registered_device(id)?;
    let props = peripheral.properties().await.map_err(map_ble_error)?;
    Ok(props.is_some_and(|props| scanned_from_props(&peripheral, &props).hint == "carta"))
}

/// Resolve the exact selected scan registry ID, never an arbitrary name or adapter.
pub async fn connect_carta_monitor(id: &str) -> Result<crate::carta_transport::CartaMonitor, CoreError> {
    let peripheral = registered_device(id)?;
    let props = peripheral.properties().await.map_err(map_ble_error)?.ok_or(CoreError::NotConnected)?;
    let dev = scanned_from_props(&peripheral, &props);
    if dev.hint != "carta" {
        return Err(CoreError::Unsupported("Device is not a validated CARTA discovery candidate".into()));
    }
    record(Event::Selected);
    let hint = carta_advertisement(&props.manufacturer_data).map(|adv| adv.model_hint.to_owned());
    crate::carta_transport::connect(peripheral, dev.name, hint).await
}

/// Connect to a previously scanned device, bond if needed, subscribe to replies and return a Link.
pub async fn connect(id: &str) -> Result<(std::sync::Arc<dyn Link>, Vec<String>), CoreError> {
    let peripheral = registered_device(id)?;
    connect_peripheral(&peripheral).await
}

/// On ordinary setup errors the platform may already have opened a GATT
/// connection, even if the failing operation returned an error. Await one
/// bounded cleanup before returning the original diagnostic. No detached
/// cleanup may later disconnect a replacement generation.
async fn finish_connection_setup<T>(
    setup: impl std::future::Future<Output = Result<T, CoreError>>,
    cleanup: impl std::future::Future<Output = Result<(), CoreError>>,
    cleanup_timeout: Duration,
) -> Result<T, CoreError> {
    let result = setup.await;
    if result.is_err() {
        if let Err(error) = bounded_until(Instant::now() + cleanup_timeout, cleanup).await {
            tracing::debug!("Bluetooth setup cleanup could not be confirmed: {error}");
        }
    }
    result
}

pub async fn connect_peripheral(peripheral: &Peripheral) -> Result<(std::sync::Arc<dyn Link>, Vec<String>), CoreError> {
    if matches!(peripheral.properties().await, Ok(Some(props)) if scanned_from_props(peripheral, &props).hint == "carta") {
        return Err(CoreError::Unsupported("CARTA requires the read-only monitor".into()));
    }
    finish_connection_setup(setup_lorax(peripheral),
        async { peripheral.disconnect().await.map_err(map_ble_error) },
        CONNECT_FAILURE_CLEANUP_TIMEOUT).await
}

async fn setup_lorax(p: &Peripheral) -> Result<(std::sync::Arc<dyn Link>, Vec<String>), CoreError> {
    connect_and_discover(p).await?;
    let address = u64::from(p.address());
    let generation = Arc::new(LinkGeneration::default());
    let keep_alive: KeepAliveSlot = Arc::new(StdMutex::new(None));
    // Install the OS keep-alive before bonding/subscription so a long setup cannot idle the link out.
    let initial_keepalive = open_gatt_keepalive(address).await;
    if let Ok(mut slot) = keep_alive.lock() {
        #[cfg(windows)]
        { *slot = initial_keepalive; }
        #[cfg(not(windows))]
        { let _ = initial_keepalive; *slot = None; }
    }
    let mut chars: Vec<Characteristic> = p.characteristics().into_iter().collect();
    if has_service(p, carta_protocol::SERVICE_UUID) {
        return Err(CoreError::Unsupported("CARTA requires the read-only monitor".into()));
    }
    if !has_service(p, SVC_LORAX) {
        let legacy = has_service(p, SVC_LEGACY);
        if legacy {
            return Err(CoreError::Unsupported(
                "Legacy Peak Pro firmware (pre-Lorax) is not supported. Update the device with the official app first.".into(),
            ));
        }
        return Err(CoreError::Ble("This device does not expose the Puffco Lorax service. Put it in pairing mode and try again.".into()));
    }
    let _ = SVC_PUP;

    tune_control_link(p).await;
    ensure_bonded(p, &chars).await?;

    let mut cmd = find_lorax_char(&chars, CHAR_CMD);
    let mut reply = find_lorax_char(&chars, CHAR_REPLY);
    let mut event = find_lorax_char(&chars, CHAR_EVENT);
    if cmd.is_none() || reply.is_none() || event.is_none() {
        let _ = p.discover_services().await;
        chars = p.characteristics().into_iter().collect();
        cmd = find_lorax_char(&chars, CHAR_CMD);
        reply = find_lorax_char(&chars, CHAR_REPLY);
        event = find_lorax_char(&chars, CHAR_EVENT);
    }
    let (Some(cmd_char), Some(reply_char), Some(event_char)) = (cmd, reply, event) else {
        return Err(CoreError::Ble("Lorax characteristics are missing on this device".into()));
    };

    let mut stream = p.notifications().await.map_err(map_ble_error)?;
    if let Err(e) = p.subscribe(&reply_char).await {
        return Err(map_ble_error(e));
    }
    if let Err(e) = p.subscribe(&event_char).await {
        tracing::warn!("subscribing to event characteristic failed: {e}");
    }

    let (tx, rx) = mpsc::channel::<Vec<u8>>(128);
    let supervisor = p.clone();
    let keep_alive_health = keep_alive.clone();
    let generation_health = generation.clone();
    let mut health_terminal = generation.terminal.subscribe();
    // Health queries cannot block, starve, or reorder request replies.
    tokio::spawn(async move {
        let mut check = tokio::time::interval(Duration::from_millis(LINK_CHECK_MS));
        check.set_missed_tick_behavior(MissedTickBehavior::Delay);
        check.tick().await;
        let mut health_errors = 0u32;
        let keepalive_retry = Arc::new(AtomicBool::new(false));
        loop {
            if generation_health.ensure_live().is_err() { break; }
            tokio::select! {
                biased;
                _ = health_terminal.changed() => break,
                _ = check.tick() => {
                    let health = tokio::select! {
                        biased;
                        _ = health_terminal.changed() => break,
                        result = tokio::time::timeout(LINK_HEALTH_TIMEOUT, supervisor.is_connected()) => result,
                    };
                    match health {
                        Ok(Ok(true)) => {
                            health_errors = 0;
                            schedule_keepalive(&keep_alive_health, &keepalive_retry, address, &generation_health.retired);
                        }
                        Ok(Ok(false)) => {
                            tracing::debug!("Observed Bluetooth disconnect; retiring Lorax generation");
                            break;
                        }
                        _ => {
                            health_errors += 1;
                            if health_errors >= LINK_HEALTH_ERRORS_BEFORE_RETIRE {
                                tracing::debug!("Bluetooth connection health could not be verified; retiring Lorax generation");
                                break;
                            }
                        }
                    }
                }
            }
        }
        generation_health.retire();
    });

    let keep_alive_bg = keep_alive.clone();
    let generation_bg = generation.clone();
    let mut pump_terminal = generation.terminal.subscribe();
    tokio::spawn(async move {
        'pump: loop {
            if generation_bg.ensure_live().is_err() { break; }
            tokio::select! {
                biased;
                _ = pump_terminal.changed() => break,
                _ = tx.closed() => break,
                notification = stream.next() => {
                    let Some(n) = notification else {
                        tracing::debug!("Bluetooth notification stream closed; retiring Lorax generation");
                        break;
                    };
                    if is_reply_notification(&n) {
                        if generation_bg.ensure_live().is_err() { break; }
                        tokio::select! {
                            biased;
                            _ = pump_terminal.changed() => break 'pump,
                            result = tx.send(n.value) => if result.is_err() { break 'pump; },
                        }
                    }
                    // Event subscription remains available for firmware that
                    // expects it, but unsolicited payloads are never replies.
                }
            }
        }
        generation_bg.retire();
        drop(tx);
        if let Ok(mut keep_alive) = keep_alive_bg.lock() {
            keep_alive.take();
        }
    });

    let write_without_response = cmd_char.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE);
    let link = BleLink {
        peripheral: p.clone(),
        cmd_char,
        write_without_response,
        rx: AsyncMutex::new(rx),
        keep_alive,
        generation,
    };
    Ok((std::sync::Arc::new(link), Vec::new()))
}

/// Read the Lorax version characteristic (2 bytes) from a connected device for diagnostics.
pub async fn read_version_char(id: &str) -> Result<Vec<u8>, CoreError> {
    let peripheral = registered_device(id)?;
    let chars: Vec<Characteristic> = peripheral.characteristics().into_iter().collect();
    let v = find_char(&chars, CHAR_VERSION).ok_or_else(|| CoreError::Ble("version characteristic missing".into()))?;
    peripheral.read(&v).await.map_err(map_ble_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_registry_seals_only_current_generation_and_retires_expired_rows() {
        let mut r = DiscoveryRegistry::<&str>::default();
        let now = Instant::now();
        let first = r.begin();
        assert_eq!(r.lookup("a", now), None); // discovery not sealed
        assert!(r.complete(first, now, HashMap::from([("a".into(), "old handle")])));
        let established = *r.lookup("a", now).unwrap();
        let second = r.begin();
        assert_eq!(r.lookup("a", now), None);
        // Failed stop never seals a generation and an old task cannot reinsert.
        assert!(!r.complete(first, now, HashMap::from([("a".into(), "old handle")])));
        assert_eq!(r.lookup("a", now), None);
        assert!(r.complete(second, now, HashMap::from([("b".into(), "new handle")])));
        assert_eq!(r.lookup("a", now), None);
        assert_eq!(r.lookup("b", now + SCAN_RESULT_LIFETIME - Duration::from_millis(1)), Some(&"new handle"));
        assert_eq!(r.lookup("b", now + SCAN_RESULT_LIFETIME), None);
        assert_eq!(established, "old handle"); // already-owned clone remains valid
    }

    #[test]
    fn discovery_identity_loss_removes_selectable_handle_and_row() {
        let fixture = |id: &str, hint: &str, rssi| ScannedDevice {
            id:id.into(), name: "Fixture".into(), address:String::new(),
            rssi: Some(rssi), is_puffco: hint != "ble", hint: hint.into(),
            model_label: None, services: vec![],
        };
        let mut state = ScanState::<u32>::default();
        assert!(state.fold(fixture("unit", "lorax", i16::MIN), 1, ScanMode::PuffcoOnly));
        assert_eq!(state.handles.get("unit"), Some(&1));
        state.fold(fixture("unit", "lorax", i16::MAX), 2, ScanMode::PuffcoOnly);
        assert_eq!(state.handles.get("unit"), Some(&2));
        state.fold(fixture("unit", "ble", -20), 3, ScanMode::PuffcoOnly);
        assert_eq!(state.compatible_count, 0);
        assert!(state.snapshot().is_empty() && state.handles.is_empty());
        assert!(state.dirty && state.compatible_changed);
        // Listing every advertisement still must not create a selectable handle
        // for an unrecognized/legacy device, even if the row is kept as advice.
        state.fold(fixture("unit", "legacy", -20), 4, ScanMode::All);
        assert_eq!(state.snapshot().len(), 1);
        assert!(!state.handles.contains_key("unit"));
    }

    #[test]
    fn targeted_scan_waits_for_a_selectable_observation_not_an_advice_row() {
        let fixture = |hint: &str, is_puffco| ScannedDevice {
            id: "remembered".into(), name: "Fixture".into(), address: String::new(),
            rssi: None, is_puffco, hint: hint.into(), model_label: None, services: vec![],
        };
        let mut state = ScanState::<u32>::default();
        state.fold(fixture("ble", false), 1, ScanMode::All);
        assert_eq!(state.snapshot().len(), 1);
        assert!(!state.target_selectable("remembered"));
        state.fold(fixture("legacy", true), 2, ScanMode::PuffcoOnly);
        assert!(state.snapshot()[0].is_compatible_candidate());
        assert!(!state.target_selectable("remembered"));
        state.fold(fixture("lorax", true), 3, ScanMode::PuffcoOnly);
        assert!(state.target_selectable("remembered"));
        assert!(!state.target_selectable("other"));
        state.fold(fixture("ble", false), 4, ScanMode::PuffcoOnly);
        assert!(!state.target_selectable("remembered"));
    }

    #[tokio::test]
    async fn failed_connection_setup_cleans_up_once_preserving_original_error() {
        use std::sync::atomic::AtomicUsize;
        let calls = AtomicUsize::new(0);
        for error in [CoreError::Ble("discovery failed".into()),
            CoreError::NotPaired("bonding failed".into()), CoreError::NotConnected] {
            let expected = error.to_string();
            let result = finish_connection_setup::<()>(async { Err(error) }, async {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(CoreError::Ble("cleanup failed".into()))
            }, Duration::from_secs(1)).await;
            assert_eq!(result.unwrap_err().to_string(), expected);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        let result = finish_connection_setup(async { Ok(7) }, async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }, Duration::from_secs(1)).await;
        assert_eq!(result.unwrap(), 7);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // A stalled platform cleanup is bounded and does not replace the
        // original error with an unrelated cleanup timeout.
        let result = finish_connection_setup::<()>(async { Err(CoreError::NotConnected) },
            std::future::pending::<Result<(), CoreError>>(), Duration::from_millis(1)).await;
        assert!(matches!(result, Err(CoreError::NotConnected)));
    }

    #[tokio::test]
    async fn failed_and_timed_out_stop_cannot_seal_scan_handles() {
        let reg = StdMutex::new(DiscoveryRegistry::<u32>::default());
        let generation = reg.lock().unwrap().begin();
        let handles = || HashMap::from([("unit".into(), 7)]);
        assert!(confirm_scan_stop(&reg, generation, handles(), Instant::now() + Duration::from_secs(1),
            async { Err(CoreError::Ble("fixture stop rejected".into())) }).await.is_err());
        assert!(reg.lock().unwrap().lookup("unit", Instant::now()).is_none());
        let timed_out = confirm_scan_stop(&reg, generation, handles(), Instant::now(),
            std::future::pending::<Result<(), CoreError>>()).await;
        assert!(matches!(timed_out, Err(CoreError::Timeout)));
        assert!(reg.lock().unwrap().lookup("unit", Instant::now()).is_none());
        assert!(confirm_scan_stop(&reg, generation, handles(), Instant::now() + Duration::from_secs(1),
            async { Ok(()) }).await.is_ok());
        assert_eq!(reg.lock().unwrap().lookup("unit", Instant::now()), Some(&7));
    }

    #[tokio::test]
    async fn discovery_deadline_interrupts_a_stalled_lookup() {
        let result = bounded_until(Instant::now() + Duration::from_millis(1), std::future::pending::<Result<(), CoreError>>()).await;
        assert!(matches!(result, Err(CoreError::Timeout)));
    }

    #[test]
    fn notification_source_not_payload_determines_transaction_reply() {
        let frame = vec![1, 0, 0, 17];
        let service_uuid = crate::protocol::uuid(SVC_LORAX);
        let reply = ValueNotification { uuid: crate::protocol::uuid(CHAR_REPLY), service_uuid, value: frame.clone() };
        let event = ValueNotification { uuid: crate::protocol::uuid(CHAR_EVENT), service_uuid, value: frame.clone() };
        let other = ValueNotification { uuid: crate::protocol::uuid(CHAR_VERSION), service_uuid, value: frame.clone() };
        let wrong_service = ValueNotification { uuid: crate::protocol::uuid(CHAR_REPLY), service_uuid: crate::protocol::uuid(SVC_PUP), value: frame };
        assert!(is_reply_notification(&reply));
        assert!(!is_reply_notification(&event));
        assert!(!is_reply_notification(&other));
        assert!(!is_reply_notification(&wrong_service));
    }

    #[tokio::test]
    async fn disconnect_releases_stalled_write_and_rejects_queued_work_without_replay() {
        #[derive(Default)]
        struct StalledLink {
            generation: LinkGeneration,
            entered: tokio::sync::Notify,
            sends: std::sync::atomic::AtomicUsize,
        }

        #[async_trait]
        impl Link for StalledLink {
            async fn send(&self, _: Vec<u8>) -> Result<(), CoreError> {
                self.generation.send(async {
                    self.sends.fetch_add(1, Ordering::SeqCst);
                    self.entered.notify_one();
                    std::future::pending().await
                }).await
            }
            async fn recv(&self) -> Result<Vec<u8>, CoreError> { panic!("no write completed") }
            async fn disconnect(&self) { self.generation.retire(); }
        }

        let link = Arc::new(StalledLink::default());
        let client = crate::lorax::LoraxClient::spawn(link.clone());
        let (inflight, queued, cut) = tokio::join!(biased;
            client.write("/test/one", &[1], 0),
            client.write("/test/two", &[2], 0),
            async {
                link.entered.notified().await;
                let cut = Instant::now();
                link.generation.retire();
                cut
            }
        );
        println!("DISCONNECT_US {}", cut.elapsed().as_micros());
        assert!(matches!(inflight, Err(CoreError::NotConnected)), "{inflight:?}");
        assert!(matches!(queued, Err(CoreError::NotConnected)));
        assert_eq!(link.sends.load(Ordering::SeqCst), 1);
        assert!(client.is_dead());
        client.shutdown().await;
    }

    #[tokio::test]
    async fn write_completion_cannot_revive_a_retired_link() {
        let generation = LinkGeneration::default();
        generation.send(async { Ok(()) }).await.unwrap();
        let result = generation.send(async {
            generation.retire();
            Ok(())
        }).await;
        assert!(matches!(result, Err(CoreError::NotConnected)));
        let result = generation.send(async { panic!("retired link submitted a write") }).await;
        assert!(matches!(result, Err(CoreError::NotConnected)));
        let fresh = LinkGeneration::default();
        assert!(matches!(fresh.send(async { Err(btleplug::Error::NotConnected) }).await, Err(CoreError::NotConnected)));
        assert!(fresh.ensure_live().is_err());
    }

    #[test]
    fn retired_lorax_generation_cannot_resume_or_disconnect_twice() {
        let old = LinkGeneration::default();
        assert!(old.ensure_live().is_ok());
        old.retire();
        assert!(matches!(old.ensure_live(), Err(CoreError::NotConnected)));
        assert!(old.claim_disconnect());
        assert!(!old.claim_disconnect());
        assert!(matches!(old.ensure_live(), Err(CoreError::NotConnected)));
        let fresh = LinkGeneration::default();
        assert!(fresh.ensure_live().is_ok());
        assert!(!old.claim_disconnect());
        assert!(fresh.ensure_live().is_ok());
    }

    #[tokio::test]
    async fn retirement_signal_wakes_every_observer_and_retains_cut() {
        let generation = LinkGeneration::default();
        let mut health = generation.terminal.subscribe();
        let mut pump = generation.terminal.subscribe();
        generation.retire();
        health.changed().await.unwrap();
        pump.changed().await.unwrap();
        assert!(*health.borrow() && *pump.borrow());
        let later = generation.terminal.subscribe();
        assert!(*later.borrow());
        assert!(generation.ensure_live().is_err());
    }

    #[test]
    fn classification_rules() {
        let empty = HashMap::new();
        let lorax = [crate::protocol::uuid(SVC_LORAX)];
        assert_eq!(classify("Pimpco", &empty, &lorax), (true, "lorax".into()));
        let pup = [crate::protocol::uuid(SVC_PUP)];
        assert_eq!(classify("Proxy 02105", &empty, &pup), (true, "proxy".into()));
        let legacy = [crate::protocol::uuid(SVC_LEGACY)];
        assert_eq!(classify("Peak Pro", &empty, &legacy), (true, "legacy".into()));
        let mut m = HashMap::new();
        m.insert(COMPANY_PUFFCO, vec![1, 2, 3]);
        assert_eq!(classify("Renamed Thing", &m, &[]), (true, "puffco".into()));
        assert_eq!(classify("Galaxy Buds", &empty, &[]), (false, "ble".into()));
        // Unnamed Puffco advertising only company id 3075.
        assert_eq!(classify("", &m, &[]), (true, "puffco".into()));
    }

    #[test]
    fn name_only_product_words_do_not_match_unrelated_speaker_aliases() {
        let empty = HashMap::new();
        for name in ["Bluetooth Speaker", "JBL SPEAKER", "Speakerphone", "Speakeasy",
            "Sunpeak", "ReverseProxy", "PivotTable", "puffcoish", "NotHot Knife"] {
            let (is_puffco, hint) = classify(name, &empty, &[]);
            assert!(!is_puffco, "unrelated name {name:?}");
            assert_eq!(hint, "ble", "unrelated name {name:?}");
            assert_eq!(advertisement_model_label(&hint, &empty), None);
        }
        for name in ["PUFFCO", "Peak Pro", "PeakPro", "Peak?", "Proxy 02105", "Pivot", "Hot Knife",
            "Puffco_Unit", "Puffco® Peak Pro"] {
            let (is_puffco, hint) = classify(name, &empty, &[]);
            assert!(is_puffco, "recognized candidate name {name:?}");
            assert_eq!(hint, "puffco");
            assert_eq!(advertisement_model_label(&hint, &empty), None, "name is not model evidence");
        }
        // Genuine independent evidence still identifies a renamed unit.
        assert_eq!(classify("Bluetooth Speaker", &empty, &[crate::protocol::uuid(SVC_LORAX)]),
            (true, "lorax".into()));
        let m = HashMap::from([(COMPANY_PUFFCO, vec![1, 2, 83])]);
        let (candidate, hint) = classify("Bluetooth Speaker", &m, &[]);
        assert!(candidate);
        assert_eq!(advertisement_model_label(&hint, &m), Some("Peak Pro V2 · Plasma"));
    }

    #[test]
    fn carta_candidates_require_service_or_valid_advertisement() {
        let mut m = HashMap::new();
        assert_eq!(classify("CARTA 2", &m, &[]), (false, "ble".into()));
        m.insert(carta_protocol::MANUFACTURER, vec![1, 2, 3]);
        assert_eq!(classify("CARTA 2", &m, &[]), (false, "ble".into()));
        let service = [crate::protocol::uuid(carta_protocol::SERVICE_UUID)];
        assert_eq!(classify("Renamed Thing", &m, &service), (false, "carta".into()));
        m.insert(carta_protocol::MANUFACTURER, b"{X123|ABC123456~\x32^\x08}".to_vec());
        assert_eq!(classify("", &m, &[]), (false, "carta".into()));
        assert_eq!(classify("Peak?", &m, &[]), (false, "carta".into()));
        m.insert(carta_protocol::MANUFACTURER, b"{Carta 2|SN-0001/A~\x32^\x08}".to_vec());
        assert_eq!(classify("Renamed unit", &m, &[]), (false, "carta".into()));
        m.insert(carta_protocol::MANUFACTURER, b"{S3BL|S26XX0000~\xff^\x08}".to_vec());
        assert_eq!(classify("", &m, &[]), (false, "carta".into()));
        m.insert(carta_protocol::MANUFACTURER, b"{S3BL|S26XX0000~\x32^\x08".to_vec());
        assert_eq!(classify("Renamed unit", &m, &[]), (false, "ble".into()));
    }

    #[test]
    fn malformed_carta_model_metadata_is_not_advertisement_identity_evidence() {
        let service = [crate::protocol::uuid(carta_protocol::SERVICE_UUID)];
        for payload in [
            b"{   |TEST123~\x32^\x08}".as_slice(),
            b"{\tS3BL|TEST123~\x32^\x08}".as_slice(),
            b"{S3BL\n|TEST123~\x32^\x08}".as_slice(),
            b"{S3BL|   ~\x32^\x08}".as_slice(),
            b"{S3BL|TEST\x00123~\x32^\x08}".as_slice(),
        ] {
            let m = HashMap::from([(carta_protocol::MANUFACTURER, payload.to_vec())]);
            assert_eq!(classify("Renamed unit", &m, &[]), (false, "ble".into()),
                "malformed advertisement must not identify a monitor candidate: {payload:?}");
            assert_eq!(advertisement_model_label("carta", &m), None);
            // A genuine service remains separate discovery evidence, but the
            // malformed advertisement provides no model hint for that row.
            let (_, hint) = classify("Renamed unit", &m, &service);
            assert_eq!(hint, "carta");
            assert_eq!(advertisement_model_label(&hint, &m), None);
            assert!(carta_advertisement(&m).is_none());
        }
        let m = HashMap::from([(carta_protocol::MANUFACTURER, b"{ S3BL |TEST-12/A~\x32^\x08}".to_vec())]);
        let (_, hint) = classify("Renamed unit", &m, &[]);
        assert_eq!(hint, "carta");
        assert_eq!(advertisement_model_label(&hint, &m), Some("CARTA Sport"));
        let m = HashMap::from([(carta_protocol::MANUFACTURER, b"{S3XX|TEST-12/A~\x32^\x08}".to_vec())]);
        assert_eq!(classify("Renamed unit", &m, &[]), (false, "carta".into()));
        assert_eq!(advertisement_model_label("carta", &m), None, "unknown model is not a marketed label");
    }

    #[test]
    fn puffco_model_requires_versioned_vendor_product_code() {
        assert_eq!(puffco_product_label(&[1, 2, 21]), Some("Peak Pro V1"));
        assert_eq!(puffco_product_label(&[1, 1, 83]), Some("Peak Pro V2 · Plasma"));
        assert_eq!(puffco_product_label(&[1, 0, 51]), Some("Peak Pro"));
        assert_eq!(puffco_product_label(&[2, 2, 10, 0, 0, 0, 0, 0, 0, 0, 0]), Some("Proxy · Onyx"));
        for invalid in [vec![], vec![1], vec![1, 4, 83], vec![3, 2, 83],
            vec![1, 2, 99], vec![1, 2, 83, 0, 0, 0], vec![2, 2, 10]] {
            assert_eq!(puffco_product_label(&invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn product_label_matrix_keeps_unmapped_and_unversioned_codes_unknown() {
        // The existing evidence-backed model map, not a guess from code range
        // or marketed generation. Exercise every possible byte on both
        // accepted versioned headers and every valid connectability flag.
        let known = [
            (21, "Peak Pro V1"), (22, "Peak Pro V1 · Opal"), (25, "Peak Pro V1 · Indiglow"),
            (26, "Peak Pro V1 · Guardian"), (51, "Peak Pro"), (71, "Peak Pro V2 · Onyx"),
            (79, "Peak Pro V2 · Onyx"), (72, "Peak Pro V2 · Pearl"), (80, "Peak Pro V2 · Pearl"),
            (74, "Peak Pro V2 · Desert"), (75, "Peak Pro V2 · Flourish"),
            (78, "Peak Pro V2 · Storm"), (81, "Peak Pro V2 · Daybreak"),
            (83, "Peak Pro V2 · Plasma"), (84, "Peak Pro V2 · Glacier"),
            (10, "Proxy · Onyx"), (11, "Proxy · Haze"), (14, "Proxy · Pine"),
            (12, "Proxy · Onyx Core"), (13, "Proxy · Pine Core"), (17, "Proxy · Haze Core"),
        ];
        for product in 0u8..=u8::MAX {
            let expected = known.iter().find(|(code, _)| *code == product).map(|(_, label)| *label);
            for flag in 0..=3 {
                assert_eq!(puffco_product_label(&[1, flag, product]), expected, "V1 product {product}, flag {flag}");
                assert_eq!(puffco_product_label(&[2, flag, product, 0, 0, 0, 0, 0, 0, 0, 0]), expected,
                    "V2 product {product}, flag {flag}");
            }
            assert_eq!(puffco_product_label(&[0, 2, product, 0, 0, 0]), None, "V0 carries no product code");
            assert_eq!(puffco_product_label(&[1, 4, product]), None);
            assert_eq!(puffco_product_label(&[2, 4, product, 0, 0, 0, 0, 0, 0, 0, 0]), None);
            assert_eq!(puffco_product_label(&[3, 2, product]), None);
        }
        for n in 0..11 {
            let payload = [2, 2, 83, 0, 0, 0, 0, 0, 0, 0, 0];
            assert_eq!(puffco_product_label(&payload[..n]), None, "truncated V2 header {n}");
        }
        // Product bytes under an unrelated company ID never identify Puffco.
        let m = HashMap::from([(u16::MAX, vec![1, 2, 83])]);
        assert_eq!(advertisement_model_label("puffco", &m), None);
    }

    #[test]
    fn model_labels_do_not_depend_on_alias_or_service_family() {
        let mut m = HashMap::new();
        let pup = [crate::protocol::uuid(SVC_PUP)];
        let (_, h) = classify("Plasma", &m, &pup);
        assert_eq!(advertisement_model_label(&h, &m), None);
        m.insert(COMPANY_PUFFCO, vec![1, 2, 83]);
        let (_, h) = classify("Proxy", &m, &pup);
        assert_eq!(advertisement_model_label(&h, &m), Some("Peak Pro V2 · Plasma"));
        m.insert(carta_protocol::MANUFACTURER, b"{S3BL|TEST123~\x32^\x08}".to_vec());
        let (_, h) = classify("Peak", &m, &[]);
        assert_eq!(advertisement_model_label(&h, &m), Some("CARTA Sport"));
        m.insert(carta_protocol::MANUFACTURER, b"{Carta 2|TEST123~\x32^\x08}".to_vec());
        assert_eq!(advertisement_model_label(&h, &m), Some("CARTA 2"));
        m.insert(carta_protocol::MANUFACTURER, b"{S3XX|TEST123~\x32^\x08}".to_vec());
        assert_eq!(advertisement_model_label(&h, &m), None);
    }

    #[test]
    fn old_pickup_json_without_model_remains_compatible() {
        let d: ScannedDevice = serde_json::from_str(r#"{"id":"fixture","name":"Peak Pro V2","address":"","rssi":null,"is_puffco":true,"hint":"puffco","services":[]}"#).unwrap();
        assert!(d.is_compatible_candidate());
        assert_eq!(d.display_model(), "Puffco · model unknown");
    }

    #[test]
    fn discovery_support_distinguishes_protocol_hints_from_verified_capability() {
        let fixture = |hint: &str, is_puffco| ScannedDevice {
            id: "fixture".into(), name: "Peak Pro V2".into(), address: String::new(),
            rssi: None, is_puffco, hint: hint.into(), model_label: None, services: Vec::new(),
        };
        let lorax = fixture("lorax", true).candidate_support();
        assert_eq!(lorax, DeviceCandidateSupport::LoraxCandidate);
        assert!(lorax.can_attempt_connection());
        assert!(lorax.is_puffco_candidate());
        assert_eq!(fixture("proxy", true).candidate_support(), DeviceCandidateSupport::PuffcoCandidate);
        let carta = fixture("carta", false).candidate_support();
        assert_eq!(carta, DeviceCandidateSupport::CartaMonitorCandidate);
        assert!(carta.can_attempt_connection());
        assert!(!carta.is_puffco_candidate());
        let legacy = fixture("legacy", true);
        assert!(legacy.is_compatible_candidate(), "show update advice in scan");
        assert_eq!(legacy.candidate_support(), DeviceCandidateSupport::LegacyFirmware);
        assert!(!legacy.candidate_support().can_attempt_connection());
        assert_eq!(fixture("ble", false).candidate_support(), DeviceCandidateSupport::Unrecognized);
        assert!(!fixture("lorax", false).candidate_support().can_attempt_connection());
    }

    #[test]
    fn candidate_permission_is_invariant_under_model_label_changes() {
        use DeviceCandidateSupport::*;
        // Model strings are public display-only DTO metadata. A matching,
        // conflicting, omitted, unknown, or blank marketed label must never
        // change protocol evidence, visibility, or connection permission.
        for (hint, is_puffco, expected, visible, may_connect) in [
            ("lorax", true, LoraxCandidate, true, true),
            ("proxy", true, PuffcoCandidate, true, true),
            ("puffco", true, PuffcoCandidate, true, true),
            ("legacy", true, LegacyFirmware, true, false),
            ("carta", false, CartaMonitorCandidate, true, true),
            ("ble", false, Unrecognized, false, false),
            ("lorax", false, Unrecognized, false, false),
            ("legacy", false, Unrecognized, false, false),
        ] {
            for model_label in [None, Some("Peak Pro V2 · Plasma"), Some("Proxy · Onyx"),
                Some("CARTA Sport"), Some("Unmapped product"), Some("   ")] {
                let row = ScannedDevice {
                    id: "fixture".into(), name: "Configurable alias".into(), address: String::new(),
                    rssi: None, is_puffco, hint: hint.into(), model_label: model_label.map(str::to_owned),
                    services: Vec::new(),
                };
                let support = row.candidate_support();
                assert_eq!(support, expected, "{hint}, label {model_label:?}");
                assert_eq!(row.is_compatible_candidate(), visible, "{hint}, label {model_label:?}");
                assert_eq!(support.can_attempt_connection(), may_connect, "{hint}, label {model_label:?}");
                assert_eq!(support.is_puffco_candidate(), matches!(expected, LoraxCandidate | PuffcoCandidate));
            }
        }
    }

    #[test]
    fn sorting_puts_compatible_first_then_name() {
        let dev = |id: &str, name: &str, is_puffco: bool| ScannedDevice {
            id: id.into(),
            name: name.into(),
            address: id.into(),
            rssi: None,
            is_puffco,
            hint: if is_puffco { "puffco".into() } else { "ble".into() },
            model_label: None,
            services: Vec::new(),
        };
        let mut list = vec![
            dev("1", "Zebra", false),
            dev("2", "pupizzle", true),
            dev("3", "Alpha", false),
            dev("4", "Pimpco", true),
            dev("5", "", false),
        ];
        let mut carta = dev("6", "Carta", false);
        carta.hint = "carta".into();
        assert!(carta.is_compatible_candidate());
        assert!(!carta.is_puffco);
        list.push(carta);
        sort_devices(&mut list);
        let ids: Vec<&str> = list.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["6", "4", "2", "5", "3", "1"]);
    }
}