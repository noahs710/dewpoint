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
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::Duration;
use tokio::sync::{mpsc, watch, Mutex as AsyncMutex};
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;
const CONNECT_ATTEMPTS: u32 = 3;
const CONNECT_RETRY_DELAY: Duration = Duration::from_millis(700);
const BOND_POLL_INTERVAL: Duration = Duration::from_millis(500);
const BOND_MAX_POLLS: u32 = 24;
const BOND_FAIL_AFTER: u32 = 8;
/// Link health is checked while idle; a short radio hiccup must recover in place.
const LINK_CHECK_MS: u64 = 1500;
const LINK_MISSES_BEFORE_RECOVERY: u32 = 2;
const LINK_RECONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const SEND_WAIT_FOR_LINK: Duration = Duration::from_millis(3500);
/// Minimum spacing between streamed (non-Puffco / RSSI) scan updates.
const EMIT_INTERVAL: Duration = Duration::from_millis(150);
/// Poll cadence if the adapter event stream ever ends mid-scan.
const POLL_INTERVAL: Duration = Duration::from_millis(300);
/// RSSI change (dB) that counts as a visible update worth streaming.
const RSSI_REPORT_DELTA: i16 = 6;

type NotificationStream = Pin<Box<dyn futures::Stream<Item = ValueNotification> + Send>>;

fn recovery_backoff(failures: u32) -> Duration {
    const STEPS: [u64; 5] = [250, 600, 1200, 2000, 3000];
    Duration::from_millis(STEPS[(failures.saturating_sub(1) as usize).min(STEPS.len() - 1)])
}


/// Devices found by the last scan, keyed by platform peripheral id.
fn registry() -> &'static StdMutex<HashMap<String, Peripheral>> {
    static REG: OnceLock<StdMutex<HashMap<String, Peripheral>>> = OnceLock::new();
    REG.get_or_init(|| StdMutex::new(HashMap::new()))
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

pub async fn bluetooth_enabled() -> bool {
    match adapter().await {
        Ok(a) => matches!(a.adapter_state().await, Ok(CentralState::PoweredOn)),
        Err(_) => false,
    }
}

pub fn classify(name: &str, manufacturer: &HashMap<u16, Vec<u8>>, services: &[Uuid]) -> (bool, String) {
    let has = |u: &str| services.iter().any(|s| *s == crate::protocol::uuid(u));
    let lower = name.to_ascii_lowercase();
    let name_hit = lower.contains("puffco")
        || lower.contains("peak")
        || lower.contains("proxy")
        || lower.contains("pivot")
        || lower.contains("hot knife");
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

    pub fn is_compatible_candidate(&self) -> bool {
        self.is_puffco || self.hint == "carta"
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

#[derive(Default)]
struct ScanState {
    found: HashMap<String, ScannedDevice>,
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

impl ScanState {
    fn snapshot(&self) -> Vec<ScannedDevice> {
        let mut out: Vec<ScannedDevice> = self.found.values().cloned().collect();
        sort_devices(&mut out);
        out
    }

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
        if mode == ScanMode::PuffcoOnly && !dev.is_compatible_candidate() {
            return false;
        }
        let id = dev.id.clone();
        if let Ok(mut reg) = registry().lock() {
            reg.insert(id.clone(), p.clone());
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
            (Some(a), Some(b)) => (a - b).abs() >= RSSI_REPORT_DELTA,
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
    scan_until(timeout, mode, settle, None, on_update).await
}

pub(crate) async fn scan_until(
    timeout: Duration,
    mode: ScanMode,
    settle: Duration,
    target: Option<&str>,
    mut on_update: impl FnMut(Vec<ScannedDevice>) + Send,
) -> Result<Vec<ScannedDevice>, CoreError> {
    let adapter = adapter().await?;
    let mut events = adapter.events().await.map_err(map_ble_error)?;
    adapter.start_scan(ScanFilter::default()).await.map_err(map_ble_error)?;

    let deadline = Instant::now() + timeout;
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

    loop {
        let now = Instant::now();
        if now >= deadline || target.is_some_and(|id| state.found.contains_key(id))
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
    let _ = adapter.stop_scan().await;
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
        reg.clear();
    }
}

fn find_char(chars: &[Characteristic], uuid_str: &str) -> Option<Characteristic> {
    let want = crate::protocol::uuid(uuid_str);
    chars.iter().find(|c| c.uuid == want).cloned()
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

async fn subscribe_reply_stream(
    peripheral: &Peripheral,
    reply: &Characteristic,
    event: &Characteristic,
) -> Result<NotificationStream, btleplug::Error> {
    peripheral.connect().await?;
    peripheral.discover_services().await?;
    tune_control_link(peripheral).await;
    let stream = peripheral.notifications().await?;
    peripheral.subscribe(reply).await?;
    if let Err(error) = peripheral.subscribe(event).await {
        tracing::warn!("subscribing to event characteristic failed: {error}");
    }
    Ok(stream)
}

async fn recover_link(
    peripheral: &Peripheral,
    reply: &Characteristic,
    event: &Characteristic,
    notifications: &mpsc::Sender<Vec<u8>>,
    stop: &Arc<AtomicBool>,
    ready: &watch::Sender<bool>,
    keep_alive: &KeepAliveSlot,
    address: u64,
) -> Option<NotificationStream> {
    let _ = ready.send_replace(false);
    let mut failures = 0u32;
    loop {
        if stop.load(Ordering::Acquire) || notifications.is_closed() {
            return None;
        }
        let attempt = tokio::time::timeout(LINK_RECONNECT_TIMEOUT, async {
            let stream = subscribe_reply_stream(peripheral, reply, event)
                .await
                .map_err(|error| error.to_string())?;
            if !keepalive_present(keep_alive) {
                let keep_alive_retry = Arc::new(AtomicBool::new(false));
                schedule_keepalive(keep_alive, &keep_alive_retry, address, stop);
            }
            Ok::<_, String>(stream)
        })
        .await;
        match attempt {
            Ok(Ok(stream)) => {
                let _ = ready.send_replace(true);
                tracing::info!("Bluetooth link restored in place without a reconnect scan");
                return Some(stream);
            }
            Ok(Err(error)) => {
                failures = failures.saturating_add(1);
                tracing::debug!("in-place Bluetooth recovery attempt {failures} failed: {error}");
            }
            Err(_) => {
                failures = failures.saturating_add(1);
                tracing::debug!("in-place Bluetooth recovery attempt {failures} timed out");
            }
        }
        tokio::select! {
            _ = notifications.closed() => return None,
            _ = tokio::time::sleep(recovery_backoff(failures)) => {}
        }
    }
}

pub struct BleLink {
    peripheral: Peripheral,
    cmd_char: Characteristic,
    write_without_response: bool,
    rx: AsyncMutex<mpsc::Receiver<Vec<u8>>>,
    keep_alive: KeepAliveSlot,
    ready: watch::Receiver<bool>,
    force_reconnect: Arc<AtomicBool>,
    wake: Arc<tokio::sync::Notify>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for BleLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BleLink").field("id", &self.peripheral.id().to_string()).finish()
    }
}

async fn wait_for_link_ready(mut ready: watch::Receiver<bool>, wait: Duration) -> Result<(), CoreError> {
    if *ready.borrow() {
        return Ok(());
    }
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let is_ready = *ready.borrow();
        if is_ready {
            return Ok(());
        }
        match tokio::time::timeout_at(deadline, ready.changed()).await {
            Ok(Ok(())) => continue,
            Ok(Err(_)) => return Err(CoreError::NotConnected),
            Err(_) => return Err(CoreError::Timeout),
        }
    }
}

impl BleLink {
    async fn wait_until_ready(&self) -> Result<(), CoreError> {
        wait_for_link_ready(self.ready.clone(), SEND_WAIT_FOR_LINK).await
    }
}

#[async_trait]
impl Link for BleLink {
    fn mtu(&self) -> Option<u16> { Some(self.peripheral.mtu()) }
    async fn send(&self, data: Vec<u8>) -> Result<(), CoreError> {
        self.wait_until_ready().await?;
        let wt = if self.write_without_response { WriteType::WithoutResponse } else { WriteType::WithResponse };
        match self.peripheral.write(&self.cmd_char, &data, wt).await {
            Ok(()) => Ok(()),
            Err(error) => {
                self.force_reconnect.store(true, Ordering::Release);
                self.wake.notify_one();
                Err(map_ble_error(error))
            }
        }
    }

    async fn recv(&self) -> Result<Vec<u8>, CoreError> {
        let mut rx = self.rx.lock().await;
        match rx.recv().await {
            Some(v) => Ok(v),
            None => Err(CoreError::NotConnected),
        }
    }

    async fn disconnect(&self) {
        self.stop.store(true, Ordering::Release);
        self.wake.notify_one();
        if let Ok(mut keep_alive) = self.keep_alive.lock() {
            keep_alive.take();
        }
        let _ = self.peripheral.disconnect().await;
    }
}

fn registered_device(id: &str) -> Result<Peripheral, CoreError> {
    let reg = registry().lock().map_err(|_| CoreError::Other("registry lock poisoned".into()))?;
    reg.get(id).cloned().ok_or(CoreError::NotConnected)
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

pub async fn connect_peripheral(peripheral: &Peripheral) -> Result<(std::sync::Arc<dyn Link>, Vec<String>), CoreError> {
    let p = peripheral.clone();
    if matches!(p.properties().await, Ok(Some(props)) if scanned_from_props(&p, &props).hint == "carta") {
        return Err(CoreError::Unsupported("CARTA requires the read-only monitor".into()));
    }
    connect_and_discover(&p).await?;
    let address = u64::from(p.address());
    let stop = Arc::new(AtomicBool::new(false));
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
    if has_service(&p, carta_protocol::SERVICE_UUID) {
        if let Ok(mut slot) = keep_alive.lock() { slot.take(); }
        let _ = p.disconnect().await;
        return Err(CoreError::Unsupported("CARTA requires the read-only monitor".into()));
    }
    if !has_service(&p, SVC_LORAX) {
        let legacy = has_service(&p, SVC_LEGACY);
        if let Ok(mut slot) = keep_alive.lock() { slot.take(); }
        let _ = p.disconnect().await;
        if legacy {
            return Err(CoreError::Unsupported(
                "Legacy Peak Pro firmware (pre-Lorax) is not supported. Update the device with the official app first.".into(),
            ));
        }
        return Err(CoreError::Ble("This device does not expose the Puffco Lorax service. Put it in pairing mode and try again.".into()));
    }
    let _ = SVC_PUP;

    tune_control_link(&p).await;
    ensure_bonded(&p, &chars).await?;

    let mut cmd = find_char(&chars, CHAR_CMD);
    let mut reply = find_char(&chars, CHAR_REPLY);
    let mut event = find_char(&chars, CHAR_EVENT);
    if cmd.is_none() || reply.is_none() || event.is_none() {
        let _ = p.discover_services().await;
        chars = p.characteristics().into_iter().collect();
        cmd = find_char(&chars, CHAR_CMD);
        reply = find_char(&chars, CHAR_REPLY);
        event = find_char(&chars, CHAR_EVENT);
    }
    let (Some(cmd_char), Some(reply_char), Some(event_char)) = (cmd, reply, event) else {
        if let Ok(mut slot) = keep_alive.lock() { slot.take(); }
        let _ = p.disconnect().await;
        return Err(CoreError::Ble("Lorax characteristics are missing on this device".into()));
    };

    let mut stream = p.notifications().await.map_err(map_ble_error)?;
    if let Err(e) = p.subscribe(&reply_char).await {
        if let Ok(mut slot) = keep_alive.lock() { slot.take(); }
        let _ = p.disconnect().await;
        return Err(map_ble_error(e));
    }
    if let Err(e) = p.subscribe(&event_char).await {
        tracing::warn!("subscribing to event characteristic failed: {e}");
    }

    let (tx, rx) = mpsc::channel::<Vec<u8>>(128);
    let reply_uuid = crate::protocol::uuid(CHAR_REPLY);
    let event_uuid = crate::protocol::uuid(CHAR_EVENT);
    let (ready_tx, ready_rx) = watch::channel(true);
    let force_reconnect = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(tokio::sync::Notify::new());
    let supervisor = p.clone();
    let keep_alive_bg = keep_alive.clone();
    let stop_bg = stop.clone();
    let force_bg = force_reconnect.clone();
    let wake_bg = wake.clone();
    let reply_bg = reply_char.clone();
    let event_bg = event_char.clone();
    tokio::spawn(async move {
        let mut check = tokio::time::interval(Duration::from_millis(LINK_CHECK_MS));
        check.tick().await;
        let mut misses = 0u32;
        let keepalive_retry = Arc::new(AtomicBool::new(false));
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = wake_bg.notified() => {
                    if stop_bg.load(Ordering::Acquire) { break; }
                    if force_bg.swap(false, Ordering::AcqRel) {
                        match recover_link(&supervisor,&reply_bg,&event_bg,&tx,&stop_bg,&ready_tx,&keep_alive_bg,address).await {
                            Some(next) => { stream = next; misses = 0; }
                            None => break,
                        }
                    }
                }
                _ = check.tick() => {
                    if stop_bg.load(Ordering::Acquire) { break; }
                    if matches!(supervisor.is_connected().await, Ok(true)) {
                        misses = 0;
                        schedule_keepalive(&keep_alive_bg, &keepalive_retry, address, &stop_bg);
                    } else {
                        misses += 1;
                        if misses >= LINK_MISSES_BEFORE_RECOVERY {
                            misses = 0;
                            match recover_link(&supervisor,&reply_bg,&event_bg,&tx,&stop_bg,&ready_tx,&keep_alive_bg,address).await {
                                Some(next) => { stream = next; force_bg.store(false, Ordering::Release); }
                                None => break,
                            }
                        }
                    }
                }
                notification = stream.next() => {
                    let Some(n) = notification else {
                        if stop_bg.load(Ordering::Acquire) { break; }
                        match recover_link(&supervisor,&reply_bg,&event_bg,&tx,&stop_bg,&ready_tx,&keep_alive_bg,address).await {
                            Some(next) => { stream = next; misses = 0; continue; }
                            None => break,
                        }
                    };
                    if n.uuid == reply_uuid || n.uuid == event_uuid {
                        misses = 0;
                        if tx.send(n.value).await.is_err() { break; }
                    }
                }
            }
        }
    });

    let write_without_response = cmd_char.properties.contains(CharPropFlags::WRITE_WITHOUT_RESPONSE);
    let link = BleLink {
        peripheral: p,
        cmd_char,
        write_without_response,
        rx: AsyncMutex::new(rx),
        keep_alive,
        ready: ready_rx,
        force_reconnect,
        wake,
        stop,
    };
    Ok((std::sync::Arc::new(link), Vec::new()))
}

/// Read the Lorax version characteristic (2 bytes) from a connected device for diagnostics.
pub async fn read_version_char(id: &str) -> Result<Vec<u8>, CoreError> {
    let peripheral = {
        let reg = registry().lock().map_err(|_| CoreError::Other("registry lock poisoned".into()))?;
        reg.get(id).cloned().ok_or(CoreError::NotConnected)?
    };
    let chars: Vec<Characteristic> = peripheral.characteristics().into_iter().collect();
    let v = find_char(&chars, CHAR_VERSION).ok_or_else(|| CoreError::Ble("version characteristic missing".into()))?;
    peripheral.read(&v).await.map_err(map_ble_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_send_wait_ends_when_link_returns_times_out_or_closes() {
        let (tx, rx) = watch::channel(false);
        let waiting = tokio::spawn(wait_for_link_ready(rx, Duration::from_secs(1)));
        tokio::task::yield_now().await;
        tx.send_replace(true);
        assert!(waiting.await.unwrap().is_ok());
        let (_tx, rx) = watch::channel(false);
        assert!(matches!(wait_for_link_ready(rx, Duration::from_millis(20)).await, Err(CoreError::Timeout)));
        let (tx, rx) = watch::channel(false);
        drop(tx);
        assert!(matches!(wait_for_link_ready(rx, Duration::from_secs(1)).await, Err(CoreError::NotConnected)));
        let (_tx, rx) = watch::channel(true);
        assert!(wait_for_link_ready(rx, Duration::from_millis(1)).await.is_ok());
    }

    #[test]
    fn recovery_backoff_grows_and_stays_bounded() {
        let delays = (1..=8).map(recovery_backoff).collect::<Vec<_>>();
        assert_eq!(delays[0], Duration::from_millis(250));
        assert!(delays.windows(2).all(|pair| pair[1] >= pair[0]) || delays[3] == delays[4]);
        assert_eq!(delays[4], Duration::from_millis(3000));
        assert_eq!(delays[7], Duration::from_millis(3000));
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