use crate::achievements::{level_for, views as achievement_views, AchievementView, ACHIEVEMENTS};
use crate::ble::{self, ScannedDevice};
use crate::codec::{encode_rgb_for, Rgb, Value};
use crate::curve::Curve;
use crate::daily::{self, DailyInfo};
use crate::device::PuffcoDevice;
use crate::display_temp::DisplayTemperatureState;
use crate::carta_transport::{CartaMonitor, CartaMonitorState};
use crate::error::{CoreError, StartStage};
use crate::fields::{Family, OpState, ChamberType, START_MIN_BATTERY_PCT, SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F, UI_TEMP_MIN_F, UI_DURATION_MIN_S, UI_DURATION_MAX_S, validated_emergency_cutoff_f};
use crate::lantern::{self, LanternFrame, LanternKind, LedParams};
use crate::led_show::{self, LedShow};
use crate::profile::{Profile, SLOT_COUNT};
use crate::scoring::{live_measurement, SessionKind, TracePoint};
use crate::session::SessionRecord;
use crate::snapshot::*;
use crate::store::{LedPrefs, LedSchedule, Store, StoreData};
use crate::virtual_dev::virtual_link;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch, Notify};

const CURVE_SLOT: u8 = 3;
const CURVE_VAULT_LEAVES: [&str; 7] = ["name", "temp", "time", "colr", "btmp", "btim", "intn"];
const POLL_HEATING_MS: u64 = 280;
const POLL_IDLE_MS: u64 = 600;
const SLOW_REFRESH_MS: u64 = 30_000;
const POLL_FAIL_HEATING_GRACE_MS: u64 = 6_000;
const POLL_FAIL_IDLE_GRACE_MS: u64 = 15_000;
const TELEMETRY_STALE_MS: u64 = 4_000;
const TRACE_MIN_DT_MS: u64 = 150;
// Retain start context during the existing 20-second observation window, but
// never let an unobserved start hint lock every subsequent scoped operation.
const START_HINT_MAX_MS: u64 = 20_000;
const PREHEAT_TIMEOUT_MS: u64 = 45_000;
const STOP_GRACE_MS: u64 = 5_000;
// A scoped Start/Select/Curve admission performs a bounded, read-only pass over
// profile leaves plus chamber/battery/thermal/slot/state. Real BLE round trips
// routinely total more than 1.5 s; keep a ceiling without rejecting a working link.
const ADMISSION_READ_TIMEOUT: Duration = Duration::from_millis(5_000);
const LANTERN_SEED: u64 = 0x5EED_DAB1;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Millisecond observations are monotonic except for the separately reported
/// Unix receive timestamp, which is used for presentation only.
fn host_duration_ms(end: Instant, start: Instant) -> u64 {
    u64::try_from(end.saturating_duration_since(start).as_millis()).unwrap_or(u64::MAX)
}

fn decode_active_slot(value: f64) -> Option<u8> {
    (value.is_finite() && value.fract() == 0.0
        && (0.0..=(SLOT_COUNT - 1) as f64).contains(&value))
        .then(|| value as u8)
}

fn slot_observation_due(state: OpState, previous: OpState, last: Option<Instant>, now: Instant) -> bool {
    // Immediate when entering/leaving profile selection; otherwise no faster
    // than 1200 ms, independent of any fast display refresh.
    matches!(state, OpState::Idle | OpState::TempSelect)
        && (state != previous
            || last.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(1200)))
}

fn temp_cadence_observation(
    previous: Option<Instant>,
    batch_start: Instant,
    received: Instant,
    batch_end: Instant,
    received_unix_ms: u64,
) -> TemperatureCadence {
    TemperatureCadence {
        received_unix_ms,
        sample_interval_ms: previous.map(|at| host_duration_ms(received, at)),
        temp_request_ms: host_duration_ms(received, batch_start),
        read_batch_ms: host_duration_ms(batch_end, batch_start),
        poll_cycle_ms: None,
    }
}

/// For a successful short, quiescent idle batch only, count elapsed work
/// toward the existing nominal interval. Retain at least half that interval
/// as wire-quiet time and the full legacy cooldown after a slow/failed batch.
/// Never catch up missed polls or alter an active control loop's cadence.
fn poll_link_lost(poll_fails: u32, fail_since: Option<Instant>, now: Instant, grace_ms: u64) -> bool {
    poll_fails >= 3 && fail_since.is_some_and(|since| now.saturating_duration_since(since) >= Duration::from_millis(grace_ms))
}

fn idle_poll_delay(interval: Duration, elapsed: Duration, eligible: bool) -> Duration {
    if !eligible || elapsed >= interval {
        return interval;
    }
    interval.saturating_sub(elapsed).max(interval / 2)
}

fn now_rfc3339() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// Unique identity for a persisted vault backup so a finishing run can only clear its own backup.
fn fresh_vault_stamp() -> String {
    format!("{}#{}", now_rfc3339(), &uuid::Uuid::new_v4().simple().to_string()[..8])
}

pub fn friendly_error(e: &CoreError) -> String {
    match e {
        CoreError::NotConnected => "Device is not connected.".into(),
        CoreError::Timeout => "The device did not respond in time.".into(),
        CoreError::NotPaired(msg) => msg.clone(),
        CoreError::Unsupported(msg) => msg.clone(),
        CoreError::Invalid(msg) => msg.clone(),
        CoreError::Lorax(code) => format!("The device rejected the command (code 0x{code:02X})."),
        CoreError::Storage(msg) => format!("Storage error: {msg}"),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone)]
pub enum Op {
    Scan,
    StartupScan,
    /// Owner-scoped startup: never acquire a target other than the one captured
    /// by the UI before its asynchronous request was queued.
    StartupScanFor { expected_id: String },
    /// Cancel automatic acquisition while it is still scanning for this saved
    /// target. Does not interrupt an in-flight BLE connection or disconnect it.
    CancelAutoConnect { expected_id: String },
    RememberDevice(bool),
    Connect { id: String },
    /// Picker-only connection from an exact supported row in the current scan.
    /// Revalidate even if ScanDone wins the actor race before this op executes.
    ConnectDiscovered { id: String },
    ConnectSimulator { family: Family },
    Disconnect,
    DisconnectCarta { id: String, generation: u64 },
    RefreshAll,
    Start { slot: Option<u8> },
    /// Start the selected profile while applying a temporary session-length override.
    StartTimed { slot: Option<u8>, duration_s: f64 },
    Stop,
    Boost,
    AddTemp { delta_f: f64 },
    AddTime { delta_s: f64 },
    SelectSlot { slot: u8 },
    QuickTemp { temp_f: f64 },
    PowerOff,
    Sleep,
    Wake,
    SaveProfile { profile: Profile },
    /// Internal scoped UI operation; the rendered baseline must still match
    /// the actual slot at execution time. Legacy unscoped API is unchanged.
    SaveProfileIfCurrent { profile: Profile, expected: Profile },
    ReloadProfiles,
    SaveCurve { curve: Curve },
    ResetCurvePresets,
    DeleteCurve { id: String },
    ImportCurve { code: String },
    MarkCurveShared { id: String },
    RunCurve { id: String },
    StopCurve,
    SetCurveDriver { live: bool },
    LanternSelect { kind: LanternKind, color: Rgb },
    LanternStart { kind: LanternKind, color: Rgb },
    LanternStartWith { kind: LanternKind, color: Rgb, params: LedParams },
    LanternStop,
    SetLedParams { params: LedParams },
    SetAutoSessionLed { on: bool },
    SetLedSchedule { schedule: LedSchedule },
    RunLedShow { id: String },
    StopLedShow,
    SaveLedShow { show: LedShow },
    DeleteLedShow { id: String },
    SetBrightness { value: u8 },
    SetStealth { on: bool },
    SetReadySlot { slot: Option<u8> },
    SetDeviceName { name: String },
    UpdateSettings(Box<SettingsPatch>),
    DeleteSession { id: String },
    ClearSessions,
    DismissResult,
    RerollDaily,
    DismissDaily,
    ShowDaily,
    SetApiStatus { running: bool, port: u16 },
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SettingsPatch {
    pub api_enabled: Option<bool>,
    pub api_port: Option<u16>,
    pub auto_record: Option<bool>,
    pub emergency_cutoff: Option<bool>,
    pub emergency_cutoff_f: Option<f64>,
    pub notify_unlocks: Option<bool>,
    pub curve_driver_live: Option<bool>,
    pub live_scoring: Option<bool>,
    pub onboarding_done: Option<bool>,
    pub pairing_experienced: Option<bool>,
    pub pairing_tutorial_done: Option<bool>,
    pub minimize_to_tray: Option<bool>,
    pub theme: Option<String>,
    pub window_opacity: Option<f32>,
    pub hud_opacity: Option<f32>,
    pub voice_input: Option<Option<crate::store::VoiceInput>>,
    pub last_device_family: Option<crate::fields::DeviceFamily>,
}

/// Connection identity observed by a caller for a single physical Puffco
/// control. This is not a reconnect identifier or durable authorization.
/// Scoped commands compare it again inside the serialized Host task directly
/// before the existing Op handler, so a queued action cannot target a new link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhysicalDeviceScope {
    transport_id: String,
    serial: String,
    family: Family,
    epoch: u64,
}

impl PhysicalDeviceScope {
    pub fn from_snapshot(snapshot: &Snapshot) -> Option<Self> {
        Self::from_parts(
            &snapshot.connection,
            snapshot.device.as_ref(),
            snapshot.carta.is_some(),
            snapshot.live.temp_display_epoch,
        )
    }

    fn from_parts(
        connection: &ConnectionInfo,
        device: Option<&DeviceInfo>,
        carta: bool,
        epoch: Option<u64>,
    ) -> Option<Self> {
        if carta || connection.status != ConnStatus::Connected {
            return None;
        }
        let device = device?;
        if device.is_demo || device.serial.trim().is_empty() {
            return None;
        }
        let transport_id = connection.device_id.as_ref()?.clone();
        if transport_id.trim().is_empty() {
            return None;
        }
        Some(Self {
            transport_id,
            serial: device.serial.clone(),
            family: device.family,
            epoch: epoch.filter(|epoch| *epoch != 0)?,
        })
    }

    /// A second snapshot can be used to reject stale UI events early; the
    /// Host-side comparison is still required because this is just a snapshot.
    pub fn matches_snapshot(&self, snapshot: &Snapshot) -> bool {
        Self::from_snapshot(snapshot).as_ref() == Some(self)
    }
}

/// Operations that require a currently connected device even before dispatch.
/// Never carry power, ready-mode or other exact-device commands into a new owner.
fn requires_current_device(op: &Op) -> bool {
    matches!(op, Op::PowerOff | Op::Sleep | Op::Wake | Op::SetReadySlot { .. }
        | Op::SetDeviceName { .. } | Op::SetBrightness { .. } | Op::SetStealth { .. }
        | Op::LanternStart { .. } | Op::LanternStartWith { .. } | Op::LanternStop | Op::RunLedShow { .. })
}
/// These can be purely local when disconnected, but may issue lighting writes
/// if a connected owner exists. Capture either that owner or the absence of one.
fn requires_device_or_local_scope(op: &Op) -> bool {
    matches!(op, Op::SetLedParams { .. } | Op::SetLedSchedule { .. }
        | Op::StopLedShow | Op::DeleteLedShow { .. })
}
/// Operations whose queued intent requires a captured connection, including
/// an exact profile/session guard for a heater-affecting request.
fn requires_observed_scope(op: &Op) -> bool {
    requires_current_device(op) || requires_device_or_local_scope(op) || matches!(op, Op::Start { .. } | Op::StartTimed { .. } | Op::Stop | Op::StopCurve
        | Op::Boost | Op::AddTemp { .. } | Op::AddTime { .. } | Op::QuickTemp { .. }
        | Op::SelectSlot { .. } | Op::SaveProfile { .. } | Op::RunCurve { .. })
}

fn scoped_current_device_action(op: &Op) -> bool {
    requires_current_device(op) || matches!(
        op,
        Op::Disconnect | Op::RememberDevice(_)
            | Op::SaveProfileIfCurrent { .. }
            | Op::LanternSelect { .. } | Op::LanternStart { .. }
            | Op::LanternStartWith { .. } | Op::LanternStop
            | Op::SetLedParams { .. } | Op::SetBrightness { .. } | Op::SetStealth { .. }
            | Op::SetAutoSessionLed { .. } | Op::SetLedSchedule { .. }
            | Op::RunLedShow { .. } | Op::StopLedShow
            | Op::SaveLedShow { .. } | Op::DeleteLedShow { .. }
    )
}

/// Expected click-time control state. This is an extra condition on the
/// existing operation, not a new heater command or authorization bypass.
#[derive(Debug, Clone, PartialEq)]
pub enum PhysicalControlGuard {
    EmergencyStop,
    Idle { expected_active_slot: Option<u8>, expected_profile: Profile },
    ProfileHeating {
        expected_active_slot: u8,
        expected_profile: Profile,
        expected_session_started_at: String,
        expected_target_f: f64,
        expected_total_s: f64,
    },
}
#[derive(Debug, Clone)]
pub struct PhysicalControlScope {
    device: PhysicalDeviceScope,
    guard: PhysicalControlGuard,
    observed_live_updated_ms: u64,
}
impl PhysicalControlScope {
    pub fn new(device: PhysicalDeviceScope, guard: PhysicalControlGuard, observed_live_updated_ms: u64) -> Self {
        Self { device, guard, observed_live_updated_ms }
    }
    pub fn device_scope(&self) -> &PhysicalDeviceScope { &self.device }
    fn matches_operation(&self, op: &Op) -> bool {
        match (&self.guard, op) {
            (PhysicalControlGuard::EmergencyStop, Op::Stop | Op::StopCurve) => true,
            (PhysicalControlGuard::Idle { expected_active_slot, expected_profile }, Op::SelectSlot { slot }) =>
                *slot == expected_profile.slot && *expected_active_slot != Some(*slot),
            (PhysicalControlGuard::Idle { expected_active_slot, expected_profile }, Op::Start { slot }) =>
                *slot == *expected_active_slot && *slot == Some(expected_profile.slot),
            (PhysicalControlGuard::Idle { expected_active_slot, expected_profile }, Op::StartTimed { slot, duration_s }) =>
                *slot == *expected_active_slot && *slot == Some(expected_profile.slot)
                && duration_s.is_finite() && (UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(duration_s),
            (PhysicalControlGuard::Idle { expected_active_slot, expected_profile }, Op::QuickTemp { temp_f }) =>
                *expected_active_slot == Some(expected_profile.slot) && temp_f.is_finite()
                && (UI_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(temp_f) && *temp_f != expected_profile.temp_f,
            (PhysicalControlGuard::ProfileHeating { expected_active_slot, expected_profile, .. }, Op::Boost) =>
                *expected_active_slot == expected_profile.slot,
            (PhysicalControlGuard::ProfileHeating { expected_active_slot, expected_profile, .. }, Op::AddTemp { delta_f }) =>
                *expected_active_slot == expected_profile.slot && matches!(*delta_f, -10.0 | 10.0),
            (PhysicalControlGuard::ProfileHeating { expected_active_slot, expected_profile, .. }, Op::AddTime { delta_s }) =>
                *expected_active_slot == expected_profile.slot && matches!(*delta_s, -10.0 | 10.0),
            _ => false,
        }
    }
}

// A single-use history authorization ties the exact displayed/confirmed evidence
// to this Engine/Store instance. The host compares it again under the same
// Store lock used for the destructive mutation. It is not permission by itself.
#[derive(Debug, PartialEq, Eq)]
struct HistoryFingerprint {
    id: String,
    sha256: [u8; 32],
}

#[derive(Debug)]
enum HistoryExpectation {
    Delete(HistoryFingerprint),
    Clear(Vec<HistoryFingerprint>),
}

pub struct HistoryScope {
    owner: std::sync::Weak<StdMutex<Store>>,
    expectation: HistoryExpectation,
}

/// Authoritative full list, NOT the 300-summary Snapshot window. A frontend must
/// display the complete count and confirm the captured scope before consuming it.
pub struct HistoryClearEvidence {
    pub sessions: Vec<SessionSummary>,
    scope: HistoryScope,
}
impl HistoryClearEvidence {
    pub fn into_scope(self) -> HistoryScope { self.scope }
}

impl HistoryScope {
    fn matches_operation(&self, op: &Op) -> bool {
        match (&self.expectation, op) {
            (HistoryExpectation::Delete(record), Op::DeleteSession { id }) => record.id == *id,
            (HistoryExpectation::Clear(_), Op::ClearSessions) => true,
            _ => false,
        }
    }
    fn belongs_to(&self, store: &Arc<StdMutex<Store>>) -> bool {
        self.owner.upgrade().is_some_and(|owner| Arc::ptr_eq(&owner, store))
    }
}

fn history_error() -> CoreError {
    CoreError::Invalid("Session history changed or confirmation evidence is incomplete; nothing was deleted. Review the latest history and confirm again.".into())
}

// Reject nonfinite data strictly, rather than letting serde_json normalize
// different NaN/Infinity values into identical nulls. Exhaustive destructuring
// intentionally catches future record/score/metric field additions at compile time.
fn history_record_is_finite(record: &SessionRecord) -> bool {
    use crate::scoring::{DrawEstimate, ScoreBreakdown, SessionMetrics};
    let SessionRecord {
        id, started_at: _, ended_at: _, device_name: _, device_serial: _, family: _,
        kind: _, profile_slot: _, profile_name: _, curve_id: _, curve_name: _,
        chamber: _, battery_start: _, battery_end: _,
        planned_duration_s, target_temp_f, trace, heater_power, score,
    } = record;
    if id.trim().is_empty() || id.chars().any(char::is_control)
        || !planned_duration_s.is_finite() || !target_temp_f.is_finite()
        || trace.iter().any(|TracePoint { t, target_f, actual_f }| !t.is_finite() || !target_f.is_finite() || !actual_f.is_finite())
        || heater_power.iter().flatten().any(|v| !v.is_finite())
    { return false; }
    let Some(score) = score else { return true; };
    let ScoreBreakdown { draw_estimate, measurement, total, grade: _, xp: _, stability, precision,
        extraction, completion, smoothness, consistency, pull, scoring_version: _,
        tags: _, summary: _, metrics } = score;
    if ![total, stability, precision, extraction, completion, smoothness, consistency, pull]
        .into_iter().all(|v| v.is_finite())
        || draw_estimate.as_ref().is_some_and(|DrawEstimate { events: _, consistency_pct }| !consistency_pct.is_finite())
        || measurement.as_ref().is_some_and(|m| !m.finite())
    { return false; }
    let SessionMetrics { duration_s, planned_duration_s, avg_temp_f, min_temp_f, max_temp_f,
        avg_target_f, start_temp_f, end_temp_f, mean_abs_error_f, stability_f, overshoot_f,
        stable_pct, extraction_pct, completion_pct, pull_f, samples: _ } = metrics;
    [duration_s, planned_duration_s, avg_temp_f, min_temp_f, max_temp_f, avg_target_f,
        start_temp_f, end_temp_f, mean_abs_error_f, stability_f, overshoot_f, stable_pct,
        extraction_pct, completion_pct, pull_f].into_iter().all(|v| v.is_finite())
}

fn history_fingerprint(record: &SessionRecord) -> Result<HistoryFingerprint, CoreError> {
    use sha2::{Digest, Sha256};
    if !history_record_is_finite(record) { return Err(history_error()); }
    // Existing record is an ordered, fully serialized struct (no unordered maps).
    // Hash every field, including score, trace and heater-power values.
    let bytes = serde_json::to_vec(record).map_err(|_| history_error())?;
    Ok(HistoryFingerprint { id: record.id.clone(), sha256: Sha256::digest(bytes).into() })
}

fn history_complete_fingerprints(records: &[SessionRecord]) -> Result<Vec<HistoryFingerprint>, CoreError> {
    // The store's hard limit bounds one explicit full confirmation. Deny malformed
    // oversized/duplicate data, never silently truncate it to a partial scope.
    if records.is_empty() || records.len() > crate::store::MAX_STORED_SESSIONS { return Err(history_error()); }
    let mut ids = std::collections::HashSet::with_capacity(records.len());
    let mut evidence = Vec::with_capacity(records.len());
    for record in records {
        if !ids.insert(record.id.as_str()) { return Err(history_error()); }
        evidence.push(history_fingerprint(record)?);
    }
    Ok(evidence)
}

fn history_find_unique<'a>(records: &'a [SessionRecord], id: &str) -> Result<(usize, &'a SessionRecord), CoreError> {
    let mut found = records.iter().enumerate().filter(|(_, r)| r.id == id);
    let one = found.next().ok_or_else(history_error)?;
    if found.next().is_some() { return Err(history_error()); }
    Ok(one)
}

/// Single-use, owner-bound permission for one canonical stored curve.
/// Construct at display/confirmation time, not after the user confirms.
pub struct CurveRunScope {
    owner: std::sync::Weak<StdMutex<Store>>,
    device: PhysicalDeviceScope,
    curve: Curve,
    active: Profile,
    scratch: Profile,
    observed_live_updated_ms: u64,
    captured_ms: u64,
    curve_driver_live: bool,
    emergency_cutoff: bool,
    emergency_cutoff_f: f64,
}
impl CurveRunScope {
    pub fn device_scope(&self) -> &PhysicalDeviceScope { &self.device }
    fn matches_operation(&self, op: &Op) -> bool {
        matches!(op, Op::RunCurve { id } if id == &self.curve.id)
    }
    fn belongs_to(&self, store: &Arc<StdMutex<Store>>) -> bool {
        self.owner.upgrade().is_some_and(|owner| Arc::ptr_eq(&owner, store))
    }
}
fn curve_scope_error(reason:&str)->CoreError {
    CoreError::Invalid(format!("Scoped curve run denied: {reason}. Nothing was applied."))
}
fn canonical_curve(data:&StoreData, expected:&Curve)->Result<(),CoreError>{
    if expected.id.is_empty(){return Err(curve_scope_error("missing curve identity"));}
    expected.validate()?;
    let mut matching=data.all_curves().into_iter().filter(|curve|curve.id==expected.id);
    let current=matching.next().ok_or_else(||curve_scope_error("stored curve missing"))?;
    current.validate()?;
    // Compare complete serialized structures, including float representation,
    // metadata and order; no normalization or id-only re-fetch at admission.
    let current_bytes=serde_json::to_vec(&current).map_err(|_|curve_scope_error("invalid current curve serialization"))?;
    let expected_bytes=serde_json::to_vec(expected).map_err(|_|curve_scope_error("invalid expected curve serialization"))?;
    if matching.next().is_some() || current_bytes!=expected_bytes{
        return Err(curve_scope_error("stored curve changed or ambiguous"));
    }
    if data.curve_vault.is_some(){return Err(curve_scope_error("previous scratch backup still pending"));}
    Ok(())
}
/// Validate bytes without re-encoding: only this exact proven scratch image
/// may become the scoped vault. Unknown complete color bytes remain opaque.
fn check_curve_backup_leaf(family:Family,expected:&Profile,leaf:&str,raw:&[u8])->Result<(),CoreError>{
    use crate::profile::ProfileLightingFormat as F;
    let denied=||curve_scope_error("scratch/active profile wire leaf invalid or changed");
    if raw.is_empty(){return Err(denied());}
    match leaf {
        "name"=>{
            let text=std::str::from_utf8(raw).map_err(|_|denied())?.trim_end_matches('\0');
            if text!=expected.name||text.trim().is_empty(){return Err(denied());}
        }
        "colr"=>{
            if !crate::codec::complete_profile_lamp_if_recognized(raw){return Err(denied());}
            let(format,color)=crate::codec::profile_lighting_format(raw);
            if format!=expected.lighting_format || matches!(format,F::Unknown)
                || color.is_some_and(|value|value!=expected.color){return Err(denied());}
            // Opaque is accepted as complete raw bytes, never normalized or
            // inferred from the tolerant display color. read_complete owns
            // its stat/offset/size checks and write_profile_color_raw restores
            // exact bytes (including valid unrecognized mood objects).
        }
        "temp"|"time"|"btmp"|"btim"|"intn"=>{
            // Actual profile numeric encoders emit one 32-bit scalar; the
            // tolerant decoder may otherwise substitute 0 for malformed boost
            // temperature/intensity. Reject invalid before decode.
            if raw.len()!=4 || (family==Family::Peak&&crate::codec::read_f32(raw).is_none())
                || (family==Family::Proxy&&crate::codec::read_i32(raw).is_none()){return Err(denied());}
            let want=match leaf{"temp"=>expected.temp_f,"time"=>expected.duration_s,"btmp"=>expected.boost_temp_f,
                "btim"=>expected.boost_time_s,_=>expected.intensity};
            let value=crate::codec::decode_profile_leaf(leaf,family,raw)?.as_f64().ok_or_else(denied)?;
            if !value.is_finite()||value!=want{return Err(denied());}
        }
        _=>return Err(denied()),
    }
    Ok(())
}

const CURVE_REVIEW_MAX_MS:u64=30_000;
fn check_curve_scope(scope:&CurveRunScope,op:&Op,observed:ControlObservation<'_>,now:u64)->Result<(),CoreError>{
    if !scope.matches_operation(op){return Err(curve_scope_error("operation/curve mismatch"));}
    let live=observed.live;
    if live.stale || !control_fresh(scope.observed_live_updated_ms,scope.captured_ms)
        || !now.checked_sub(scope.captured_ms).is_some_and(|age|age<=CURVE_REVIEW_MAX_MS)
        || !control_fresh(live.updated_ms,now) || live.updated_ms<scope.observed_live_updated_ms{return Err(curve_scope_error("stale telemetry"));}
    if observed.scanning || observed.pending_start || observed.curve || observed.recording.is_some()
        || live.heating || !matches!(live.state,OpState::Idle|OpState::TempSelect){return Err(curve_scope_error("device busy or not idle"));}
    if observed.active_slot!=Some(scope.active.slot) || control_profile(observed.profiles,scope.active.slot,scope.device.family,observed.chamber)?!=&scope.active
        || curve_scratch_profile(observed.profiles,CURVE_SLOT,scope.device.family)?!=&scope.scratch{return Err(curve_scope_error("active or scratch profile changed"));}
    let settings=observed.settings;
    if settings.curve_driver_live!=scope.curve_driver_live || settings.emergency_cutoff!=scope.emergency_cutoff
        || settings.emergency_cutoff_f!=scope.emergency_cutoff_f{return Err(curve_scope_error("curve driver or thermal settings changed"));}
    if !live.battery_pct.is_finite() || !(START_MIN_BATTERY_PCT..=100.0).contains(&live.battery_pct)
        || matches!(observed.chamber,ChamberType::Unknown|ChamberType::None){return Err(curve_scope_error("battery or chamber unavailable"));}
    control_thermal(settings,scope.device.family,live.temp_f,live.heater_raw_f,live.heater_raw_status,true)?;
    for key in &scope.curve.keyframes {control_target(settings,key.temp_f,SAFE_TEMP_MIN_F)?;}
    Ok(())
}

enum ScopedAdmission {
    Device(PhysicalDeviceScope),
    Control(PhysicalControlScope),
    History(HistoryScope),
    Curve(CurveRunScope),
    // Disconnected-only local intent must not acquire a new device at dispatch.
    LocalWithoutDevice,
    // Test/simulator compatibility is explicitly tied to the observed demo
    // epoch, never an unscoped request that can later target physical hardware.
    Simulator { family: Family, epoch: u64 },
}

struct ControlObservation<'a> {
    active_slot: Option<u8>,
    profiles: &'a [Profile],
    live: &'a LiveTelemetry,
    settings: &'a crate::store::Settings,
    chamber: ChamberType,
    recording: Option<(&'a str, Option<u8>, bool)>,
    pending_start: bool,
    curve: bool,
    scanning: bool,
}

// Pure policy used both before and after the read-only wire admission.
fn control_denied(reason: &str) -> CoreError {
    CoreError::Invalid(format!("Scoped control denied: {reason}. Nothing was applied."))
}
fn unique_control_profile(profiles: &[Profile], slot: u8) -> Result<&Profile, CoreError> {
    if slot as usize >= SLOT_COUNT { return Err(control_denied("invalid slot")); }
    let mut matching = profiles.iter().filter(|p| p.slot == slot);
    let p = matching.next().ok_or_else(|| control_denied("missing profile"))?;
    if matching.next().is_some() { return Err(control_denied("ambiguous profile")); }
    Ok(p)
}
fn control_profile(profiles: &[Profile], slot: u8, family: Family, chamber: ChamberType) -> Result<&Profile, CoreError> {
    let p = unique_control_profile(profiles, slot)?;
    p.validate_activation(family, chamber)?;
    Ok(p)
}
fn curve_scratch_profile(profiles: &[Profile], slot: u8, family: Family) -> Result<&Profile, CoreError> {
    let p = unique_control_profile(profiles, slot)?;
    if family == Family::Peak {
        p.validate_selection(family)?;
    } else {
        p.validate()?;
    }
    Ok(p)
}
fn control_fresh(updated: u64, now: u64) -> bool {
    updated != 0 && now.checked_sub(updated).is_some_and(|age| age <= TELEMETRY_STALE_MS)
}
fn control_cutoff(settings: &crate::store::Settings) -> Result<Option<f64>, CoreError> {
    if !settings.emergency_cutoff { return Ok(None); }
    let limit = validated_emergency_cutoff_f(settings.emergency_cutoff_f)
        .ok_or_else(|| control_denied("invalid thermal limit"))?;
    Ok(Some(limit))
}
fn control_target(settings: &crate::store::Settings, value: f64, min: f64) -> Result<(), CoreError> {
    if !value.is_finite() || !(min..=SAFE_TEMP_MAX_F).contains(&value)
        || control_cutoff(settings)?.is_some_and(|limit| value >= limit)
    { return Err(control_denied("temperature outside safe bounds")); }
    Ok(())
}
fn control_thermal(
    settings: &crate::store::Settings, family: Family, temp: f64,
    heater: Option<f64>, status: HeaterRawStatus, start: bool,
) -> Result<(), CoreError> {
    if !temp.is_finite() || temp <= 0.0 || (start && temp >= 580.0) {
        return Err(control_denied("chamber temperature unavailable or too high"));
    }
    if let Some(limit) = control_cutoff(settings)? {
        if temp >= limit {
            return Err(control_denied("chamber reached emergency thermal limit"));
        }
        match (family, heater, status) {
            (_, Some(value), HeaterRawStatus::Measured) if value.is_finite() && value > 0.0 => {
                if value >= limit {
                    return Err(control_denied("secondary heater reached emergency thermal limit"));
                }
            }
            // Toad's official operational temperature is userHeaterTemp, and
            // tcrt's exact i32::MIN denotes unavailable. Only that explicit
            // Proxy observation is optional; the primary remains mandatory.
            (Family::Proxy, None, HeaterRawStatus::Unavailable) => {}
            _ => return Err(control_denied("secondary heater temperature unverified")),
        }
    }
    Ok(())
}
async fn read_control_heater(
    settings: &crate::store::Settings, dev: &PuffcoDevice,
) -> Result<(Option<f64>, HeaterRawStatus), CoreError> {
    if control_cutoff(settings)?.is_none() {
        return Ok((None, HeaterRawStatus::Unobserved));
    }
    let measured = dev.read_heater_raw_temperature().await?;
    let status = if measured.is_some() { HeaterRawStatus::Measured } else { HeaterRawStatus::Unavailable };
    Ok((measured, status))
}
fn control_start_safety(
    settings: &crate::store::Settings, family: Family, profile: &Profile, battery: f64,
    chamber: ChamberType, temp: f64, heater: Option<f64>, status: HeaterRawStatus,
) -> Result<(), CoreError> {
    profile.validate_activation(family, chamber)?;
    control_target(settings, profile.temp_f, SAFE_TEMP_MIN_F)?;
    if !battery.is_finite() || !(START_MIN_BATTERY_PCT..=100.0).contains(&battery) {
        return Err(control_denied(&format!("battery reading unavailable or below {START_MIN_BATTERY_PCT}%")));
    }
    if matches!(chamber, ChamberType::Unknown | ChamberType::None) { return Err(control_denied("chamber unavailable")); }
    control_thermal(settings, family, temp, heater, status, true)
}
fn control_adjusted_time(total: f64, elapsed: f64, delta: f64) -> Result<(), CoreError> {
    if !total.is_finite() || !elapsed.is_finite() || !delta.is_finite()
        || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&total)
        || elapsed < 0.0 || elapsed > total
        || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&(total + delta))
        || total + delta <= elapsed {
        return Err(control_denied("duration outside safe bounds or already elapsed"));
    }
    Ok(())
}
fn control_relative_safety(family: Family, settings: &crate::store::Settings, profile: &Profile, op: &Op, target: f64, total: f64, elapsed: f64) -> Result<(), CoreError> {
    // Even temperature-only adjustments need a finite active duration.
    control_adjusted_time(total,elapsed,0.0)?;
    control_target(settings, target, SAFE_TEMP_MIN_F)?;
    let (temp_delta_f, time_delta_s) = match op {
        Op::Boost => (profile.boost_temp_f, profile.boost_time_s),
        Op::AddTemp { delta_f } => (*delta_f, 0.0),
        Op::AddTime { delta_s } => (0.0, *delta_s),
        _ => return Err(control_denied("unexpected relative operation")),
    };
    control_target(settings, target + temp_delta_f, SAFE_TEMP_MIN_F)?;
    control_adjusted_time(total, elapsed, time_delta_s)?;
    // The physical operation writes quantized wire deltas. Check the actual
    // encoded targets as well, especially at the Toad 0.1°C/0.005s edges.
    let (encoded_temp_c, encoded_time_s) = crate::codec::quantized_relative_override(
        family, temp_delta_f * 5.0 / 9.0, time_delta_s)?;
    control_target(settings, target + encoded_temp_c * 9.0 / 5.0, SAFE_TEMP_MIN_F)?;
    control_adjusted_time(total, elapsed, encoded_time_s)
}
fn check_control_observation(scope: &PhysicalControlScope, op: &Op, observed: ControlObservation<'_>, now: u64) -> Result<(), CoreError> {
    if !scope.matches_operation(op) { return Err(control_denied("operation/guard mismatch")); }
    // Identity is independently checked by the serialized Host first.
    if matches!(scope.guard, PhysicalControlGuard::EmergencyStop) { return Ok(()); }
    let live = observed.live;
    if live.stale || !control_fresh(scope.observed_live_updated_ms, now)
        || !control_fresh(live.updated_ms, now) || live.updated_ms < scope.observed_live_updated_ms {
        return Err(control_denied("stale or unverified telemetry"));
    }
    if observed.scanning || observed.pending_start || observed.curve {
        return Err(control_denied("scan, pending start or curve active"));
    }
    match &scope.guard {
        PhysicalControlGuard::Idle { expected_active_slot, expected_profile } => {
            if live.heating || live.state.is_heating() || observed.recording.is_some()
                || !matches!(live.state, OpState::Idle | OpState::TempSelect) {
                return Err(control_denied("device is not idle"));
            }
            if &observed.active_slot != expected_active_slot || observed.active_slot.is_some_and(|slot| slot as usize >= SLOT_COUNT) {
                return Err(control_denied("active slot changed"));
            }
            let current_profile = if matches!(op, Op::SelectSlot { .. })
                || (scope.device.family == Family::Peak && matches!(op, Op::QuickTemp { .. })) {
                let p = unique_control_profile(observed.profiles, expected_profile.slot)?;
                p.validate_selection(scope.device.family)?;
                p
            } else {
                control_profile(observed.profiles, expected_profile.slot, scope.device.family, observed.chamber)?
            };
            if current_profile != expected_profile {
                return Err(control_denied("profile changed"));
            }
            match op {
                Op::Start { .. } => control_start_safety(observed.settings, scope.device.family, expected_profile, live.battery_pct, observed.chamber, live.temp_f, live.heater_raw_f, live.heater_raw_status)?,
                Op::StartTimed { duration_s, .. } => {
                    control_start_safety(observed.settings, scope.device.family, expected_profile, live.battery_pct, observed.chamber, live.temp_f, live.heater_raw_f, live.heater_raw_status)?;
                    let delta = *duration_s - expected_profile.duration_s;
                    crate::codec::absolute_override_wire(scope.device.family, 0.0, delta)?;
                }
                Op::QuickTemp { temp_f } => control_target(observed.settings, *temp_f, UI_TEMP_MIN_F)?,
                Op::SelectSlot { .. } => {},
                _ => return Err(control_denied("unexpected idle operation")),
            }
        }
        PhysicalControlGuard::ProfileHeating { expected_active_slot, expected_profile, expected_session_started_at, expected_target_f, expected_total_s } => {
            if !live.heating || !live.state.is_heating() || observed.active_slot != Some(*expected_active_slot) {
                return Err(control_denied("heating state or slot changed"));
            }
            let (started, recorded_slot, is_curve) = observed.recording.ok_or_else(|| control_denied("session identity unavailable"))?;
            if started.trim().is_empty() || started != expected_session_started_at || recorded_slot != Some(*expected_active_slot) || is_curve {
                return Err(control_denied("session identity changed"));
            }
            if control_profile(observed.profiles, *expected_active_slot, scope.device.family, observed.chamber)? != expected_profile
                || live.target_f != *expected_target_f || live.total_s != *expected_total_s {
                return Err(control_denied("profile or session controls changed"));
            }
            control_thermal(observed.settings,scope.device.family,live.temp_f,live.heater_raw_f,live.heater_raw_status,false)?;
            control_relative_safety(scope.device.family,observed.settings,expected_profile,op,live.target_f,live.total_s,live.elapsed_s)?;
        }
        PhysicalControlGuard::EmergencyStop => unreachable!(),
    }
    Ok(())
}

struct Cmd {
    scope: Option<ScopedAdmission>,
    op: Op,
    reply: Option<oneshot::Sender<Result<(), CoreError>>>,
    queued_at: Instant,
}

impl Cmd {
    fn new(scope: Option<ScopedAdmission>, op: Op, reply: Option<oneshot::Sender<Result<(), CoreError>>>) -> Self {
        Self { scope, op, reply, queued_at: Instant::now() }
    }
}

// Every producer shares this bounded command mailbox. One current-owner Stop
// remains independently admissible even when regular slots are exhausted.
const NORMAL_COMMAND_LIMIT: usize = 64;
fn priority_stop(op: &Op) -> bool { matches!(op, Op::Stop | Op::StopCurve) }
fn stop_supersedes(op: &Op) -> bool {
    matches!(op, Op::Start { .. } | Op::StartTimed { .. } | Op::RunCurve { .. }
        | Op::Boost | Op::AddTemp { .. } | Op::AddTime { .. })
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum CommandOwner {
    Physical(PhysicalDeviceScope),
    Simulator { family: Family, epoch: u64 },
}
impl CommandOwner {
    fn from_scope(scope: Option<&ScopedAdmission>) -> Option<Self> {
        match scope? {
            ScopedAdmission::Device(scope) => Some(Self::Physical(scope.clone())),
            ScopedAdmission::Control(scope) => Some(Self::Physical(scope.device.clone())),
            ScopedAdmission::Curve(scope) => Some(Self::Physical(scope.device.clone())),
            ScopedAdmission::Simulator { family, epoch } => Some(Self::Simulator {
                family: *family, epoch: *epoch,
            }),
            ScopedAdmission::History(_) | ScopedAdmission::LocalWithoutDevice => None,
        }
    }
    fn matches_snapshot(&self, snapshot: &Snapshot) -> bool {
        match self {
            Self::Physical(scope) => scope.matches_snapshot(snapshot),
            Self::Simulator { family, epoch } => *epoch != 0
                && snapshot.live.temp_display_epoch == Some(*epoch)
                && snapshot.connection.status == ConnStatus::Connected
                && snapshot.carta.is_none()
                && snapshot.device.as_ref().is_some_and(|device| device.is_demo && device.family == *family),
        }
    }
}
fn reject_superseded(cmd: Cmd, reason: &'static str) {
    tracing::debug!(target: "dewpoint_core::command_latency", kind = command_latency_kind(&cmd.op),
        host_queue_ms = host_duration_ms(Instant::now(), cmd.queued_at),
        "Host command cancelled before dispatch");
    if let Some(reply) = cmd.reply {
        let _ = reply.send(Err(control_denied(reason)));
    }
}
#[derive(Default)]
struct CommandQueueState {
    normal: VecDeque<Cmd>,
    urgent: Option<Cmd>,
    stopping: Option<CommandOwner>,
    closed: bool,
}
#[derive(Default)]
struct CommandQueue {
    state: StdMutex<CommandQueueState>,
    wake: Notify,
}
impl CommandQueue {
    /// The same lock protects admission, cancellation, and dequeue. No queued
    /// same-owner heating intent can survive an admitted Stop just because an
    /// independent HTTP/WS request or bridge producer won a scheduling race.
    fn submit(&self, cmd: Cmd, snapshot: impl FnOnce() -> Arc<Snapshot>) -> Result<(), CoreError> {
        let owner = CommandOwner::from_scope(cmd.scope.as_ref());
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.closed { return Err(CoreError::Other("engine is not running".into())); }
        let mut superseded = Vec::new();
        let mut replaced_stop = None;
        if priority_stop(&cmd.op) {
            // Re-evaluate current published identity inside the queue lock.
            // The actor still performs authoritative admission before writing.
            let owner = owner.ok_or_else(|| control_denied("missing captured Stop owner"))?;
            if !owner.matches_snapshot(&snapshot()) {
                return Err(control_denied("Stop device changed before queue admission"));
            }
            if state.urgent.as_ref().is_some_and(|pending|
                CommandOwner::from_scope(pending.scope.as_ref()).as_ref() == Some(&owner)) {
                return Err(control_denied("Stop already pending for this device"));
            }
            // A stale Stop for an old connection cannot occupy the sole urgent
            // slot and block Stop on the newly verified current connection.
            replaced_stop = state.urgent.take();
            let mut retained = VecDeque::with_capacity(state.normal.len());
            while let Some(queued) = state.normal.pop_front() {
                if stop_supersedes(&queued.op)
                    && CommandOwner::from_scope(queued.scope.as_ref()).as_ref() == Some(&owner)
                {
                    superseded.push(queued);
                } else {
                    retained.push_back(queued);
                }
            }
            state.normal = retained;
            state.urgent = Some(cmd);
        } else {
            if stop_supersedes(&cmd.op) && owner.as_ref().is_some_and(|pending_owner|
                state.stopping.as_ref() == Some(pending_owner)
                    || state.urgent.as_ref().is_some_and(|stop|
                        CommandOwner::from_scope(stop.scope.as_ref()).as_ref() == Some(pending_owner))) {
                return Err(control_denied("Stop pending for this device"));
            }
            if state.normal.len() >= NORMAL_COMMAND_LIMIT {
                return Err(CoreError::Invalid("Engine command queue full; try again after pending actions finish. Nothing was applied.".into()));
            }
            state.normal.push_back(cmd);
        }
        drop(state);
        self.wake.notify_one();
        for cmd in superseded { reject_superseded(cmd, "operation superseded by Stop before dispatch"); }
        if let Some(old) = replaced_stop {
            reject_superseded(old, "Stop superseded for a different current device");
        }
        Ok(())
    }
    fn take_urgent_locked(state: &mut CommandQueueState) -> Option<Cmd> {
        let cmd = state.urgent.take()?;
        state.stopping = CommandOwner::from_scope(cmd.scope.as_ref());
        Some(cmd)
    }
    fn take_urgent(&self) -> Option<Cmd> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.closed { return None; }
        Self::take_urgent_locked(&mut state)
    }
    async fn next(&self) -> Option<Cmd> {
        loop {
            let notified = self.wake.notified();
            {
                let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                if state.closed { return None; }
                if let Some(cmd) = Self::take_urgent_locked(&mut state).or_else(|| state.normal.pop_front()) {
                    return Some(cmd);
                }
            }
            notified.await;
        }
    }
    fn stop_pending_for(&self, owner: &CommandOwner) -> bool {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.urgent.as_ref().is_some_and(|stop|
            CommandOwner::from_scope(stop.scope.as_ref()).as_ref() == Some(owner))
    }
    fn finish_stop(&self) {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).stopping = None;
    }
    fn is_empty(&self) -> bool {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.normal.is_empty() && state.urgent.is_none()
    }
    fn is_closed(&self) -> bool {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).closed
    }
    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.closed = true;
        state.normal.clear();
        state.urgent = None;
        drop(state);
        self.wake.notify_one();
    }
}
struct CommandSenderInner(Arc<CommandQueue>);
impl Drop for CommandSenderInner {
    fn drop(&mut self) { self.0.close(); }
}
#[derive(Clone)]
struct CommandSender(Arc<CommandSenderInner>);
struct CommandReceiver(Arc<CommandQueue>);
impl Drop for CommandReceiver {
    fn drop(&mut self) { self.0.close(); }
}
impl CommandReceiver {
    fn take_urgent(&self) -> Option<Cmd> { self.0.take_urgent() }
    async fn next(&self) -> Option<Cmd> { self.0.next().await }
    fn finish_stop(&self) { self.0.finish_stop(); }
    fn is_empty(&self) -> bool { self.0.is_empty() }
    fn is_closed(&self) -> bool { self.0.is_closed() }
}
#[derive(Default)]
struct StopGuard<'a>(Option<(&'a CommandQueue, CommandOwner)>);

impl StopGuard<'_> {
    fn check(&self) -> Result<(), CoreError> {
        if self.0.as_ref().is_some_and(|(queue, owner)| queue.stop_pending_for(owner)) {
            return Err(CoreError::Invalid("Command superseded by Stop.".into()));
        }
        Ok(())
    }

    async fn read_only<T>(&self, read: impl std::future::Future<Output = Result<T, CoreError>>) -> Result<T, CoreError> {
        let Some((queue, _)) = &self.0 else { return read.await };
        tokio::pin!(read);
        loop {
            let notified = queue.wake.notified();
            self.check()?;
            tokio::select! {
                biased;
                _ = notified => continue,
                result = &mut read => {
                    self.check()?;
                    return result;
                }
            }
        }
    }
}

fn command_channel() -> (CommandSender, CommandReceiver) {
    let queue = Arc::new(CommandQueue::default());
    (CommandSender(Arc::new(CommandSenderInner(queue.clone()))), CommandReceiver(queue))
}

/// Labels contain no arguments, names, identifiers or other user data. This
/// measures host receipt/queue and service time, never physical heater onset.
fn command_latency_kind(op: &Op) -> &'static str {
    match op {
        Op::Start { .. } | Op::StartTimed { .. } => "start",
        Op::Stop => "stop",
        Op::Boost | Op::AddTemp { .. } | Op::AddTime { .. } | Op::QuickTemp { .. } => "session_adjust",
        Op::SelectSlot { .. } => "select_profile",
        Op::SaveProfile { .. } | Op::SaveProfileIfCurrent { .. } => "save_profile",
        Op::RunCurve { .. } | Op::StopCurve => "curve",
        Op::Connect { .. } | Op::ConnectDiscovered { .. } | Op::ConnectSimulator { .. } => "connect",
        Op::Disconnect | Op::DisconnectCarta { .. } => "disconnect",
        Op::RefreshAll | Op::ReloadProfiles => "refresh",
        Op::LanternSelect { .. } | Op::LanternStart { .. } | Op::LanternStartWith { .. }
        | Op::LanternStop | Op::SetBrightness { .. } | Op::RunLedShow { .. } | Op::StopLedShow => "lights",
        Op::Scan | Op::StartupScan | Op::StartupScanFor { .. } | Op::CancelAutoConnect { .. } => "scan",
        _ => "other",
    }
}

enum Internal {
    ScanUpdate(u64, Vec<ScannedDevice>),
    ScanDone(u64, Result<Vec<ScannedDevice>, CoreError>),
    CartaStatus(u64, CartaMonitorState),
}

/// Cloneable handle to the engine task.
#[derive(Clone)]
pub struct Engine {
    tx: CommandSender,
    snap_rx: watch::Receiver<Arc<Snapshot>>,
    temp_display_rx: watch::Receiver<DisplayTemperatureState>,
    store: Arc<StdMutex<Store>>,
}

impl Engine {
    pub fn spawn(store: Store) -> Engine {
        let (tx, rx) = command_channel();
        let store = Arc::new(StdMutex::new(store));
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let initial = Arc::new(base_snapshot(&store.lock().unwrap_or_else(|p| p.into_inner())));
        let (snap_tx, snap_rx) = watch::channel(initial);
        let host = Host::new(store.clone(), snap_tx, ev_tx);
        let temp_display_rx = host.temp_display_tx.subscribe();
        tokio::spawn(async move {
            host.run(rx, ev_rx).await;
        });
        Engine { tx, snap_rx, temp_display_rx, store }
    }

    /// Every producer, including HTTP/WS and convenience callers, captures
    /// the real engine snapshot at submission. Claimed request payloads never
    /// substitute for identity, readback profile, or heating/session evidence.
    fn capture_command(&self, mut op: Op) -> Result<(Option<ScopedAdmission>, Op), CoreError> {
        if !requires_observed_scope(&op) { return Ok((None, op)); }
        let snapshot = self.snapshot();
        if requires_device_or_local_scope(&op) && snapshot.device.is_none() && snapshot.carta.is_none() {
            return Ok((Some(ScopedAdmission::LocalWithoutDevice), op));
        }
        let info = snapshot.device.as_ref().ok_or(CoreError::NotConnected)?;
        if snapshot.connection.status != ConnStatus::Connected || snapshot.carta.is_some() {
            return Err(CoreError::NotConnected);
        }
        if info.is_demo {
            let epoch = snapshot.live.temp_display_epoch.filter(|epoch| *epoch != 0)
                .ok_or_else(|| control_denied("simulator identity unavailable"))?;
            return Ok((Some(ScopedAdmission::Simulator { family: info.family, epoch }), op));
        }
        let device = PhysicalDeviceScope::from_snapshot(&snapshot)
            .ok_or_else(|| control_denied("physical identity unavailable"))?;
        if let Op::RunCurve { id } = &op {
            let mut matches = snapshot.curves.iter().filter(|curve| &curve.id == id);
            let curve = matches.next().ok_or_else(|| curve_scope_error("stored curve unavailable"))?;
            if matches.next().is_some() { return Err(curve_scope_error("ambiguous curve")); }
            let scope = self.curve_run_scope(&snapshot, curve)?;
            return Ok((Some(ScopedAdmission::Curve(scope)), op));
        }
        if let Op::SaveProfile { profile } = &op {
            let expected = unique_control_profile(&snapshot.profiles, profile.slot)?.clone();
            op = Op::SaveProfileIfCurrent { profile: profile.clone(), expected };
            return Ok((Some(ScopedAdmission::Device(device)), op));
        }
        if requires_current_device(&op) || requires_device_or_local_scope(&op) {
            return Ok((Some(ScopedAdmission::Device(device)), op));
        }
        // Normalize a missing explicit start slot to the exact *observed*
        // active slot, never to an invented slot 0 or an out-of-range clamp.
        match &mut op {
            Op::Start { slot } | Op::StartTimed { slot, .. } if slot.is_none() =>
                *slot = snapshot.active_slot,
            _ => {}
        }
        let guard = match &op {
            Op::Stop | Op::StopCurve => PhysicalControlGuard::EmergencyStop,
            Op::Start { slot } | Op::StartTimed { slot, .. } => {
                let slot = slot.ok_or_else(|| control_denied("active slot unavailable"))?;
                let profile = unique_control_profile(&snapshot.profiles, slot)?.clone();
                PhysicalControlGuard::Idle { expected_active_slot: snapshot.active_slot, expected_profile: profile }
            }
            Op::SelectSlot { slot } => PhysicalControlGuard::Idle {
                expected_active_slot: snapshot.active_slot,
                expected_profile: unique_control_profile(&snapshot.profiles, *slot)?.clone(),
            },
            Op::QuickTemp { .. } => {
                let slot = snapshot.active_slot.ok_or_else(|| control_denied("active slot unavailable"))?;
                PhysicalControlGuard::Idle { expected_active_slot: Some(slot),
                    expected_profile: unique_control_profile(&snapshot.profiles, slot)?.clone() }
            }
            Op::Boost | Op::AddTemp { .. } | Op::AddTime { .. } => {
                let slot = snapshot.active_slot.ok_or_else(|| control_denied("active slot unavailable"))?;
                let started = snapshot.session.started_at.clone().filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| control_denied("session identity unavailable"))?;
                PhysicalControlGuard::ProfileHeating { expected_active_slot: slot,
                    expected_profile: unique_control_profile(&snapshot.profiles, slot)?.clone(),
                    expected_session_started_at: started, expected_target_f: snapshot.live.target_f,
                    expected_total_s: snapshot.live.total_s }
            }
            _ => return Err(control_denied("unexpected control operation")),
        };
        let scope = PhysicalControlScope::new(device, guard, snapshot.live.updated_ms);
        if !scope.matches_operation(&op) { return Err(control_denied("operation/guard mismatch")); }
        Ok((Some(ScopedAdmission::Control(scope)), op))
    }

    fn submit_command(&self, cmd: Cmd) -> Result<(), CoreError> {
        self.tx.0.0.submit(cmd, || self.snapshot())
    }

    pub fn post(&self, op: Op) {
        if let Err(error) = self.capture_command(op)
            .and_then(|(scope, op)| self.submit_command(Cmd::new(scope, op, None))) {
            tracing::warn!("posted control denied: {error}");
        }
    }

    pub async fn call(&self, op: Op) -> Result<(), CoreError> {
        let (scope, op) = self.capture_command(op)?;
        let (tx, rx) = oneshot::channel();
        self.submit_command(Cmd::new(scope, op, Some(tx)))?;
        rx.await.map_err(|_| CoreError::Other("engine dropped the request".into()))?
    }

    /// Explicit, single-operation physical profile/lighting or current-device teardown/remember admission.
    /// The supplied scope is
    /// rechecked in the Host, not trusted simply because it was once observed.
    pub async fn call_scoped(&self, scope: PhysicalDeviceScope, op: Op) -> Result<(), CoreError> {
        if !scoped_current_device_action(&op) {
            return Err(CoreError::Invalid("Operation is not admitted by current physical device scope.".into()));
        }
        let (tx, rx) = oneshot::channel();
        self.submit_command(Cmd::new(Some(ScopedAdmission::Device(scope)), op, Some(tx)))?;
        rx.await.map_err(|_| CoreError::Other("engine dropped the request".into()))?
    }
    /// Explicit operation-specific physical control admission. Other producers
    /// also capture a fresh trusted snapshot through `capture_command`.
    pub async fn call_control_scoped(&self, scope: PhysicalControlScope, op: Op) -> Result<(), CoreError> {
        if !scope.matches_operation(&op) { return Err(control_denied("operation/guard mismatch")); }
        let (tx, rx) = oneshot::channel();
        self.submit_command(Cmd::new(Some(ScopedAdmission::Control(scope)), op, Some(tx)))?;
        rx.await.map_err(|_| CoreError::Other("engine dropped the request".into()))?
    }

    /// Capture before the user confirms. The full record supplied by the UI
    /// must still match the unique authoritative Store record, not just its id
    /// or truncated summary. Re-use this captured scope for the queued call.
    pub fn history_delete_scope(&self, displayed: &SessionRecord) -> Result<HistoryScope, CoreError> {
        let expected = history_fingerprint(displayed)?;
        let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
        let (_, current) = history_find_unique(&guard.data.sessions, &expected.id)?;
        if history_fingerprint(current)? != expected { return Err(history_error()); }
        Ok(HistoryScope {
            owner: Arc::downgrade(&self.store),
            expectation: HistoryExpectation::Delete(expected),
        })
    }

    /// Fetch complete authoritative evidence and corresponding single-use scope
    /// together. Cannot be constructed from a possibly capped Snapshot list.
    pub fn history_clear_evidence(&self) -> Result<HistoryClearEvidence, CoreError> {
        let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
        let expected = history_complete_fingerprints(&guard.data.sessions)?;
        Ok(HistoryClearEvidence {
            sessions: guard.data.sessions.iter().map(SessionSummary::from).collect(),
            scope: HistoryScope {
                owner: Arc::downgrade(&self.store),
                expectation: HistoryExpectation::Clear(expected),
            },
        })
    }

    /// Explicit, opt-in local history mutation; existing unscoped API is unchanged.
    /// Scope must have been captured prior to confirmation. Do not recapture it
    /// after a user confirms; the Host validates the same evidence atomically.
    pub async fn call_history_scoped(&self, scope: HistoryScope, op: Op) -> Result<(), CoreError> {
        if !scope.matches_operation(&op) || !scope.belongs_to(&self.store) {
            return Err(history_error());
        }
        let (tx, rx) = oneshot::channel();
        self.submit_command(Cmd::new(Some(ScopedAdmission::History(scope)), op, Some(tx)))?;
        rx.await.map_err(|_| CoreError::Other("engine dropped the request".into()))?
    }


    /// Capture the exact displayed curve and device basis before confirmation.
    pub fn curve_run_scope(&self, displayed:&Snapshot,curve:&Curve)->Result<CurveRunScope,CoreError>{
        let device=PhysicalDeviceScope::from_snapshot(displayed).ok_or_else(||curve_scope_error("physical device unavailable"))?;
        if displayed.session.active || displayed.curve_run.is_some(){return Err(curve_scope_error("active session"));}
        let expected=displayed.curves.iter().filter(|c|c.id==curve.id).collect::<Vec<_>>();
        if expected.len()!=1 || serde_json::to_vec(expected[0]).map_err(|_|curve_scope_error("invalid displayed curve serialization"))?!=serde_json::to_vec(curve).map_err(|_|curve_scope_error("invalid selected curve serialization"))?{return Err(curve_scope_error("curve not displayed exactly"));}
        let active=displayed.active_slot.ok_or_else(||curve_scope_error("active slot unavailable"))?;
        let family=device.family;
        let chamber=displayed.device.as_ref().map(|d|d.chamber).unwrap_or(ChamberType::Unknown);
        let scope=CurveRunScope{owner:Arc::downgrade(&self.store),device,curve:curve.clone(),
            active:control_profile(&displayed.profiles,active,family,chamber)?.clone(),scratch:curve_scratch_profile(&displayed.profiles,CURVE_SLOT,family)?.clone(),
            observed_live_updated_ms:displayed.live.updated_ms,captured_ms:now_ms(),curve_driver_live:displayed.settings.curve_driver_live,
            emergency_cutoff:displayed.settings.emergency_cutoff,emergency_cutoff_f:displayed.settings.emergency_cutoff_f};
        let op=Op::RunCurve{id:curve.id.clone()};
        check_curve_scope(&scope,&op,ControlObservation{active_slot:displayed.active_slot,profiles:&displayed.profiles,live:&displayed.live,
            settings:&displayed.settings,chamber:displayed.device.as_ref().map(|d|d.chamber).unwrap_or(ChamberType::Unknown),
            recording:None,pending_start:false,curve:displayed.curve_run.is_some(),scanning:displayed.scan.scanning},now_ms())?;
        let guard=self.store.lock().unwrap_or_else(|p|p.into_inner());
        canonical_curve(&guard.data,curve)?;
        Ok(scope)
    }
    /// Single-use admission for the exact observed curve and device.
    pub async fn call_curve_scoped(&self,scope:CurveRunScope,op:Op)->Result<(),CoreError>{
        if !scope.matches_operation(&op)||!scope.belongs_to(&self.store){return Err(curve_scope_error("wrong operation or owner"));}
        let(tx,rx)=oneshot::channel();
        self.submit_command(Cmd::new(Some(ScopedAdmission::Curve(scope)),op,Some(tx)))?;
        rx.await.map_err(|_|CoreError::Other("engine dropped the request".into()))?
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snap_rx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<Snapshot>> {
        self.snap_rx.clone()
    }

    /// Raw accepted temperature for rendering only; no extra BLE transactions.
    pub fn display_temperature_state(&self) -> DisplayTemperatureState {
        *self.temp_display_rx.borrow()
    }

    pub fn subscribe_display_temperature(&self) -> watch::Receiver<DisplayTemperatureState> {
        self.temp_display_rx.clone()
    }

    pub fn session_index(&self) -> Vec<crate::session::SessionIndex> {
        let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
        guard.data.sessions.iter().map(crate::session::SessionIndex::from).collect()
    }

    pub fn session_detail(&self, id: &str) -> Option<SessionRecord> {
        let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
        guard.data.sessions.iter().find(|s| s.id == id).cloned()
    }

    /// Update restart must not trust the default data of a store whose load
    /// or recovery failed. Lock poisoning is also not a clean recovery receipt.
    /// Restart is refused if a prior persistent save could not be committed.
    /// An in-memory fixture has no on-disk store to preserve.
    pub fn update_store_durable(&self) -> bool {
        self.store.lock().ok().is_some_and(|store| store.path().as_os_str().is_empty() || !store.is_dirty())
    }

    pub fn update_store_recovery_clear(&self) -> bool {
        self.store.lock().ok().is_some_and(|store| store.storage_warning().is_none() && store.data.curve_vault.is_none())
    }

    pub fn store_data(&self) -> StoreData {
        self.store.lock().unwrap_or_else(|p| p.into_inner()).data.clone()
    }

    pub fn store_path(&self) -> PathBuf {
        self.store.lock().unwrap_or_else(|p| p.into_inner()).path().to_path_buf()
    }
}

fn stats_and_lists(store: &Store) -> (Vec<Curve>, Vec<SessionSummary>, Vec<AchievementView>, crate::achievements::LevelInfo, StatsView, usize) {
    let d = &store.data;
    let st = d.stats();
    let ach = achievement_views(&st, &d.unlocked);
    let unlocked_count = ach.iter().filter(|v| v.unlocked).count() as u32;
    // Preserve the original sum order and max_by's last-equal-record tie rule.
    let mut sum = 0.;
    let mut count = 0usize;
    let mut best: Option<&SessionRecord> = None;
    for r in d.sessions.iter().filter(|r| r.grade() != "-") {
        sum += r.total();
        count += 1;
        if best.is_none_or(|old| old.total().partial_cmp(&r.total()).unwrap_or(std::cmp::Ordering::Equal) != std::cmp::Ordering::Greater) {
            best = Some(r);
        }
    }
    let avg_score = sum / count.max(1) as f64;
    let best_grade = best.map(|r| r.grade().to_string()).unwrap_or_default();
    let stats = StatsView {
        total_sessions: d.sessions.len() as u32,
        completed_sessions: st.completed_sessions,
        total_xp: st.total_xp,
        best_score: st.best_score,
        avg_score,
        total_time_s: st.total_duration_s,
        streak_days: st.streak_days,
        active_days: st.active_days,
        unlocked_count,
        total_achievements: ACHIEVEMENTS.len() as u32,
        best_grade,
        counters: d.counters.clone(),
    };
    let sessions: Vec<SessionSummary> = d.sessions.iter().take(300).map(SessionSummary::from).collect();
    let level = level_for(st.total_xp);
    (d.all_curves(), sessions, ach, level, stats, d.sessions.len())
}

fn led_info_from_prefs(prefs: &LedPrefs) -> LedInfo {
    let mut info = LedInfo::default();
    info.kind = Some(prefs.kind);
    info.color = prefs.color;
    info.params = prefs.params.normalized();
    info.auto_session_led = prefs.auto_session_led;
    info.schedule = prefs.schedule.clone();
    info
}

/// Merge built-in shows with user shows; a user show with the same id wins.
fn merged_shows(mut custom: Vec<LedShow>) -> Vec<LedShow> {
    let mut shows = led_show::builtin_shows();
    for c in custom.drain(..) {
        if let Some(existing) = shows.iter_mut().find(|s| s.id == c.id) {
            *existing = c;
        } else {
            shows.push(c);
        }
    }
    shows
}

/// Parse "HH:MM" (24-hour clock, 00:00..23:59).
pub fn parse_hm(s: &str) -> Option<chrono::NaiveTime> {
    let s = s.trim();
    let (h, m) = s.split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 || !h.chars().all(|c| c.is_ascii_digit()) || !m.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let h: u32 = h.parse().ok()?;
    let m: u32 = m.parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    chrono::NaiveTime::from_hms_opt(h, m, 0)
}

/// True when the local time falls inside the schedule window [start, end).
/// Windows that cross midnight (start > end) wrap; start == end never matches.
pub fn schedule_window(schedule: &LedSchedule, now_local: chrono::NaiveTime) -> bool {
    if !schedule.enabled {
        return false;
    }
    let (Some(start), Some(end)) = (parse_hm(&schedule.start_hm), parse_hm(&schedule.end_hm)) else {
        return false;
    };
    if start == end {
        return false;
    }
    if start < end {
        now_local >= start && now_local < end
    } else {
        now_local >= start || now_local < end
    }
}

fn validate_schedule(mut schedule: LedSchedule) -> Result<LedSchedule, CoreError> {
    let start = parse_hm(&schedule.start_hm).ok_or_else(|| CoreError::Invalid("Schedule start must be HH:MM (00:00..23:59)".into()))?;
    let end = parse_hm(&schedule.end_hm).ok_or_else(|| CoreError::Invalid("Schedule end must be HH:MM (00:00..23:59)".into()))?;
    schedule.start_hm = start.format("%H:%M").to_string();
    schedule.end_hm = end.format("%H:%M").to_string();
    schedule.params = schedule.params.normalized();
    Ok(schedule)
}

fn daily_snapshot(store: &Store) -> DailyInfo {
    let data = &store.data;
    daily::evaluate_with_state(
        &data.sessions,
        chrono::Local::now().date_naive(),
        &data.counters.challenges_completed,
        &data.counters.daily,
    ).retired_presentation()
}

fn storage_activity(message: &str) -> ActivityEntry {
    ActivityEntry { at: now_rfc3339(), kind: "storage".into(), message: message.into() }
}

fn base_snapshot(store: &Store) -> Snapshot {
    let (curves, sessions, achievements, level, stats, _) = stats_and_lists(store);
    let mut snap = Snapshot::default();
    snap.curves = curves;
    snap.sessions = sessions;
    snap.achievements = achievements;
    snap.level = level;
    snap.stats = stats;
    snap.settings = store.data.settings.clone();
    snap.activity.extend(store.storage_warning().map(storage_activity));
    snap.api = ApiInfo { running: false, port: store.data.settings.api_port };
    snap.daily = daily_snapshot(store);
    snap.led = led_info_from_prefs(&store.data.led);
    snap
}

struct StartHint {
    slot: u8,
    profile_name: String,
    planned_s: f64,
    curve: Option<(String, String, f64)>,
    at_ms: u64,
}

fn observed_battery(live: &crate::snapshot::LiveTelemetry) -> Option<u8> {
    (!live.stale && live.updated_ms > 0 && !live.charging() && live.battery_pct > 0. && live.battery_pct <= 100.)
        .then(|| live.battery_pct.round() as u8)
}

struct Recording {
    battery_start: Option<u8>,
    power: Vec<Option<f64>>,
    started_at: String,
    started_ms: u64,
    kind: SessionKind,
    profile_slot: Option<u8>,
    profile_name: String,
    curve_id: Option<String>,
    curve_name: Option<String>,
    planned_s: f64,
    target_temp_f: f64,
    trace: Vec<TracePoint>,
    active_s: Option<f64>,
    last_sample_ms: u64,
    label: String,
}

type VaultBackup = crate::store::CurveVaultBackup;

struct ShowRun {
    show: LedShow,
    started_ms: u64,
}

#[derive(Debug)]
struct ProxyCurveDrive {
    // Exact initial RAM base observed before the first modulation, not stored flash guess.
    base_f: f64,
    last_base_f: f64,
    last_override_c: f64,
    pending: Option<(f64, u64)>,
    last_send_ms: Option<u64>,
}

/// A directly observed terminal state is distinct from a failed read, lost
/// ownership, or a non-idle state. Only the former can close a polling race.
enum ProxyCurveStepError {
    IdleObserved,
    Control(CoreError),
}

impl From<CoreError> for ProxyCurveStepError {
    fn from(error: CoreError) -> Self { Self::Control(error) }
}

struct CurveRun {
    curve: Curve,
    info: CurveRunInfo,
    started_ms: u64,
    curve_start_ms: Option<u64>,
    backup: VaultBackup,
    original_slot: u8,
    stop_requested: bool,
    stop_issued: bool,
    stop_started_ms: u64,
    idle_reads: u32,
    live_fail_streak: u32,
    verify_misses: u32,
    /// Time added to the device session through time overrides during this run.
    extended_s: f64,
    initial_temp_f: f64,
    peak_f: f64,
    natural_end: bool,
    aborted: bool,
    proxy_drive: Option<ProxyCurveDrive>,
    proxy_owner_lost: bool,
}

async fn forward_carta(
    mut receiver: watch::Receiver<CartaMonitorState>,
    ev: mpsc::UnboundedSender<Internal>,
    epoch: u64,
) {
    loop {
        let state = match receiver.changed().await {
            Ok(()) => receiver.borrow_and_update().clone(),
            Err(_) => CartaMonitorState { connected: false, telemetry: None, received_at: None },
        };
        let connected = state.connected;
        if ev.send(Internal::CartaStatus(epoch, state)).is_err() || !connected { break; }
    }
}

/// Exactly one discovery owns its radio until stop_scan has completed.
struct ScanTask {
    generation: u64,
    cancel: watch::Sender<bool>,
    join: tokio::task::JoinHandle<Result<Vec<ScannedDevice>, CoreError>>,
}

struct Host {
    store: Arc<StdMutex<Store>>,
    snap_tx: watch::Sender<Arc<Snapshot>>,
    temp_display_tx: watch::Sender<DisplayTemperatureState>,
    ev_tx: mpsc::UnboundedSender<Internal>,
    dev: Option<Arc<PuffcoDevice>>,
    carta_monitor: Option<CartaMonitor>,
    carta_identity: Option<(String, Option<String>)>,
    carta_state: Option<CartaMonitorState>,
    carta_generation: u64,
    carta_started_at: Option<Instant>,
    device_info: Option<DeviceInfo>,
    profiles: Vec<Profile>,
    reset_targets: [Option<(f64, f64)>; SLOT_COUNT],
    active_slot: Option<u8>,
    last_slot_observation_at: Option<Instant>,
    live: LiveTelemetry,
    last_temp_sample_at: Option<Instant>,
    connection: ConnectionInfo,
    last_ok_ms: u64,
    last_slow_ms: u64,
    last_diag_ms: u64,
    recovery: Option<(String, u8)>,
    intentional_sleep: bool,
    poll_fails: u32,
    poll_fail_since: Option<Instant>,
    poll_due: Instant,
    rec: Option<Recording>,
    pending_start: Option<StartHint>,
    /// Requested length for the current temporary timed start when no recording exists.
    timed_plan_s: Option<f64>,
    last_result: Option<SessionRecord>,
    celebrations: Vec<AchievementView>,
    curve_run: Option<CurveRun>,
    lantern: LanternInfo,
    lantern_active: bool,
    lantern_started_ms: u64,
    lantern_due: Instant,
    lantern_restore_brightness: Option<u8>,
    lantern_fail_streak: u32,
    lantern_step: Option<usize>,
    native_mood: bool,
    active_params: LedParams,
    show_run: Option<ShowRun>,
    session_led_on: bool,
    glow_paused: bool,
    schedule_paused: bool,
    led_sched_was_active: bool,
    led_sched_due: Instant,
    led_show_progress: f64,
    led_brightness_applied: Option<u8>,
    scan: ScanInfo,
    scan_generation: u64,
    scan_stop_unconfirmed: bool,
    scan_task: Option<ScanTask>,
    startup_pending: Option<String>,
    activity: Vec<ActivityEntry>,
    storage_warning: Option<ActivityEntry>,
    settings: crate::store::Settings,
    api_running: bool,
    api_port: u16,
    emergency_tripped_ms: u64,
    vault_retry_ms: u64,
}

impl Host {
    fn new(store: Arc<StdMutex<Store>>, snap_tx: watch::Sender<Arc<Snapshot>>, ev_tx: mpsc::UnboundedSender<Internal>) -> Self {
        let (settings, prefs, storage_warning) = {
            let guard = store.lock().unwrap_or_else(|p| p.into_inner());
            let warning = guard.storage_warning().map(storage_activity);
            (guard.data.settings.clone(), guard.data.led.clone(), warning)
        };
        Self {
            store,
            snap_tx,
            temp_display_tx: watch::channel(DisplayTemperatureState::default()).0,
            ev_tx,
            dev: None,
            carta_monitor: None,
            carta_identity: None,
            carta_state: None,
            carta_generation: 0,
            carta_started_at: None,
            device_info: None,
            reset_targets: [None; SLOT_COUNT],
            profiles: (0..SLOT_COUNT as u8).map(Profile::default_slot).collect(),
            active_slot: None,
            last_slot_observation_at: None,
            live: LiveTelemetry::default(),
            last_temp_sample_at: None,
            connection: ConnectionInfo::default(),
            last_ok_ms: 0,
            last_slow_ms: 0,
            last_diag_ms: 0,
            recovery: None,
            intentional_sleep: false,
            poll_fails: 0,
            poll_fail_since: None,
            poll_due: Instant::now() + Duration::from_secs(3600),
            rec: None,
            pending_start: None,
            timed_plan_s: None,
            last_result: None,
            celebrations: Vec::new(),
            curve_run: None,
            lantern: LanternInfo {
                kind: Some(prefs.kind),
                color: prefs.color,
                active: false,
                frame_rgb: None,
                message: String::new(),
            },
            lantern_active: false,
            lantern_started_ms: 0,
            lantern_due: Instant::now() + Duration::from_secs(3600),
            lantern_restore_brightness: None,
            lantern_fail_streak: 0,
            lantern_step: None,
            native_mood: false,
            active_params: prefs.params.normalized(),
            show_run: None,
            session_led_on: false,
            glow_paused: false,
            schedule_paused: false,
            led_sched_was_active: false,
            led_sched_due: Instant::now() + Duration::from_secs(10),
            led_show_progress: 0.0,
            led_brightness_applied: None,
            scan: ScanInfo::default(),
            scan_generation: 0,
            scan_stop_unconfirmed: false,
            scan_task: None,
            startup_pending: None,
            activity: Vec::new(),
            storage_warning,
            api_port: settings.api_port,
            settings,
            api_running: false,
            emergency_tripped_ms: 0,
            vault_retry_ms: 0,
        }
    }

    fn with_store<R>(&self, f: impl FnOnce(&mut Store) -> R) -> R {
        let mut guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
        let r = f(&mut guard);
        if let Err(e) = guard.save_if_dirty() {
            tracing::warn!("store save failed: {e}");
        }
        r
    }

    fn save_field<T>(&self, field: fn(&mut StoreData) -> &mut T, value: T) -> Result<(), CoreError> {
        let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
        let prior = std::mem::replace(field(&mut store.data), value);
        if let Err(e) = store.save() {
            *field(&mut store.data) = prior;
            return Err(e);
        }
        Ok(())
    }

    fn activity(&mut self, kind: &str, message: impl Into<String>) {
        self.activity.insert(0, ActivityEntry { at: now_rfc3339(), kind: kind.to_string(), message: message.into() });
        self.activity.truncate(60);
    }

    fn refresh_unlocks(&mut self) -> Vec<AchievementView> {
        let now = now_rfc3339();
        let fresh = self.with_store(|s| {
            let fresh = s.data.refresh_unlocks(&now);
            if fresh.is_empty() {
                return Vec::new();
            }
            // No new unlock means no Store mutation. Preserve unrelated dirty
            // work, but don't force a full durable save on routine no-op polls.
            s.mark_dirty();
            let stats = s.data.stats();
            let all = achievement_views(&stats, &s.data.unlocked);
            fresh
                .iter()
                .filter_map(|(id, _)| all.iter().find(|v| &v.id == id).cloned())
                .collect::<Vec<_>>()
        });
        for v in &fresh {
            self.activity("achievement", format!("Achievement unlocked: {}", v.name));
        }
        self.celebrations.extend(fresh.iter().cloned());
        fresh
    }

    /// Record the rotation's base challenge date once and credit its advertised
    /// bonus. Alternate rewards are separate explicit history-only claims.
    fn evaluate_daily(&mut self, now: chrono::DateTime<chrono::Local>) -> Option<DailyInfo> {
        let today = now.date_naive();
        let info = self.with_store(|s| {
            let data = &mut s.data;
            if !daily::record_base_completion(&data.sessions, today, &mut data.counters.challenges_completed) {
                return None;
            }
            let info = daily::evaluate_with_state(&data.sessions, today, &data.counters.challenges_completed, &data.counters.daily);
            s.mark_dirty();
            Some(info)
        });
        if let Some(info) = &info {
            self.refresh_unlocks();
            self.activity("achievement", format!("Historical daily reward credited: {} (+{} XP)", info.title, info.reward_xp));
        }
        info
    }

    fn reroll_daily(&mut self, now: chrono::DateTime<chrono::Local>) -> Result<(), CoreError> {
        let today = now.date_naive();
        self.evaluate_daily(now);
        let info = self.with_store(|s| {
            let data = &mut s.data;
            let mut next = data.counters.daily.clone();
            let info = daily::reroll(&data.sessions, today, &data.counters.challenges_completed, &mut next)
                .ok_or_else(|| CoreError::Invalid("No other completed challenges in today's recorded history.".into()))?;
            let old = std::mem::replace(&mut data.counters.daily, next);
            s.mark_dirty();
            // Explicit claims should not report success if their durable write fails.
            if let Err(e) = s.save() {
                s.data.counters.daily = old;
                s.mark_dirty();
                return Err(e);
            }
            Ok(info)
        })?;
        self.refresh_unlocks();
        self.activity("achievement", format!("Historical daily bonus credited: {} (+{} XP)", info.title, info.reward_xp));
        Ok(())
    }

    fn set_daily_dismissed(&mut self, now: chrono::DateTime<chrono::Local>, dismissed: bool) -> Result<(), CoreError> {
        let today = now.date_naive();
        self.evaluate_daily(now);
        self.with_store(|s| {
            let data = &mut s.data;
            let mut next = data.counters.daily.clone();
            let changed = daily::set_dismissed(today, &data.counters.challenges_completed, &mut next, dismissed)
                .ok_or_else(|| CoreError::Invalid("Only a completed daily challenge can be dismissed or restored.".into()))?;
            if !changed { return Ok(()); }
            let old = std::mem::replace(&mut data.counters.daily, next);
            s.mark_dirty();
            if let Err(e) = s.save() {
                s.data.counters.daily = old;
                s.mark_dirty();
                return Err(e);
            }
            Ok(())
        })
    }

    fn set_connection(&mut self, status: ConnStatus, detail: impl Into<String>) {
        self.connection = ConnectionInfo { status, detail: detail.into(), device_id: None };
    }

    fn publish(&mut self) {
        let snap = self.build_snapshot();
        let _ = self.snap_tx.send_replace(Arc::new(snap));
    }

    fn build_snapshot(&mut self) -> Snapshot {
        let (curves, sessions, achievements, level, stats, _, daily) = {
            let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let warning = guard.storage_warning();
            if self.storage_warning.as_ref().map(|entry| entry.message.as_str()) != warning {
                self.storage_warning = warning.map(storage_activity);
            }
            let daily = daily_snapshot(&guard);
            let (curves, sessions, achievements, level, stats, n) = stats_and_lists(&guard);
            (curves, sessions, achievements, level, stats, n, daily)
        };
        let now = now_ms();
        let (session, trace) = if let Some(rec) = &self.rec {
            let elapsed = self.live.elapsed_s;
            let info = SessionInfo {
                active: true,
                started_at: Some(rec.started_at.clone()),
                planned_s: rec.planned_s,
                elapsed_s: elapsed,
                remaining_s: (rec.planned_s - elapsed).max(0.0),
                target_f: self.live.target_f,
                curve_run: rec.curve_id.is_some(),
                label: rec.label.clone(),
            };
            (info, rec.trace.clone())
        } else if let Some(last) = &self.last_result {
            (SessionInfo::default(), last.trace.clone())
        } else {
            (SessionInfo::default(), Vec::new())
        };
        let live_score = match (&self.rec, self.settings.live_scoring) {
            (Some(rec), true) => Some(live_measurement(&rec.trace, &rec.power, rec.planned_s, rec.active_s)),
            _ => None,
        };
        let _ = now;
        let (prefs, custom_shows) = {
            let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
            (guard.data.led.clone(), guard.data.led_shows.clone())
        };
        let led = LedInfo {
            kind: self.lantern.kind,
            color: self.lantern.color,
            params: prefs.params.normalized(),
            palettes: palettes_info(),
            scenes: crate::led_scene::scenes(),
            shows: merged_shows(custom_shows),
            active_show: self.show_run.as_ref().map(|r| r.show.id.clone()),
            show_progress: self.led_show_progress.clamp(0.0, 1.0),
            auto_session_led: prefs.auto_session_led,
            schedule: prefs.schedule.clone(),
            capabilities: match &self.dev {
                Some(dev) => dev.led_caps(),
                None => LedCaps::default(),
            },
            brightness: self.device_info.as_ref().map(|d| d.brightness).unwrap_or(0),
            stealth: self.device_info.as_ref().map(|d| d.stealth).unwrap_or(false),
            message: self.lantern.message.clone(),
        };
        let carta = self.carta_preview_info();
        let mut connection = self.connection.clone();
        if let Some(c) = carta.as_ref().filter(|c| c.connected) {
            let detail = if c.stale {
                if !self.snap_tx.borrow().carta.as_ref().is_some_and(|prev| prev.stale) {
                    crate::carta_log::record(crate::carta_log::Event::StatusExpired);
                }
                "CARTA status stale. Wake the device or reconnect."
            } else if c.sample.is_some() {
                "CARTA live status (read only)"
            } else {
                "CARTA connected, waiting for status"
            };
            detail.clone_into(&mut connection.detail);
        }
        Snapshot {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            connection,
            device: self.device_info.clone(),
            carta,
            carta_generation: self.carta_generation,
            live: self.live.clone(),
            profiles: self.profiles.clone(),
            reset_target_f: self.active_slot.and_then(|id| {
                let (original, applied) = self.reset_targets.get(id as usize).copied().flatten()?;
                let p = self.profiles.get(id as usize)?;
                (p.slot == id && p.temp_f == applied).then_some(original)
            }),
            active_slot: self.active_slot,
            session,
            trace,
            live_score,
            last_result: self.last_result.clone(),
            celebrations: self.celebrations.clone(),
            curve_run: self.curve_run.as_ref().map(|r| r.info.clone()),
            curves,
            lantern: self.lantern.clone(),
            led,
            settings: self.settings.clone(),
            sessions,
            achievements,
            level,
            stats,
            scan: ScanInfo {
                auto_connecting: self.scan.scanning && self.auto_connect_target().is_some(),
                ..self.scan.clone()
            },
            activity: self.storage_warning.iter().chain(self.activity.iter()).cloned().collect(),
            api: ApiInfo { running: self.api_running, port: self.api_port },
            daily,
        }
    }

    async fn handle_command(&mut self, cmd: Cmd, rx: &CommandReceiver) {
        let started = Instant::now();
        let queued_at = cmd.queued_at;
        let kind = command_latency_kind(&cmd.op);
        let urgent = priority_stop(&cmd.op);
        let stop = StopGuard(CommandOwner::from_scope(cmd.scope.as_ref())
            .filter(|_| stop_supersedes(&cmd.op)).map(|owner| (rx.0.as_ref(), owner)));
        let res = if let Err(e) = stop.check() { Err(e) } else { match cmd.scope {
            Some(ScopedAdmission::Device(scope)) => match self.admit_physical_scope(&scope, &cmd.op) {
                Ok(()) => match cmd.op {
                    Op::SaveProfileIfCurrent { profile, expected } =>
                        self.op_save_profile_checked(profile, Some(expected)).await,
                    op => self.handle_op(op).await,
                },
                Err(e) => Err(e),
            },
            Some(ScopedAdmission::Control(scope)) => match stop.read_only(self.admit_control_scope(&scope, &cmd.op)).await {
                Ok(()) => self.handle_op_guarded(cmd.op, &stop).await,
                Err(e) => Err(e),
            },
            Some(ScopedAdmission::LocalWithoutDevice) => {
                if requires_device_or_local_scope(&cmd.op) && self.dev.is_none()
                    && self.carta_monitor.is_none() && self.carta_identity.is_none() {
                    self.handle_op(cmd.op).await
                } else { Err(control_denied("device owner changed before local operation")) }
            },
            Some(ScopedAdmission::History(scope)) => self.handle_history_scoped(scope, cmd.op),
            Some(ScopedAdmission::Curve(scope)) => match stop.read_only(self.admit_curve_scope(&scope, &cmd.op)).await {
                Ok(backup) => self.op_run_curve_with_backup(&scope.curve.id,Some(backup), &stop).await,
                Err(e) => Err(e),
            },
            Some(ScopedAdmission::Simulator { family, epoch }) => {
                if self.device_info.as_ref().is_some_and(|info| info.is_demo && info.family == family)
                    && self.dev.is_some() && self.live.temp_display_epoch == Some(epoch)
                    && self.temp_display_tx.borrow().epoch() == Some(epoch)
                    && self.connection.status == ConnStatus::Connected {
                    self.handle_op_guarded(cmd.op, &stop).await
                } else { Err(control_denied("simulator ownership changed")) }
            }
            None if requires_observed_scope(&cmd.op) => Err(control_denied("missing captured ownership")),
            None => self.handle_op(cmd.op).await,
        }};
        let succeeded = res.is_ok();
        if cmd.reply.is_some() {
            if succeeded || matches!(res, Err(CoreError::Storage(_))) {
                // Publish before replying so callers observing the snapshot see the effect.
                self.publish();
            }
        } else {
            if let Err(e) = &res {
                self.activity("error", friendly_error(e));
            }
            self.publish();
        }
        let finished = Instant::now();
        tracing::debug!(target: "dewpoint_core::command_latency", kind, succeeded,
            host_queue_ms = host_duration_ms(started, queued_at),
            host_service_ms = host_duration_ms(finished, started),
            host_total_ms = host_duration_ms(finished, queued_at),
            "Host command completed (not physical completion)");
        if urgent { rx.finish_stop(); }
        if let Some(reply) = cmd.reply {
            let _ = reply.send(res);
        }
    }

    async fn service_due(&mut self, rx: &CommandReceiver, ev: &mpsc::UnboundedReceiver<Internal>) -> bool {
        // poll_tick publishes accepted telemetry itself; publish
        // again here only if a later tick may have changed state.
        let mut published = false;
        let mut did_poll = false;
        if self.dev.is_some() && Instant::now() >= self.poll_due {
            let started = Instant::now();
            let idle_before = rx.is_empty() && ev.is_empty() && self.quiescent_idle_poll(started);
            self.poll_tick(&|| !rx.is_empty()).await;
            did_poll = true;
            published = true;
            let finished = Instant::now();
            let interval = self.poll_interval();
            let idle_after = idle_before && rx.is_empty() && ev.is_empty()
                && self.quiescent_idle_poll(finished)
                && self.poll_fails == 0 && !self.live.stale;
            self.poll_due = finished + idle_poll_delay(interval, finished.saturating_duration_since(started), idle_after);
        }
        // A user action can arrive during the complete, serialized
        // telemetry batch. Yield at this safe boundary rather
        // than putting optional lighting work ahead of it. Due
        // times stay unchanged, so the next idle turn services
        // them; no in-flight BLE transaction is cancelled.
        if rx.is_empty() && self.lantern_active && self.dev.is_some() && Instant::now() >= self.lantern_due {
            self.lantern_tick().await;
            published = false;
        }
        if rx.is_empty() && self.dev.is_some() && Instant::now() >= self.led_sched_due {
            self.led_sched_due = Instant::now() + Duration::from_secs(10);
            self.led_schedule_tick().await;
            published = false;
        }
        if self.curve_run.is_some() {
            self.poll_due = self.poll_due.min(Instant::now() + Duration::from_millis(150));
        }
        if !published {
            self.publish();
        }
        did_poll
    }

    async fn run(mut self, rx: CommandReceiver, mut ev: mpsc::UnboundedReceiver<Internal>) {
        self.evaluate_daily(chrono::Local::now());
        self.publish();
        let far = Duration::from_secs(3600);
        let mut urgent_since_poll = false;
        loop {
            if rx.is_closed() { break; }
            let poll_due = if self.dev.is_some() { self.poll_due } else { Instant::now() + far };
            let lantern_due = if self.lantern_active && self.dev.is_some() { self.lantern_due } else { Instant::now() + far };
            let sched_due = if self.dev.is_some() { self.led_sched_due } else { Instant::now() + far };
            let carta_due = self.carta_expiry()
                .filter(|_| self.carta_monitor.is_some() && !self.snap_tx.borrow().carta.as_ref().is_some_and(|c| c.stale))
                .unwrap_or_else(|| Instant::now() + far);
            let mandatory_due = poll_due.min(carta_due);
            // Optional work never holds up a queued command. Due safety polling
            // cannot itself be starved by sustained ordinary command arrivals.
            let due = if rx.is_empty() { mandatory_due.min(lantern_due).min(sched_due) }
                else { mandatory_due };
            // An already queued Stop gets first turn. After one Stop, service
            // due safety telemetry before another command; an in-flight BLE
            // transaction is never interrupted or replayed.
            if !urgent_since_poll || Instant::now() < mandatory_due {
                if let Some(cmd) = rx.take_urgent() {
                    self.handle_command(cmd, &rx).await;
                    urgent_since_poll = true;
                    continue;
                }
            }
            // A Tokio timer can still return Pending for an already elapsed
            // Instant on its first poll (timer-wheel granularity). Do not
            // let a ready normal command win that small but repeatable race.
            if Instant::now() >= due {
                if self.service_due(&rx, &ev).await { urgent_since_poll = false; }
                continue;
            }
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(due)) => {
                    if self.service_due(&rx, &ev).await { urgent_since_poll = false; }
                }
                cmd = rx.next() => {
                    let Some(cmd) = cmd else { break };
                    let urgent = priority_stop(&cmd.op);
                    self.handle_command(cmd, &rx).await;
                    if urgent { urgent_since_poll = true; }
                }
                evt = ev.recv() => {
                    match evt {
                        Some(Internal::CartaStatus(epoch, state)) => {
                            self.accept_carta_status(epoch, state);
                        }
                        Some(Internal::ScanUpdate(generation, devices)) => {
                            if self.accept_scan_update(generation, devices) {
                                self.publish();
                            }
                        }
                        Some(Internal::ScanDone(generation, res)) => {
                            if !self.accept_scan_done(generation, res) { continue; }
                            if self.scan_stop_unconfirmed {
                                self.cancel_automatic_acquisition();
                                if self.no_device_owner() {
                                    self.set_connection(ConnStatus::Error, "Bluetooth discovery did not finish cleanly. Rescan before connecting.");
                                }
                                self.publish();
                                continue;
                            }
                            if let Some((id, attempts)) = self.recovery.take() {
                                // The user may have forgotten, switched or opened
                                // another device while the discovery task was running.
                                if self.auto_target_allowed(&id) && (!self.scanned_remembered_target(&id) || self.op_connect(id.clone()).await.is_err()) {
                                    self.retry_link(id, attempts).await;
                                } else if !self.auto_target_allowed(&id) && self.no_device_owner()
                                    && self.connection.status == ConnStatus::Connecting {
                                    self.set_connection(ConnStatus::Disconnected, "Automatic reconnect cancelled; select a device manually.");
                                }
                            } else if self.startup_pending.is_some() {
                                if let Some(id) = self.startup_target() {
                                    if let Err(err) = self.op_connect(id).await {
                                        if self.connection.status == ConnStatus::Connecting {
                                            self.set_connection(ConnStatus::Error, friendly_error(&err));
                                        }
                                    }
                                } else if self.no_device_owner() && self.connection.status == ConnStatus::Connecting {
                                    self.set_connection(ConnStatus::Error, "Remembered device unavailable. Wake it and select it manually.");
                                }
                            }
                            self.publish();
                        }
                        None => {}
                    }
                }

            }
        }
        let _ = self.retire_scan().await;
        if self.carta_identity.is_some() { self.close_carta().await; }
    }

    fn poll_interval(&self) -> Duration {
        // Start acceptance is not proof of heating. Keep the hot cadence
        // until a subsequent mandatory observation resolves the start hint.
        if self.live.heating || self.curve_run.is_some() || self.rec.is_some() || self.pending_start.is_some() {
            Duration::from_millis(POLL_HEATING_MS)
        } else {
            Duration::from_millis(POLL_IDLE_MS)
        }
    }

    fn quiescent_idle_poll(&self, now: Instant) -> bool {
        self.dev.is_some()
            && self.connection.status == ConnStatus::Connected
            && self.live.state == OpState::Idle
            && !self.live.heating && !self.live.stale
            && self.poll_fails == 0
            && self.pending_start.is_none() && self.curve_run.is_none() && self.rec.is_none()
            && !self.lantern_active && !self.native_mood && self.show_run.is_none()
            && !self.session_led_on && !self.led_sched_was_active
            // Preserve the established uncompressed window ahead of LED schedule work.
            && self.led_sched_due.saturating_duration_since(now) >= Duration::from_millis(POLL_IDLE_MS)
    }

    fn wake_poll(&mut self) {
        self.poll_due = Instant::now();
    }

    /// Give uncertain read failures time to clear before tearing down the
    /// device session and falling back to a scan. Heating and curve sessions
    /// keep a short safety grace and keep requesting a stop on every failure.
    fn poll_failure_grace_ms(&self) -> u64 {
        if self.live.heating || self.curve_run.is_some() || self.rec.is_some() || self.pending_start.is_some() {
            POLL_FAIL_HEATING_GRACE_MS
        } else {
            POLL_FAIL_IDLE_GRACE_MS
        }
    }

    /// Lorax's dead bit is permanent for this client generation: a subsequent
    /// read cannot revive it. A fresh, last-observed idle client with no
    /// heating ownership can be retired on the first failed mandatory sample,
    /// rather than waiting through the idle grace on an unusable transport.
    /// Uncertain state, active ownership, and ordinary timeouts keep the
    /// established failure policy, including its thermal Stop attempts.
    fn retired_idle_client(&self, client_dead: bool, now: u64) -> bool {
        client_dead && self.connection.status == ConnStatus::Connected
            && self.live.updated_ms != 0 && control_fresh(self.live.updated_ms, now)
            && self.live.state == OpState::Idle && !self.live.heating
            && self.pending_start.is_none() && self.timed_plan_s.is_none()
            && self.rec.is_none() && self.curve_run.is_none()
    }

    // ---------------------------------------------------------------- commands

    fn no_device_owner(&self) -> bool {
        self.dev.is_none() && self.carta_monitor.is_none() && self.carta_identity.is_none()
    }

    fn auto_target_allowed(&self, id: &str) -> bool {
        self.no_device_owner() && !id.trim().is_empty()
            && self.settings.startup_device.as_ref().is_some_and(|target| target.id == id)
    }

    fn auto_connect_target(&self) -> Option<&str> {
        self.recovery.as_ref().map(|(id, _)| id.as_str())
            .or(self.startup_pending.as_deref())
            .filter(|id| self.auto_target_allowed(id))
    }

    /// Only stored Puffco devices have remember consent today. A duplicate ID,
    /// legacy protocol, CARTA or unknown advertisement is not an exact match.
    fn scanned_remembered_target(&self, id: &str) -> bool {
        if self.scan.error.is_some() || !self.auto_target_allowed(id) {
            return false;
        }
        let mut matches = self.scan.devices.iter().filter(|d| d.id == id);
        matches.next().is_some_and(|d| d.is_puffco && d.is_compatible_candidate()
            && d.hint != "legacy" && d.hint != "carta") && matches.next().is_none()
    }

    /// A manual scan/switch/forget cancels the automatic intent, not the
    /// underlying discovery task. Its results may still be useful to the user.
    fn cancel_automatic_acquisition(&mut self) {
        let startup = self.startup_pending.take().is_some();
        let recovery = self.recovery.take().is_some();
        if (startup || recovery) && self.no_device_owner() && self.connection.status == ConnStatus::Connecting {
            self.set_connection(ConnStatus::Disconnected, "Automatic connection cancelled; select a device manually.");
        }
    }

    async fn begin_startup_scan(&mut self, expected_id: String) -> Result<(), CoreError> {
        if !self.auto_target_allowed(&expected_id) || self.scan.scanning
            || self.connection.status != ConnStatus::Disconnected
            || self.auto_connect_target().is_some() {
            return Err(CoreError::Invalid("Remembered device changed or connection busy. Select the device manually.".into()));
        }
        self.startup_pending = Some(expected_id);
        self.set_connection(ConnStatus::Connecting, "Looking for remembered device...");
        if let Err(err) = self.op_scan().await {
            self.startup_pending = None;
            self.set_connection(ConnStatus::Error, friendly_error(&err));
            self.publish();
            return Err(err);
        }
        Ok(())
    }

    async fn retry_link(&mut self, id: String, attempts: u8) {
        // Reacquisition is opt-in. In-place transport recovery, while the
        // existing connection still has an owner, is unaffected. Do not turn
        // somebody else's already-running discovery scan into auto-connect.
        if !self.auto_target_allowed(&id) || self.scan.scanning || self.startup_pending.is_some() {
            if self.no_device_owner() && self.connection.status == ConnStatus::Connecting {
                self.set_connection(ConnStatus::Disconnected, "Automatic reconnect unavailable; select a device manually.");
            }
            return;
        }
        if attempts == 0 {
            self.set_connection(ConnStatus::Error, "Reconnect failed. Wake your device and scan again.");
            self.activity("error", "Could not reconnect after two attempts.");
            return;
        }
        self.recovery = Some((id, attempts - 1));
        self.set_connection(ConnStatus::Connecting, format!("Reconnecting to the same device ({} of 2)...", 3 - attempts));
        if let Err(err) = self.op_scan().await {
            self.recovery = None;
            self.set_connection(ConnStatus::Error, friendly_error(&err));
        }
    }

    fn startup_target(&mut self) -> Option<String> {
        let id = self.startup_pending.take()?;
        self.scanned_remembered_target(&id).then_some(id)
    }

    /// Executed only inside the serialized Host command loop. No await, no
    /// I/O, and no snapshot rebuild between this check and handle_op; the
    /// same Host cannot process a reconnect until the admitted operation ends.
    fn admit_physical_scope(&self, scope: &PhysicalDeviceScope, op: &Op) -> Result<(), CoreError> {
        if !scoped_current_device_action(op) {
            return Err(CoreError::Invalid("Operation is not admitted by current physical device scope.".into()));
        }
        self.admit_physical_identity(scope)?;
        // Disconnect is a same-device explicit teardown, not an idle-only write.
        // Existing handler owns cleanup even if session/curve/telemetry is active.
        // Identity, live epoch, and current transport must still match above.
        if matches!(op, Op::Disconnect | Op::PowerOff | Op::Sleep | Op::Wake) {
            return Ok(());
        }
        // Profile/lighting and Remember remain intentionally conservative.
        // Never transfer an idle-time action into an active/unknown session.
        if matches!(op, Op::SaveProfileIfCurrent { .. }) && !control_fresh(self.live.updated_ms, now_ms()) {
            return Err(control_denied("stale or unverified profile telemetry"));
        }
        if self.live.stale
            || self.scan.scanning
            || self.rec.is_some()
            || self.pending_start.is_some()
            || self.curve_run.is_some()
            || self.live.heating
            || self.live.state.is_heating()
            || self.live.state == OpState::Unknown
        {
            return Err(CoreError::Invalid("Device is busy or telemetry is not verified; scoped operation was not applied.".into()));
        }
        Ok(())
    }

    fn admit_physical_identity(&self, scope: &PhysicalDeviceScope) -> Result<(), CoreError> {
        if self.dev.is_none()
            || self.carta_identity.is_some()
            || self.carta_monitor.is_some()
            || PhysicalDeviceScope::from_parts(
                &self.connection, self.device_info.as_ref(), false, self.live.temp_display_epoch,
            ).as_ref() != Some(scope)
            || self.temp_display_tx.borrow().epoch() != Some(scope.epoch)
        {
            return Err(CoreError::Invalid("Device identity changed before the scoped operation; nothing was applied.".into()));
        }
        Ok(())
    }

    fn control_observation(&self) -> ControlObservation<'_> {
        ControlObservation {
            active_slot: self.active_slot,
            profiles: &self.profiles,
            live: &self.live,
            settings: &self.settings,
            chamber: self.device_info.as_ref().map(|d|d.chamber).unwrap_or(ChamberType::Unknown),
            recording: self.rec.as_ref().map(|r|(r.started_at.as_str(),r.profile_slot,r.curve_id.is_some())),
            pending_start: self.pending_start.is_some(),
            curve: self.curve_run.is_some(),
            scanning: self.scan.scanning,
        }
    }

    /// Strict read-only checks supplement accepted Host telemetry. The ordinary
    /// poll deliberately falls back for optional registers; a scoped relative
    /// operation cannot treat such a fallback as authoritative device input.
    async fn control_wire_profile(&self, dev: &PuffcoDevice, expected: &Profile, op: &Op) -> Result<(), CoreError> {
        // Heat-affecting optional leaves must decode exactly for Start/Boost,
        // in the same single device pass rather than a second round trip.
        let exact: &[&str] = if matches!(op, Op::Boost) {
            &["btmp", "btim"]
        } else if matches!(op, Op::Start { .. } | Op::StartTimed { .. }) {
            &["intn"]
        } else {
            &[]
        };
        let profile = dev.read_profile_verified_requiring(expected.slot, exact).await?;
        if &profile != expected { return Err(control_denied("device profile readback changed")); }
        Ok(())
    }

    async fn read_control_wire(&self, scope: &PhysicalControlScope, op: &Op) -> Result<(), CoreError> {
        let dev=self.require_dev()?;
        if dev.family != scope.device.family || dev.identity.serial != scope.device.serial {
            return Err(control_denied("current device transport identity disagrees"));
        }
        let (active,profile,heating)=match &scope.guard {
            PhysicalControlGuard::Idle { expected_active_slot,expected_profile } => (*expected_active_slot,expected_profile,false),
            PhysicalControlGuard::ProfileHeating { expected_active_slot,expected_profile,.. } => (Some(*expected_active_slot),expected_profile,true),
            PhysicalControlGuard::EmergencyStop => return Ok(()),
        };
        // Read profile/limits before final state/slot verification. No device
        // writes occur in this stage; failures return without handler dispatch.
        self.control_wire_profile(&dev,profile,op).await?;
        if matches!(op,Op::Start{..} | Op::StartTimed{..}) {
            if let Op::StartTimed { duration_s, .. } = op {
                let delta = *duration_s - profile.duration_s;
                crate::codec::absolute_override_wire(dev.family, 0.0, delta)?;
            }
            let (chamber, battery, temperature, heater) = tokio::join!(biased;
                dev.read_chamber_type(), dev.read_f("battery"), dev.read_f("user_temp"),
                read_control_heater(&self.settings, &dev)
            );
            let (chamber, battery, temperature) = (chamber?, battery?, temperature?);
            let (heater, heater_status) = heater?;
            control_start_safety(&self.settings,dev.family,profile,battery,chamber,temperature,heater,heater_status)?;
        }
        if let PhysicalControlGuard::ProfileHeating{expected_target_f,expected_total_s,..}=&scope.guard {
            if profile.intensity == crate::fields::PEAK_XL_INTENSITY {
                profile.validate_activation(dev.family, dev.read_chamber_type().await?)?;
            }
            // Direct session_target required; do not substitute cached profile,
            // heater command, or display interpolation if unavailable.
            // Toad's /p/app/thc/temp is the temporary (index -1) profile,
            // not the currently selected flash profile. Its independently
            // read user heater command is the actual operating target.
            let (target, total, elapsed) = tokio::join!(biased;
                dev.read_f(if dev.family == Family::Proxy { "heater_cmd" } else { "session_target" }),
                dev.read_f("total_time"), dev.read_f("elapsed")
            );
            let (target, total, elapsed) = (target?, total?, elapsed?);
            if target!=*expected_target_f||total!=*expected_total_s{return Err(control_denied("device session controls changed"));}
            let (temperature, heater) = tokio::join!(biased;
                dev.read_f("user_temp"), read_control_heater(&self.settings, &dev)
            );
            let temperature = temperature?;
            let (heater, heater_status) = heater?;
            control_thermal(&self.settings,dev.family,temperature,heater,heater_status,false)?;
            control_relative_safety(dev.family,&self.settings,profile,op,target,total,elapsed)?;
        }
        let current_slot=dev.read_f("active_slot").await?;
        if !current_slot.is_finite()||current_slot.fract()!=0.0||!(0.0..=(SLOT_COUNT-1) as f64).contains(&current_slot)
            || Some(current_slot as u8)!=active {
            return Err(control_denied("device active slot changed or unavailable"));
        }
        let state=dev.read_state().await?;
        if (heating&&!state.is_heating())||(!heating&&!matches!(state,OpState::Idle|OpState::TempSelect)){
            return Err(control_denied("device operating state changed"));
        }
        Ok(())
    }

    async fn admit_control_scope(&self, scope:&PhysicalControlScope, op:&Op)->Result<(),CoreError>{
        self.admit_physical_identity(&scope.device)?;
        // Freshness belongs to the observation the user acted on. The Host is
        // single-threaded, so its cached live sample cannot advance while the
        // read-only wire verification below is awaited; using wall time again
        // after that work would reject a fresh click solely because verification
        // took longer than the telemetry age limit.
        let admitted_at = now_ms();
        check_control_observation(scope,op,self.control_observation(),admitted_at)?;
        // Same-identity Stop does not wait for idle, fresh telemetry or any
        // wire admission reads. Existing handler owns its abort/restore path.
        if matches!(&scope.guard,PhysicalControlGuard::EmergencyStop){return Ok(());}
        // Bound the read-only admission window: an unresponsive optional
        // register must not retain the actor ahead of a pending emergency stop.
        tokio::time::timeout(ADMISSION_READ_TIMEOUT,self.read_control_wire(scope,op)).await
            .map_err(|_|control_denied("device verification timed out"))??;
        self.admit_physical_identity(&scope.device)?;
        check_control_observation(scope,op,self.control_observation(),admitted_at)
    }

    async fn admit_curve_scope(&self,scope:&CurveRunScope,op:&Op)->Result<(u8,Vec<(String,Vec<u8>)>),CoreError>{
        let admitted_at = now_ms();
        self.check_curve_scope_local(scope,op,admitted_at)?;
        // Retain the validated image instead of making the legacy handler
        // reread an unvalidated backup after admission.
        let backup=tokio::time::timeout(ADMISSION_READ_TIMEOUT, self.read_curve_scope_wire(scope)).await
            .map_err(|_|curve_scope_error("device verification timed out"))??;
        self.check_curve_scope_local(scope,op,admitted_at)?;
        Ok((scope.active.slot,backup))
    }
    fn check_curve_scope_local(&self,scope:&CurveRunScope,op:&Op,at_ms:u64)->Result<(),CoreError>{
        if !scope.belongs_to(&self.store){return Err(curve_scope_error("wrong store owner"));}
        self.admit_physical_identity(&scope.device)?;
        check_curve_scope(scope,op,self.control_observation(),at_ms)?;
        let guard=self.store.lock().unwrap_or_else(|p|p.into_inner());
        canonical_curve(&guard.data,&scope.curve)
    }
    async fn read_curve_backup_profile(&self,dev:&PuffcoDevice,expected:&Profile)->Result<Vec<(String,Vec<u8>)>,CoreError>{
        let mut leaves=Vec::new();
        for leaf in CURVE_VAULT_LEAVES {
            let raw=dev.read_scoped_backup_leaf(expected.slot,leaf).await?;
            check_curve_backup_leaf(dev.family,expected,leaf,&raw)?;
            leaves.push((leaf.to_string(),raw));
        }
        Ok(leaves)
    }
    async fn read_curve_scope_wire(&self,scope:&CurveRunScope)->Result<Vec<(String,Vec<u8>)>,CoreError>{
        let dev=self.require_dev()?;
        if dev.family!=scope.device.family || dev.identity.serial!=scope.device.serial{return Err(curve_scope_error("transport identity changed"));}
        // A single pass over each distinct profile minimizes round trips.
        if scope.active.slot!=CURVE_SLOT{self.read_curve_backup_profile(&dev,&scope.active).await?;}
        let scratch=self.read_curve_backup_profile(&dev,&scope.scratch).await?;
        let chamber=dev.read_chamber_type().await?;
        let battery=dev.read_f("battery").await?;
        let temp=dev.read_f("user_temp").await?;
        let (heater, heater_status)=read_control_heater(&self.settings,&dev).await?;
        if matches!(chamber,ChamberType::Unknown|ChamberType::None)||!battery.is_finite()||!(START_MIN_BATTERY_PCT..=100.0).contains(&battery){return Err(curve_scope_error("battery or chamber unavailable"));}
        scope.active.validate_activation(dev.family,chamber)?;
        control_thermal(&self.settings,dev.family,temp,heater,heater_status,true)?;
        if dev.read_f("active_slot").await?!=scope.active.slot as f64 || !matches!(dev.read_state().await?,OpState::Idle|OpState::TempSelect){return Err(curve_scope_error("slot or operating state changed"));}
        Ok(scratch)
    }

    /// Serialized Host-only action. The confirmation evidence and mutation share
    /// a single Store lock, with no await and no fallback to the legacy handler.
    fn handle_history_scoped(&mut self, scope: HistoryScope, op: Op) -> Result<(), CoreError> {
        if !scope.matches_operation(&op) || !scope.belongs_to(&self.store) { return Err(history_error()); }
        if self.rec.is_some() || self.pending_start.is_some() || self.curve_run.is_some()
            || self.live.heating || self.live.state.is_heating()
        {
            return Err(CoreError::Invalid("A recording, pending start, or curve is active; scoped history mutation was not applied.".into()));
        }

        // Track removed ownership so in-memory state can be restored if the
        // existing Store writer reports an error. This does not upgrade its
        // on-disk atomicity contract.
        enum Removed {
            One(usize, SessionRecord),
            All(Vec<SessionRecord>),
        }
        {
            let mut guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let removed = match (&scope.expectation, &op) {
                (HistoryExpectation::Delete(expected), Op::DeleteSession { id }) => {
                    let (index, current) = history_find_unique(&guard.data.sessions, id)?;
                    if history_fingerprint(current)? != *expected { return Err(history_error()); }
                    Removed::One(index, guard.data.sessions.remove(index))
                }
                (HistoryExpectation::Clear(expected), Op::ClearSessions) => {
                    if history_complete_fingerprints(&guard.data.sessions)? != *expected { return Err(history_error()); }
                    Removed::All(std::mem::take(&mut guard.data.sessions))
                }
                _ => return Err(history_error()),
            };
            guard.mark_dirty();
            if let Err(e) = guard.save_if_dirty() {
                match removed {
                    Removed::One(idx, record) => guard.data.sessions.insert(idx, record),
                    Removed::All(records) => guard.data.sessions = records,
                }
                guard.mark_dirty();
                return Err(e);
            }
        }
        // Same observable legacy side effects, only after the intended mutation.
        match op {
            Op::DeleteSession { id } => {
                if self.last_result.as_ref().is_some_and(|r| r.id == id) {
                    self.last_result = None;
                }
            }
            Op::ClearSessions => {
                self.last_result = None;
                self.activity("history", "Session history cleared");
            }
            _ => unreachable!("scope checked before mutation"),
        }
        Ok(())
    }


    async fn handle_op(&mut self, op: Op) -> Result<(), CoreError> {
        self.handle_op_guarded(op, &StopGuard::default()).await
    }

    async fn handle_op_guarded(&mut self, op: Op, stop: &StopGuard<'_>) -> Result<(), CoreError> {
        if matches!(&op, Op::Scan | Op::ConnectSimulator { .. } | Op::Disconnect | Op::RememberDevice(_)) {
            self.cancel_automatic_acquisition();
        }
        match op {
            Op::StartupScan => {
                if let Some(id) = self.settings.startup_device.as_ref().map(|d| d.id.clone()) {
                    self.begin_startup_scan(id).await?;
                }
                Ok(())
            }
            Op::StartupScanFor { expected_id } => self.begin_startup_scan(expected_id).await,
            Op::CancelAutoConnect { expected_id } => {
                if !self.scan.scanning || self.auto_connect_target() != Some(expected_id.as_str()) {
                    return Err(CoreError::Invalid("Automatic connection changed or has already finished. No connection was changed.".into()));
                }
                self.cancel_automatic_acquisition();
                Ok(())
            }
            Op::RememberDevice(on) => {
                let device = if on {
                    let id = self.connection.device_id.clone().ok_or(CoreError::NotConnected)?;
                    let info = self.device_info.as_ref().ok_or(CoreError::NotConnected)?;
                    Some(crate::store::StartupDevice { id, name: info.name.clone() })
                } else if self.connection.status == ConnStatus::Connected {
                    // Declining to remember a different connected device must
                    // not silently forget the user's existing startup target.
                    self.settings.startup_device.clone().filter(|target|
                        self.connection.device_id.as_ref() != Some(&target.id))
                } else { None };
                let serial = self.device_info.as_ref().map(|i| i.serial.clone()).unwrap_or_default();
                let decisions = self.with_store(|s| {
                    let prior = s.data.settings.clone();
                    s.data.settings.startup_device = device.clone();
                    // Record that the user has made a remember decision for this
                    // device, so the remember prompt is not shown again.
                    s.data.settings.last_device_serial = if serial.is_empty() { s.data.settings.last_device_serial.clone() } else { Some(serial.clone()) };
                    // Carry the pre-upgrade decision forward too.
                    if let Some(legacy) = prior.last_device_serial.as_deref().filter(|v| !v.trim().is_empty()) {
                        s.data.settings.remember_decided_serials.insert(legacy.to_owned());
                    }
                    if !serial.trim().is_empty() {
                        s.data.settings.remember_decided_serials.insert(serial.clone());
                    }
                    s.mark_dirty();
                    if let Err(e) = s.save() {
                        s.data.settings = prior;
                        s.mark_dirty();
                        return Err(e);
                    }
                    Ok(s.data.settings.remember_decided_serials.clone())
                })?;
                self.settings.startup_device = device;
                self.settings.remember_decided_serials = decisions;
                if !serial.is_empty() {
                    self.settings.last_device_serial = Some(serial);
                }
                Ok(())
            }
            Op::Scan => self.op_scan().await,
            Op::Connect { id } => self.op_connect(id).await,
            Op::ConnectDiscovered { id } => self.op_connect_selected(id, true).await,
            Op::ConnectSimulator { family } => self.op_connect_simulator(family).await,
            Op::DisconnectCarta { id, generation } => {
                if id.trim().is_empty()
                    || generation == 0
                    || self.carta_generation != generation
                    || !matches!(self.connection.status, ConnStatus::Connected | ConnStatus::Error)
                    || self.connection.device_id.as_ref() != Some(&id)
                    || self.carta_identity.is_none()
                    || self.dev.is_some()
                {
                    return Err(CoreError::Invalid("CARTA connection changed. Select the current device and retry.".into()));
                }
                self.cancel_automatic_acquisition();
                self.disconnect_carta().await;
                Ok(())
            }
            Op::Disconnect => {
                if self.carta_identity.is_some() {
                    self.disconnect_carta().await;
                    return Ok(());
                }
                if self.dev.is_none() {
                    self.set_connection(ConnStatus::Disconnected, "");
                    return Ok(());
                }
                self.drop_device(ConnStatus::Disconnected, String::new()).await;
                self.activity("device", "Disconnected");
                Ok(())
            }
            Op::RefreshAll => self.op_refresh_all().await,
            Op::Start { slot } => self.op_start_session(slot, None, stop).await,
            Op::StartTimed { slot, duration_s } => self.op_start_session(slot, Some(duration_s), stop).await,
            Op::Stop => {
                let dev = self.require_dev()?;
                self.pending_start = None;
                self.timed_plan_s = None;
                // Flag the curve run before talking to the device so a failed stop call still
                // leaves the governor driving the stop/restore sequence on the next tick.
                if let Some(run) = self.curve_run.as_mut() {
                    run.stop_requested = true;
                    if matches!(run.info.phase, CurvePhase::Preheat | CurvePhase::Running) {
                        run.info.message = "Stopping curve…".into();
                    }
                }
                dev.stop_session().await?;
                self.activity("session", "Session stopped");
                self.wake_poll();
                Ok(())
            }
            Op::Boost => self.op_boost().await,
            Op::AddTemp { delta_f } => {
                let dev = self.require_dev()?;
                let d = delta_f.clamp(-60.0, 60.0);
                dev.boost(d * 5.0 / 9.0, 0.0).await?;
                self.activity("session", format!("Temperature {:+}°F", d.round() as i64));
                self.wake_poll();
                Ok(())
            }
            Op::AddTime { delta_s } => {
                let dev = self.require_dev()?;
                let d = delta_s.clamp(-120.0, 120.0);
                dev.boost(0.0, d).await?;
                self.activity("session", format!("Time {:+}s", d.round() as i64));
                self.wake_poll();
                Ok(())
            }
            Op::SelectSlot { slot } => {
                let dev = self.require_dev()?;
                if slot as usize >= SLOT_COUNT {
                    return Err(CoreError::Invalid("profile slot must be 0..3".into()));
                }
                let write = dev.select_slot(slot).await;
                let mut observed = self.read_active_slot(&dev).await;
                if write.is_ok() && observed.is_some() && observed != Some(slot) {
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    observed = self.read_active_slot(&dev).await;
                }
                self.active_slot = observed;
                if !self.live.heating && self.rec.is_none() && self.curve_run.is_none() && self.pending_start.is_none() {
                    let profile = observed.and_then(|id| self.profiles.iter().find(|p| p.slot == id));
                    self.live.target_f = profile.map_or(0.0, |p| p.temp_f);
                    self.live.planned_s = profile.map_or(0.0, |p| p.duration_s);
                }
                self.last_slot_observation_at = Some(Instant::now());
                self.wake_poll();
                if let Err(error) = write {
                    self.publish();
                    return Err(error);
                }
                if self.active_slot != Some(slot) {
                    self.publish();
                    return Err(CoreError::Protocol("Selected flash slot was not confirmed by the device".into()));
                }
                let name = self.profiles.get(slot as usize).map(|p| p.name.clone()).unwrap_or_default();
                self.activity("profile", format!("Selected slot {} · {}", slot + 1, name));
                Ok(())
            }
            Op::QuickTemp { temp_f } => self.op_quick_temp(temp_f).await,
            Op::PowerOff => {
                let dev = self.require_dev()?;
                if let Some(run) = self.curve_run.as_mut() {
                    run.stop_requested = true;
                }
                if self.lantern_active {
                    let _ = self.op_lantern_stop().await;
                }
                dev.power_off().await?;
                self.intentional_sleep = true;
                self.activity("device", "Device powered off");
                self.wake_poll();
                Ok(())
            }
            Op::Sleep => {
                let dev = self.require_dev()?;
                if let Some(run) = self.curve_run.as_mut() {
                    run.stop_requested = true;
                }
                if self.lantern_active {
                    let _ = self.op_lantern_stop().await;
                }
                dev.sleep().await?;
                self.intentional_sleep = true;
                self.activity("device", "Device put to sleep");
                self.wake_poll();
                Ok(())
            }
            Op::Wake => {
                let dev = self.require_dev()?;
                dev.wake().await?;
                // A successful explicit Wake ends the user's prior intent to
                // stay asleep. Failed Wake must not silently change that intent.
                self.intentional_sleep = false;
                self.wake_poll();
                Ok(())
            }
            Op::SaveProfile { profile } => self.op_save_profile(profile).await,
            Op::SaveProfileIfCurrent { .. } => Err(CoreError::Invalid(
                "Conditional profile save requires current physical device scope.".into(),
            )),
            Op::ReloadProfiles => {
                let dev = self.require_dev()?;
                self.profiles = self.load_profiles(&dev).await;
                self.active_slot = self.read_active_slot(&dev).await;
                self.activity("profile", "Profiles reloaded from device");
                Ok(())
            }
            Op::SaveCurve { curve } => self.op_save_curve(curve),
            Op::ResetCurvePresets => self.op_reset_curve_presets(),
            Op::DeleteCurve { id } => self.op_delete_curve(&id),
            Op::ImportCurve { code } => self.op_import_curve(&code),
            Op::MarkCurveShared { id } => {
                let exists = self.with_store(|s| {
                    let ok = s.data.find_curve(&id).is_some();
                    if ok {
                        s.data.counters.curves_shared += 1;
                        s.mark_dirty();
                    }
                    ok
                });
                if !exists {
                    return Err(CoreError::Invalid("curve not found".into()));
                }
                self.refresh_unlocks();
                Ok(())
            }
            Op::RunCurve { id } => self.op_run_curve_with_backup(&id, None, stop).await,
            Op::StopCurve => self.op_stop_curve().await,
            Op::SetCurveDriver { live } => {
                self.save_field(|data| &mut data.settings.curve_driver_live, live)?;
                self.settings.curve_driver_live = live;
                Ok(())
            }
            Op::LanternSelect { kind, color } => {
                if !self.lantern_active {
                    self.lantern.kind = Some(kind);
                    self.lantern.color = color;
                    self.lantern.message.clear();
                }
                self.with_store(|s| {
                    s.data.led.kind = kind;
                    s.data.led.color = color;
                    s.mark_dirty();
                });
                Ok(())
            }
            Op::LanternStart { kind, color } => self.op_lantern_start(kind, color).await,
            Op::LanternStartWith { kind, color, params } => self.op_lantern_start_with(kind, color, params).await,
            Op::LanternStop => {
                self.op_lantern_stop().await?;
                self.glow_paused = self.live.heating;
                self.schedule_paused = schedule_window(&self.led_prefs().schedule, chrono::Local::now().time());
                Ok(())
            },
            Op::SetLedParams { params } => self.op_set_led_params(params).await,
            Op::SetAutoSessionLed { on } => {
                self.glow_paused = false;
                self.with_store(|s| {
                    s.data.led.auto_session_led = on;
                    s.mark_dirty();
                });
                Ok(())
            }
            Op::SetLedSchedule { schedule } => self.op_set_led_schedule(schedule).await,
            Op::RunLedShow { id } => self.op_run_led_show(&id).await,
            Op::StopLedShow => self.op_stop_led_show().await,
            Op::SaveLedShow { show } => self.op_save_led_show(show),
            Op::DeleteLedShow { id } => self.op_delete_led_show(&id).await,
            Op::SetBrightness { value } => {
                let dev = self.require_dev()?;
                let v = (value as f64).clamp(38.0, 255.0) as u8;
                dev.set_brightness(v).await?;
                if self.lantern_restore_brightness.is_some() {
                    self.lantern_restore_brightness = Some(v);
                    self.led_brightness_applied = None;
                }
                if let Some(info) = self.device_info.as_mut() {
                    info.brightness = v;
                }
                Ok(())
            }
            Op::SetStealth { on } => {
                let dev = self.require_dev()?;
                if on && self.lantern_active {
                    let _ = self.op_lantern_stop().await;
                }
                dev.set_stealth(on).await?;
                if let Some(info) = self.device_info.as_mut() {
                    info.stealth = on;
                }
                self.activity("device", if on { "Stealth mode on" } else { "Stealth mode off" });
                Ok(())
            }
            Op::SetReadySlot { slot } => {
                let dev = self.require_dev()?;
                if let Some(s) = slot {
                    if s as usize >= SLOT_COUNT {
                        return Err(CoreError::Invalid("ready mode slot must be 0..3".into()));
                    }
                }
                dev.set_ready_slot(slot).await?;
                if let Some(info) = self.device_info.as_mut() {
                    info.ready_mode = slot;
                }
                self.activity("device", match slot { Some(s) => format!("Ready mode set to slot {}", s + 1), None => "Ready mode disabled".into() });
                Ok(())
            }
            Op::SetDeviceName { name } => {
                let dev = self.require_dev()?;
                let trimmed = name.trim().to_string();
                if trimmed.is_empty() || trimmed.chars().count() > 29 {
                    return Err(CoreError::Invalid("Device name must be 1–29 characters.".into()));
                }
                dev.set_device_name(&trimmed).await?;
                if let Some(info) = self.device_info.as_mut() {
                    info.device_name = trimmed.clone();
                    info.name = trimmed.clone();
                }
                self.activity("device", format!("Device renamed to '{trimmed}'"));
                Ok(())
            }
            Op::UpdateSettings(patch) => {
                if patch.emergency_cutoff_f.is_some_and(|v| validated_emergency_cutoff_f(v).is_none()) {
                    return Err(control_denied("invalid thermal limit"));
                }
                let mut next = self.settings.clone();
                let mut changed_port = None;
                if let Some(v) = patch.api_enabled {
                    next.api_enabled = v;
                }
                if let Some(v) = patch.api_port {
                    if v >= 1024 {
                        next.api_port = v;
                        changed_port = Some(v);
                    }
                }
                if let Some(v) = patch.auto_record {
                    next.auto_record = v;
                }
                if let Some(v) = patch.emergency_cutoff {
                    next.emergency_cutoff = v;
                }
                if let Some(v) = patch.emergency_cutoff_f {
                    // Reject malformed thresholds rather than changing them.
                    next.emergency_cutoff_f = validated_emergency_cutoff_f(v)
                        .ok_or_else(|| control_denied("invalid thermal limit"))?;
                }
                if let Some(v) = patch.notify_unlocks {
                    next.notify_unlocks = v;
                }
                if let Some(v) = patch.curve_driver_live {
                    next.curve_driver_live = v;
                }
                if let Some(v) = patch.live_scoring {
                    next.live_scoring = v;
                }
                if let Some(v) = patch.onboarding_done {
                    next.onboarding_done = v;
                }
                if let Some(v) = patch.pairing_experienced {
                    next.pairing_experienced = v;
                }
                if let Some(v) = patch.pairing_tutorial_done {
                    next.pairing_tutorial_done = v;
                }
                if let Some(v) = patch.minimize_to_tray {
                    next.minimize_to_tray = v;
                }
                if let Some(theme) = patch.theme.filter(|t| t.len() <= 64) { next.theme = theme; }
                if let Some(v) = patch.window_opacity {
                    if v.is_finite() {
                        next.window_opacity = v.clamp(crate::store::MIN_OPACITY, 1.0);
                    }
                }
                if let Some(v) = patch.hud_opacity {
                    if v.is_finite() {
                        next.hud_opacity = v.clamp(crate::store::MIN_OPACITY, 1.0);
                    }
                }
                if let Some(v) = patch.voice_input {
                    next.voice_input = v;
                }
                if let Some(v) = patch.last_device_family {
                    next.last_device_family = v;
                }
                self.save_field(|data| &mut data.settings, next.clone())?;
                self.settings = next;
                if let Some(port) = changed_port {
                    self.api_port = port;
                }
                Ok(())
            }
            Op::DeleteSession { id } => {
                self.with_store(|s| {
                    let before = s.data.sessions.len();
                    s.data.sessions.retain(|r| r.id != id);
                    if s.data.sessions.len() != before {
                        s.mark_dirty();
                    }
                });
                if self.last_result.as_ref().map(|r| r.id == id).unwrap_or(false) {
                    self.last_result = None;
                }
                Ok(())
            }
            Op::ClearSessions => {
                self.with_store(|s| {
                    s.data.sessions.clear();
                    s.mark_dirty();
                });
                self.last_result = None;
                self.activity("history", "Session history cleared");
                Ok(())
            }
            Op::RerollDaily => self.reroll_daily(chrono::Local::now()),
            Op::DismissDaily => self.set_daily_dismissed(chrono::Local::now(), true),
            Op::ShowDaily => self.set_daily_dismissed(chrono::Local::now(), false),
            Op::DismissResult => {
                self.last_result = None;
                self.celebrations.clear();
                Ok(())
            }
            Op::SetApiStatus { running, port } => {
                self.api_running = running;
                if port != 0 {
                    self.api_port = port;
                }
                Ok(())
            }
        }
    }

    fn require_dev(&self) -> Result<Arc<PuffcoDevice>, CoreError> {
        self.dev.clone().ok_or(CoreError::NotConnected)
    }

    fn scan_event_current(&self, generation: u64) -> bool {
        self.scan.scanning && self.scan_task.as_ref().is_some_and(|task| task.generation == generation)
    }

    fn accept_scan_update(&mut self, generation: u64, devices: Vec<ScannedDevice>) -> bool {
        if !self.scan_event_current(generation) { return false; }
        self.scan.devices = devices;
        true
    }

    fn install_scan_result(&mut self, res: Result<Vec<ScannedDevice>, CoreError>) {
        self.scan.scanning = false;
        // A failing scan may have failed while stopping the radio. Keep
        // connection admission closed until another successful scan/stop.
        self.scan_stop_unconfirmed = res.is_err();
        match res {
            Ok(devices) => {
                self.scan.devices = devices;
                self.scan.error = None;
                self.scan.last_scan = Some(now_rfc3339());
            }
            Err(e) => { self.scan.devices.clear(); self.scan.last_scan = None; self.scan.error = Some(friendly_error(&e)); },
        }
    }

    fn accept_scan_done(&mut self, generation: u64, res: Result<Vec<ScannedDevice>, CoreError>) -> bool {
        if !self.scan_event_current(generation) { return false; }
        // ScanDone is sent after the owned adapter stop has completed; the
        // task performs no radio work after this event.
        self.scan_task.take();
        self.install_scan_result(res);
        true
    }

    fn selected_scan_candidate(&self, id: &str) -> bool {
        if self.scan.error.is_some() || !self.scan.bluetooth_on || id.trim().is_empty() { return false; }
        let mut matching = self.scan.devices.iter().filter(|candidate| candidate.id == id);
        matching.next().is_some_and(|candidate|candidate.candidate_support().can_attempt_connection()) && matching.next().is_none()
    }

    /// Retire a discovery before starting a new transport operation. A timeout
    /// leaves its task owned and no connect occurs; its eventual completion may
    /// still update the active scan. Never abort an in-flight radio stop.
    async fn retire_scan(&mut self) -> Result<(), CoreError> {
        let Some(mut task) = self.scan_task.take() else {
            return if self.scan.scanning {
                Err(CoreError::Invalid("Bluetooth discovery ownership is unavailable. Rescan before connecting.".into()))
            } else { Ok(()) };
        };
        task.cancel.send_replace(true);
        match tokio::time::timeout(Duration::from_secs(2), &mut task.join).await {
            Ok(Ok(res)) => {
                // A queued completion from this task is now retired, even if
                // a new scan starts before the actor receives that event.
                let outcome = res.as_ref().map(|_| ()).map_err(Clone::clone);
                self.install_scan_result(res);
                self.publish();
                outcome
            }
            Ok(Err(_)) => {
                let err = CoreError::Ble("Bluetooth discovery could not confirm that it stopped. Rescan before connecting.".into());
                self.install_scan_result(Err(err.clone()));
                self.publish();
                Err(err)
            }
            Err(_) => {
                self.scan_task = Some(task);
                let err = CoreError::Ble("Bluetooth discovery is still stopping. Wait for it to finish before connecting.".into());
                self.scan.error = Some(friendly_error(&err));
                self.publish();
                Err(err)
            }
        }
    }

    async fn prepare_manual_connect(&mut self, id: &str) -> Result<(), CoreError> {
        self.ensure_connection_switch_idle()?;
        if self.scan.scanning || self.scan_task.is_some() {
            if !self.selected_scan_candidate(id) {
                return Err(CoreError::Invalid("Select a unique supported device already discovered by this scan.".into()));
            }
            self.cancel_automatic_acquisition();
            self.retire_scan().await?;
            // Final discovery may have changed the selected advertisement
            // while its stop was pending. Never connect an obsolete row.
            if !self.selected_scan_candidate(id) {
                return Err(CoreError::Invalid("Selected device changed during discovery. Scan again.".into()));
            }
        } else {
            if self.scan_stop_unconfirmed {
                return Err(CoreError::Invalid("Bluetooth discovery did not confirm its stop. Rescan before connecting.".into()));
            }
            self.cancel_automatic_acquisition();
        }
        Ok(())
    }

    /// The picker must never degrade to the legacy registry-only API when
    /// a completion event wins the race against its queued click. In the
    /// completed path require a clean, observed scan, not a registry handle.
    async fn prepare_discovered_connect(&mut self, id: &str) -> Result<(), CoreError> {
        let observed_scan = self.scan.scanning || self.scan.last_scan.is_some();
        if !observed_scan || !self.selected_scan_candidate(id) {
            return Err(CoreError::Invalid("Selected device is not present in the current supported discovery results. Scan again.".into()));
        }
        self.prepare_manual_connect(id).await?;
        if !self.selected_scan_candidate(id) || self.scan.last_scan.is_none() {
            return Err(CoreError::Invalid("Selected device changed during discovery. Scan again.".into()));
        }
        Ok(())
    }

    async fn op_scan(&mut self) -> Result<(), CoreError> {
        if self.scan.scanning || self.scan_task.is_some() {
            return Ok(());
        }
        self.scan.devices.clear();
        self.scan.last_scan = None;
        ble::clear_registry();
        self.scan.scanning = true;
        self.scan.error = None;
        crate::carta_log::record(crate::carta_log::Event::ScanRequested);
        let adapter = ble::powered_adapter().await;
        self.scan.bluetooth_on = adapter.is_ok();
        self.publish();
        let Ok(adapter) = adapter else {
            self.scan.scanning = false;
            self.scan.error = Some("Bluetooth is turned off or no adapter was found.".into());
            crate::carta_log::record(crate::carta_log::Event::AdapterUnavailable);
            self.publish();
            return Err(CoreError::Ble("Bluetooth is turned off or no adapter was found.".into()));
        };
        let target = self.auto_connect_target().map(str::to_owned);
        let show_all = std::env::var("DEWPOINT_SHOW_ALL_BLE").map(|v| v != "0").unwrap_or(false);
        let mode = if show_all { ble::ScanMode::All } else { ble::ScanMode::PuffcoOnly };
        let ev_tx = self.ev_tx.clone();
        self.scan_generation = self.scan_generation.wrapping_add(1);
        let generation = self.scan_generation;
        let (cancel, rx) = watch::channel(false);
        let join = tokio::spawn(async move {
            let stream_tx = ev_tx.clone();
            let res = ble::scan_until_with_adapter(
                Some(adapter),
                Duration::from_secs(6),
                mode,
                Duration::from_secs(6),
                target.as_deref(),
                Some(rx),
                move |list| {
                    let _ = stream_tx.send(Internal::ScanUpdate(generation, list));
                },
            )
            .await;
            if let Err(err) = &res {
                crate::carta_log::record(crate::carta_log::Event::ScanFailed(
                    crate::carta_log::brief(err.to_string()),
                ));
            }
            let _ = ev_tx.send(Internal::ScanDone(generation, res.clone()));
            res
        });
        self.scan_task = Some(ScanTask { generation, cancel, join });
        Ok(())
    }

    fn carta_expiry(&self) -> Option<Instant> {
        let state = self.carta_state.as_ref().filter(|s| s.connected)?;
        Some(state.received_at.or(self.carta_started_at)? + Duration::from_millis(TELEMETRY_STALE_MS))
    }

    fn carta_preview_info(&self) -> Option<CartaPreviewInfo> {
        let (name, model_hint) = self.carta_identity.as_ref()?;
        let state = self.carta_state.as_ref();
        let connected = state.is_some_and(|s| s.connected);
        let now = Instant::now();
        let stale = self.carta_expiry().is_none_or(|deadline| now >= deadline);
        let sample = if connected && !stale {
            state.and_then(|s| {
                let t = s.telemetry.as_ref()?;
                let age = now.checked_duration_since(s.received_at?)?;
                let unit = t.unit;
                Some(CartaStatusView {
                    current_temp_f: t.current.zip(unit).map(|(raw, unit)| unit.to_fahrenheit(raw)),
                    reported_setting_f: unit.map(|unit| unit.to_fahrenheit(t.concentrate_target)),
                    battery_percent: t.battery_percent,
                    charging: t.charging,
                    atomizer_present: t.atomizer_present,
                    remaining_s: t.remaining_s,
                    preset: t.preset,
                    selection: t.selection.into(),
                    age_ms: u64::try_from(age.as_millis()).unwrap_or(u64::MAX),
                })
            })
        } else { None };
        Some(CartaPreviewInfo { name: name.clone(), model_hint: model_hint.clone(), connected, stale, sample })
    }

    fn accept_carta_status(&mut self, epoch: u64, state: CartaMonitorState) {
        if epoch != self.carta_generation || self.carta_monitor.is_none()
            || self.carta_state.as_ref().is_some_and(|old| !old.connected) {
            return;
        }
        let connected = state.connected;
        self.carta_state = Some(state);
        if !connected {
            // The monitor publishes terminal status before its owned cleanup.
            // Keep its task handle until close_carta joins it; dropping it here
            // would let old unsubscribe/disconnect race a replacement connection.
            let device_id = self.connection.device_id.take();
            self.set_connection(ConnStatus::Error, "CARTA disconnected");
            self.connection.device_id = device_id;
        }
        self.publish();
    }

    async fn disconnect_carta(&mut self) {
        self.close_carta().await;
        self.set_connection(ConnStatus::Disconnected, "");
        self.activity("device", "CARTA monitor closed");
    }

    async fn close_carta(&mut self) {
        self.carta_generation = self.carta_generation.wrapping_add(1);
        self.carta_identity = None;
        self.carta_state = None;
        self.carta_started_at = None;
        if let Some(monitor) = self.carta_monitor.take() { monitor.disconnect().await; }
    }

    /// A new link must not silently abandon a heating/recording/starting
    /// session on the current device. Explicit Stop/Disconnect remain the
    /// owner's recovery operations and do not use this switch guard.
    fn ensure_connection_switch_idle(&self) -> Result<(), CoreError> {
        if self.dev.is_some() && (self.live.heating || self.live.state.is_heating()
            || self.pending_start.is_some() || self.curve_run.is_some() || self.rec.is_some())
        {
            return Err(CoreError::Invalid("Stop or finish the existing device session before switching devices.".into()));
        }
        Ok(())
    }

    /// Connection setup has already published Connecting. Failed setup can
    /// leave no active device and hence no future poll to publish its error.
    fn publish_connection_failure(&mut self, detail: String) {
        self.set_connection(ConnStatus::Error, detail.clone());
        self.activity("error", format!("Connection failed: {detail}"));
        self.publish();
    }

    async fn op_connect_carta(&mut self, id: String) -> Result<(), CoreError> {
        self.ensure_connection_switch_idle()?;
        if self.dev.is_some() { self.drop_device(ConnStatus::Disconnected, String::new()).await; }
        self.close_carta().await;
        self.set_connection(ConnStatus::Connecting, "Connecting to CARTA (read only)");
        self.publish();
        let monitor = match ble::connect_carta_monitor(&id).await {
            Ok(monitor) => monitor,
            Err(err) => { self.set_connection(ConnStatus::Error, friendly_error(&err)); self.publish(); return Err(err); }
        };
        let mut receiver = monitor.subscribe();
        let initial = receiver.borrow_and_update().clone();
        if !initial.connected || receiver.has_changed().is_err() {
            self.set_connection(ConnStatus::Error, "CARTA disconnected during setup. Wake the device and reconnect.");
            self.publish();
            monitor.disconnect().await;
            return Err(CoreError::NotConnected);
        }
        self.carta_generation = self.carta_generation.wrapping_add(1);
        let epoch = self.carta_generation;
        self.carta_identity = Some((monitor.name.clone(), monitor.model_hint.clone()));
        self.remember_device_family(crate::fields::DeviceFamily::Carta);
        self.carta_state = Some(initial);
        self.carta_started_at = Some(Instant::now());
        self.carta_monitor = Some(monitor);
        self.set_connection(ConnStatus::Connected, "CARTA connected, waiting for status");
        self.connection.device_id = Some(id);
        tokio::spawn(forward_carta(receiver, self.ev_tx.clone(), epoch));
        self.activity("device", "Opened CARTA monitor (read only)");
        Ok(())
    }

    async fn op_connect(&mut self, id: String) -> Result<(), CoreError> {
        self.op_connect_selected(id, false).await
    }

    async fn op_connect_selected(&mut self, id: String, discovered_only: bool) -> Result<(), CoreError> {
        if discovered_only {
            self.prepare_discovered_connect(&id).await?;
        } else {
            self.prepare_manual_connect(&id).await?;
        }
        if ble::is_carta_candidate(&id).await? {
            return self.op_connect_carta(id).await;
        }
        if self.carta_identity.is_some() { self.close_carta().await; }
        if self.dev.is_some() {
            self.drop_device(ConnStatus::Disconnected, String::new()).await;
        }
        self.set_connection(ConnStatus::Connecting, "Connecting over Bluetooth LE…");
        self.publish();
        let res = tokio::time::timeout(Duration::from_secs(40), async {
            let (link, _) = ble::connect(&id).await?;
            PuffcoDevice::open(link).await
        })
        .await;
        let dev = match res {
            Ok(Ok(dev)) => dev,
            Ok(Err(e)) => {
                let msg = friendly_error(&e);
                self.publish_connection_failure(msg);
                return Err(e);
            }
            Err(_) => {
                let msg = "Connection timed out. Make sure the device is awake and in range.".to_string();
                self.publish_connection_failure(msg);
                return Err(CoreError::Timeout);
            }
        };
        self.finish_connect(dev, false).await?;
        self.connection.device_id = Some(id);
        Ok(())
    }

    /// In-process Puffco simulator used by the automated tests and the UI screenshot harness.
    async fn op_connect_simulator(&mut self, family: Family) -> Result<(), CoreError> {
        self.ensure_connection_switch_idle()?;
        self.retire_scan().await?;
        if self.carta_identity.is_some() { self.close_carta().await; }
        if self.dev.is_some() {
            self.drop_device(ConnStatus::Disconnected, String::new()).await;
        }
        self.set_connection(ConnStatus::Connecting, "Connecting over Bluetooth LE...");
        self.publish();
        let name = family.label();
        let link = virtual_link(family, name);
        let dev = match PuffcoDevice::open(link).await {
            Ok(dev) => dev,
            Err(error) => {
                self.publish_connection_failure(friendly_error(&error));
                return Err(error);
            }
        };
        self.finish_connect(dev, true).await
    }

    /// Persists the connected family so offline UI keeps that device's settings and wording.
    fn remember_device_family(&mut self, family: crate::fields::DeviceFamily) {
        if self.settings.last_device_family == family {
            return;
        }
        self.settings.last_device_family = family;
        self.with_store(|s| {
            s.data.settings.last_device_family = family;
            s.mark_dirty();
        });
    }

    async fn finish_connect(&mut self, dev: Arc<PuffcoDevice>, is_demo: bool) -> Result<(), CoreError> {
        self.remember_device_family(crate::fields::DeviceFamily::from_family(dev.family));
        self.dev = Some(dev.clone());
        let mut info = DeviceInfo::default();
        info.is_demo = is_demo;
        info.family = dev.family;
        info.fw = dev.identity.fw_string();
        info.model = dev.identity.model_string();
        info.fw_api = dev.identity.fw_api;
        info.serial = dev.identity.serial.clone();
        info.mac = dev.identity.mac.clone();
        info.hardware = dev.identity.hardware.parse().unwrap_or(0);
        info.chamber = dev.read_chamber_type().await.unwrap_or(crate::fields::ChamberType::Unknown);
        info.device_name = dev.read_str("device_name").await.unwrap_or_default();
        info.name = if info.device_name.trim().is_empty() {
            if info.serial.is_empty() { info.model.clone() } else { format!("{} · {}", info.model, info.serial) }
        } else {
            info.device_name.clone()
        };
        self.device_info = Some(info);
        self.profiles = self.load_profiles(&dev).await;
        self.active_slot = self.read_active_slot(&dev).await;
        self.live = LiveTelemetry::default();
        self.last_slot_observation_at = Some(Instant::now());
        self.last_temp_sample_at = None;
        // A new connection must not reuse a preview from its predecessor.
        let new_display = (*self.temp_display_tx.borrow()).cut();
        self.temp_display_tx.send_replace(new_display);
        self.live.temp_display_epoch = new_display.epoch();
        // Connecting is not a temperature/state observation. Wait for the
        // first accepted mandatory poll rather than publishing an invented
        // Idle state and default temperatures as current.
        self.live.stale = true;
        self.last_ok_ms = 0;
        self.last_slow_ms = 0;
        self.intentional_sleep = false;
        self.poll_fails = 0;
        self.poll_fail_since = None;
        self.emergency_tripped_ms = 0;
        self.set_connection(
            ConnStatus::Connected,
            "Bluetooth LE · bonded".to_string(),
        );
        self.lantern.active = false;
        self.lantern_active = false;
        self.lantern.frame_rgb = None;
        self.lantern.message.clear();
        self.show_run = None;
        self.session_led_on = false;
        self.led_show_progress = 0.0;
        self.led_sched_was_active = false;
        self.glow_paused = false;
        self.schedule_paused = false;
        self.lantern_restore_brightness = None;
        self.lantern_fail_streak = 0;
        self.led_brightness_applied = None;
        self.active_params = self.led_prefs().params.normalized();
        self.led_sched_due = Instant::now();
        let name = self.device_info.as_ref().map(|i| i.name.clone()).unwrap_or_default();
        let serial = dev.identity.serial.clone();
        self.activity("device", format!("Connected to {name}"));
        if !is_demo && !serial.is_empty() {
            self.with_store(|s| {
                if !s.data.counters.devices.contains(&serial) {
                    s.data.counters.devices.push(serial);
                    s.mark_dirty();
                }
            });
        }
        self.slow_refresh(&dev).await;
        self.refresh_unlocks();
        self.evaluate_daily(chrono::Local::now());
        self.wake_poll();
        // Restore a curve scratch profile left behind by an interrupted run.
        let pending = self.with_store(|s| s.data.curve_vault.is_some());
        if pending {
            let idle = dev.read_state().await.map(|st| !st.is_heating()).unwrap_or(false);
            if idle {
                if let Err(error) = self.recover_pending_vault(&dev).await {
                    self.activity("error", format!("Curve backup retained: {}. Confirm idle and original/scratch slot ownership; no independent edits are auto-overwritten.", friendly_error(&error)));
                }
            } else {
                self.activity("profile", "A curve backup is pending and will be restored once the device is idle");
            }
        }
        Ok(())
    }

    fn clear_vault_if_match(&mut self, stamp: &str) {
        self.with_store(|s| {
            if s.data.curve_vault.as_ref().map(|v| v.created_at == stamp).unwrap_or(false) {
                s.data.curve_vault = None;
                s.mark_dirty();
            }
        });
    }

    /// Restore a pending vault backup left behind by an interrupted curve run. Only touches the
    /// device when it is idle; on success clears the persisted backup, refreshes the cached slot
    /// profile and re-selects the original slot.
    async fn recover_pending_vault(&mut self, dev: &PuffcoDevice) -> Result<bool, CoreError> {
        let Some(v) = self.with_store(|s| s.data.curve_vault.clone()) else {
            return Ok(false);
        };
        vault_require_idle(dev).await?;
        restore_vault(dev, &v, v.original_slot, self.device_info.as_ref().map(|info| info.is_demo)).await?;
        self.clear_vault_if_match(&v.created_at);
        if let Some(p) = self.profiles.get_mut(v.slot as usize) {
            if let Ok(readback) = dev.read_profile(v.slot).await {
                *p = readback;
            }
        }
        self.active_slot = Some(v.original_slot);
        self.activity("profile", "Restored your slot 4 profile from an interrupted curve backup");
        Ok(true)
    }

    async fn load_profiles(&self, dev: &PuffcoDevice) -> Vec<Profile> {
        let mut profiles = dev.read_profiles().await;
        if profiles.len() < SLOT_COUNT {
            profiles = (0..SLOT_COUNT as u8).map(Profile::default_slot).collect();
        }
        profiles.truncate(SLOT_COUNT);
        profiles
    }

    async fn read_active_slot(&self, dev: &PuffcoDevice) -> Option<u8> {
        dev.read_f("active_slot").await.ok().and_then(decode_active_slot)
    }

    async fn op_refresh_all(&mut self) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        self.profiles = self.load_profiles(&dev).await;
        self.active_slot = self.read_active_slot(&dev).await;
        self.slow_refresh(&dev).await;
        self.wake_poll();
        Ok(())
    }

    async fn verify_peak_activation_intensity(&self, dev: &PuffcoDevice, slot: u8) -> Result<(), CoreError> {
        if dev.family != Family::Peak { return Ok(()); }
        let raw = dev.read_leaf_raw(slot, "intn").await?;
        let value = crate::codec::read_f32(&raw).filter(|_| raw.len() == 4)
            .ok_or_else(|| control_denied("Peak profile intensity unavailable"))? as f64;
        if !dev.family.supports_profile_intensity(value) {
            return Err(control_denied("Peak profile intensity unsupported"));
        }
        if value == crate::fields::PEAK_XL_INTENSITY && dev.read_chamber_type().await? != ChamberType::Xl {
            return Err(control_denied("Peak XL requires a verified 3DXL chamber"));
        }
        Ok(())
    }

    async fn op_start_session(&mut self, slot: Option<u8>, duration_override_s: Option<f64>, stop: &StopGuard<'_>) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        if let Some(target) = duration_override_s {
            if !target.is_finite() || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&target) {
                return Err(CoreError::Invalid(format!(
                    "Temporary session duration must be between {UI_DURATION_MIN_S:.0} and {UI_DURATION_MAX_S:.0} seconds."
                )));
            }
        }
        if self.curve_run.is_some() {
            return Err(CoreError::Invalid("A curve run is in progress. Abort it first.".into()));
        }
        if self.live.heating {
            return Err(CoreError::Invalid("A session is already heating. Stop it first.".into()));
        }
        if self.live.battery_pct > 0.0 && self.live.battery_pct < START_MIN_BATTERY_PCT {
            return Err(CoreError::Invalid(format!("Battery is below {START_MIN_BATTERY_PCT}%. Charge the device before starting.")));
        }
        if self.live.temp_f >= 580.0 {
            return Err(CoreError::Invalid("Chamber is too hot to start. Let it cool down.".into()));
        }
        let slot = slot.or(self.active_slot).ok_or_else(|| control_denied("active slot unavailable"))?;
        let profile = unique_control_profile(&self.profiles, slot)?.clone();
        let override_delta = match duration_override_s {
            Some(target) => {
                let delta = target - profile.duration_s;
                crate::codec::absolute_override_wire(dev.family, 0.0, delta)?;
                Some((target, delta))
            }
            None => None,
        };
        if !matches!(self.live.state, OpState::Idle | OpState::TempSelect) {
            // A rejected or uncertain wake must not be followed by a start request.
            dev.wake().await.map_err(|e| e.at_start_stage(StartStage::Wake))?;
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        stop.read_only(self.verify_peak_activation_intensity(&dev, slot)).await?;
        dev.start_session_checked(slot, || stop.check().map_err(|_| CoreError::Invalid(
            "Start superseded by Stop after profile selection. The selected profile may have changed.".into()
        ))).await?;
        if let Some((target, delta)) = override_delta {
            if let Err(e) = dev.set_absolute_overrides(None, Some(delta)).await {
                let stopped = dev.stop_session().await;
                self.wake_poll();
                return Err(match stopped {
                    Ok(()) => CoreError::Protocol(format!(
                        "Temporary duration override could not be applied ({e}); the session was stopped."
                    )),
                    Err(stop) => CoreError::Protocol(format!(
                        "Temporary duration override could not be applied ({e}); stopping the session also failed ({stop}). Check the device."
                    )),
                });
            }
            self.timed_plan_s = Some(target);
        } else {
            self.timed_plan_s = None;
        }
        let planned_s = override_delta.map(|(target, _)| target).unwrap_or(profile.duration_s);
        self.pending_start = Some(StartHint {
            slot,
            profile_name: profile.name.clone(),
            planned_s,
            curve: None,
            at_ms: now_ms(),
        });
        self.active_slot = Some(slot);
        let message = if override_delta.is_some() {
            format!("Started '{}' — {:.0}°F for {:.0}s (temporary session length)", profile.name, profile.temp_f, planned_s)
        } else {
            format!("Started '{}' — {:.0}°F for {:.0}s", profile.name, profile.temp_f, planned_s)
        };
        self.activity("session", message);
        self.wake_poll();
        Ok(())
    }

    async fn op_boost(&mut self) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        if !self.live.heating {
            return Err(CoreError::Invalid("Boost is only available while a session is heating.".into()));
        }
        let slot = self.rec.as_ref().and_then(|r| r.profile_slot).or(self.active_slot)
            .ok_or_else(|| control_denied("active slot unavailable"))?;
        let profile = unique_control_profile(&self.profiles, slot)?.clone();
        self.verify_peak_activation_intensity(&dev, slot).await?;
        dev.boost(profile.boost_temp_f * 5.0 / 9.0, profile.boost_time_s).await?;
        self.activity("session", format!("Boosted +{:.0}°F for +{:.0}s", profile.boost_temp_f, profile.boost_time_s));
        self.wake_poll();
        Ok(())
    }

    async fn op_quick_temp(&mut self, temp_f: f64) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        if self.live.heating {
            return Err(CoreError::Invalid("Stop the session before changing the setpoint. Use Boost during a session.".into()));
        }
        let slot = self.active_slot.ok_or_else(|| control_denied("active slot unavailable"))?;
        unique_control_profile(&self.profiles, slot)?;
        control_target(&self.settings, temp_f, UI_TEMP_MIN_F)?;
        let temp = temp_f;
        let written = dev.write_leaf_f(slot, "temp", temp).await;
        let observed = dev.verify_profile_number(slot, "temp", temp).await;
        self.wake_poll();
        if let Ok(actual) = &observed {
            if let Some(p) = self.profiles.get_mut(slot as usize) {
                let reset = &mut self.reset_targets[slot as usize];
                let original = reset.filter(|(_, applied)| *applied == p.temp_f)
                    .map_or(p.temp_f, |(original, _)| original);
                *reset = (original != *actual && (UI_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(&original))
                    .then_some((original, *actual));
                p.temp_f = *actual;
            }
            self.live.target_f = *actual;
        }
        written?;
        let actual = observed?;
        dev.select_slot(slot).await?;
        self.activity("profile", format!("Set slot {} to {:.0}°F", slot + 1, actual));
        Ok(())
    }

    async fn op_save_profile(&mut self, profile: Profile) -> Result<(), CoreError> {
        self.op_save_profile_checked(profile, None).await
    }

    async fn op_save_profile_checked(
        &mut self, profile: Profile, expected: Option<Profile>,
    ) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        if profile.slot as usize >= SLOT_COUNT {
            return Err(CoreError::Invalid("profile slot must be 0..3".into()));
        }
        // A draft's sanitized display bounds are not physical write bounds.
        // Reject rather than silently clamp a requested temperature upward.
        control_target(&self.settings, profile.temp_f, UI_TEMP_MIN_F)?;
        let profile = profile.sanitized();
        if dev.family == Family::Peak && profile.intensity == crate::fields::PEAK_XL_INTENSITY {
            profile.validate_selection(dev.family)?;
        } else {
            profile.validate()?;
        }
        let slot = profile.slot;
        if self.live.heating || self.curve_run.is_some() || self.rec.is_some()
            || dev.read_state().await? != OpState::Idle {
            return Err(CoreError::Invalid("Wait until the device is idle before saving a flash profile.".into()));
        }
        let pending_backup = self.with_store(|s| s.data.curve_vault.as_ref().is_some_and(|backup| backup.slot == slot));
        if pending_backup {
            return Err(CoreError::Invalid("This slot has a pending curve backup; restore it before saving.".into()));
        }
        if let Some(expected) = expected {
            if expected.slot != slot {
                return Err(CoreError::Invalid("Profile save baseline belongs to another slot; nothing was written.".into()));
            }
            let current = dev.read_profile_verified(slot).await?;
            if current != expected {
                // Publish the new verified observation before returning the
                // error. No writes, slot changes, or achievement counters.
                if let Some(saved) = self.profiles.get_mut(slot as usize) {
                    *saved = current;
                }
                self.wake_poll();
                self.publish();
                return Err(CoreError::Invalid("Flash profile changed since editing began; review the latest saved profile before retrying. Nothing was written.".into()));
            }
            // Verifying all profile leaves takes multiple round trips. The
            // physical device can enter a session independently of this Host
            // during those reads. Recheck immediately before starting writes.
            // This is a best-effort wire guard, not a device-side CAS lock.
            if dev.read_state().await? != OpState::Idle {
                self.wake_poll();
                return Err(CoreError::Invalid("Device is no longer idle; no profile changes were written.".into()));
            }
        }
        // A flash save is not slot selection. Read back the actual device even if
        // an operation partially fails; never publish the requested draft as fact.
        self.reset_targets[slot as usize] = None;
        let written = dev.write_profile(&profile).await;
        let observed = dev.read_profile_verified(slot).await;
        if let Ok(actual) = &observed {
            if let Some(p) = self.profiles.get_mut(slot as usize) { *p = actual.clone(); }
        }
        self.active_slot = self.read_active_slot(&dev).await;
        self.wake_poll();
        if let Err(e) = written {
            self.publish();
            return Err(e);
        }
        let actual = match observed {
            Ok(actual) => actual,
            Err(e) => { self.publish(); return Err(e); }
        };
        self.with_store(|s| {
            s.data.counters.profiles_saved = s.data.counters.profiles_saved.saturating_add(1);
            s.mark_dirty();
        });
        self.refresh_unlocks();
        self.activity("profile", format!("Saved and verified flash profile '{}'", actual.name));
        Ok(())
    }

    fn edit_curves<R>(&self, edit: impl FnOnce(&mut StoreData) -> Result<R, CoreError>) -> Result<R, CoreError> {
        let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
        let prior = (store.data.curves.clone(), store.data.curve_presets.clone(), store.data.counters.curves_imported);
        let result = edit(&mut store.data).and_then(|value| {
            store.save()?;
            Ok(value)
        });
        if result.is_err() {
            (store.data.curves, store.data.curve_presets, store.data.counters.curves_imported) = prior;
        }
        result
    }

    fn op_save_curve(&mut self, curve: Curve) -> Result<(), CoreError> {
        let now = now_rfc3339();
        let preset_id = curve.builtin && Curve::builtin_presets().iter().any(|b| b.id == curve.id);
        if preset_id && self.curve_run.as_ref().is_some_and(|r| r.curve.id == curve.id) {
            return Err(CoreError::Invalid("This preset is running. Stop the curve before editing it.".into()));
        }
        let saved = self.edit_curves(|data| {
            let mut c = curve;
            if preset_id {
                c.builtin = true;
                c.name = data.unique_curve_name(&c.name, Some(&c.id));
                return data.upsert_curve_preset(c);
            }
            c.builtin = false;
            if c.created_at.trim().is_empty() {
                c.created_at = now;
            }
            if c.id.trim().is_empty() || Curve::builtin_presets().iter().any(|b| b.id == c.id) {
                let base = crate::curve::slug(&c.name);
                let mut id = base.clone();
                let mut n = 2;
                while data.all_curves().iter().any(|b| b.id == id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                c.id = id;
            }
            c.name = data.unique_curve_name(&c.name, Some(&c.id));
            c = c.validate_and_fix()?;
            if c.id.is_empty() {
                c.id = crate::curve::slug(&c.name);
            }
            data.upsert_curve(c.clone())?;
            Ok(c)
        })?;
        self.refresh_unlocks();
        self.activity("curve", format!("Curve saved: '{}'", saved.name));
        Ok(())
    }

    fn op_reset_curve_presets(&mut self) -> Result<(), CoreError> {
        if self.curve_run.is_some() {
            return Err(CoreError::Invalid("Stop the active curve before resetting presets to factory defaults.".into()));
        }
        let changed = !self.store.lock().unwrap_or_else(|p| p.into_inner()).data.curve_presets.is_empty();
        if changed {
            self.save_field(|data| &mut data.curve_presets, Vec::new())?;
            self.activity("curve", "Factory curve presets restored");
        }
        Ok(())
    }

    fn op_delete_curve(&mut self, id: &str) -> Result<(), CoreError> {
        if self.curve_run.as_ref().map(|r| r.curve.id == id).unwrap_or(false) {
            return Err(CoreError::Invalid("This curve is running. Abort the run before deleting it.".into()));
        }
        let builtin = Curve::builtin_presets().iter().any(|b| b.id == id);
        if builtin {
            return Err(CoreError::Invalid("Built-in presets cannot be deleted.".into()));
        }
        self.edit_curves(|data| {
            if !data.delete_curve(id) {
                return Err(CoreError::Invalid("Curve not found.".into()));
            }
            Ok(())
        })?;
        self.activity("curve", "Curve deleted");
        Ok(())
    }

    fn op_import_curve(&mut self, code: &str) -> Result<(), CoreError> {
        let now = now_rfc3339();
        let saved = self.edit_curves(|data| {
            let mut c = Curve::prepare_import_code(code, &data.all_curves())?;
            c.created_at = now;
            data.upsert_curve(c.clone())?;
            data.counters.curves_imported += 1;
            Ok(c)
        })?;
        self.refresh_unlocks();
        self.activity("curve", format!("Imported curve '{}'", saved.name));
        Ok(())
    }

    // ---------------------------------------------------------------- curves (governor)

    async fn op_run_curve_with_backup(
        &mut self, id: &str, scoped_backup: Option<(u8, Vec<(String, Vec<u8>)>)>, stop: &StopGuard<'_>,
    ) -> Result<(), CoreError> {
        stop.check()?;
        let dev = self.require_dev()?;
        if self.curve_run.is_some() {
            return Err(CoreError::Invalid("A curve run is already in progress.".into()));
        }
        if self.live.heating || self.live.state.is_heating() {
            return Err(CoreError::Invalid("Stop the current session before running a curve.".into()));
        }
        if self.live.battery_pct > 0.0 && self.live.battery_pct < START_MIN_BATTERY_PCT {
            return Err(CoreError::Invalid(format!("Battery is below {START_MIN_BATTERY_PCT}%. Charge the device before running a curve.")));
        }
        let curve = {
            let guard = self.store.lock().unwrap_or_else(|p| p.into_inner());
            guard.data.find_curve(id)
        }
        .ok_or_else(|| CoreError::Invalid("Curve not found.".into()))?;
        curve.validate()?;
        let initial_temp_f = curve.sample(0.0).clamp(SAFE_TEMP_MIN_F, SAFE_TEMP_MAX_F);
        let duration = curve.duration_s.clamp(15.0, 120.0);

        let (original_slot,leaves)=if let Some(backup)=scoped_backup{
            // Serialized scoped admission just captured exact bytes + active
            // slot and denied outstanding vault/unknown/busy state. Do not
            // apply legacy pending-vault recovery or tolerant re-read here.
            backup
        }else{
            if !matches!(self.live.state, OpState::Idle | OpState::TempSelect) {
                let _ = dev.wake().await;
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            // A previous run whose restore failed still owns slot 4: recover it before backing up
            // again, otherwise the new backup would capture the scratch profile instead of the user's.
            stop.check()?;
            self.recover_pending_vault(&dev).await?;
            stop.check()?;
            let original_slot = stop.read_only(dev.read_f("active_slot"))
                .await
                .ok()
                .map(|v| v.round() as i64)
                .filter(|s| (0..SLOT_COUNT as i64).contains(s))
                .unwrap_or(0) as u8;
            stop.check()?;

            // Backup the dedicated curve slot raw leaves so the user's profiles stay untouched.
            let mut leaves = Vec::new();
            for leaf in CURVE_VAULT_LEAVES {
                let raw = stop.read_only(dev.read_scoped_backup_leaf(CURVE_SLOT, leaf)).await?;
                leaves.push((leaf.to_string(), raw));
            }
            (original_slot,leaves)
        };
        let owner = curve_vault_owner(&dev, self.device_info.as_ref().map(|info| info.is_demo))?;
        let expected_scratch = curve_scratch_bytes(dev.family, &leaves, initial_temp_f, duration)?;
        let backup = VaultBackup { owner: Some(owner), curve_id: curve.id.clone(), slot: CURVE_SLOT, original_slot, leaves,
            expected_scratch: Some(expected_scratch), created_at: fresh_vault_stamp() };
        validate_vault_shape(&backup)?;
        // Persist the vault before touching the device so an interrupted run can always be undone.
        let backup_saved = backup.clone();
        stop.check()?;
        self.with_store(|s| -> Result<(), CoreError> {
            if s.data.curve_vault.is_some() {
                return Err(CoreError::Invalid("A previous curve backup is still pending.".into()));
            }
            s.data.curve_vault = Some(backup_saved);
            s.mark_dirty();
            // Do not overwrite flash if the complete original backup is not durable.
            if let Err(e) = s.save() {
                s.data.curve_vault = None;
                s.mark_dirty();
                return Err(e);
            }
            Ok(())
        })?;

        // Use precisely the journaled scratch plan, including unchanged Proxy
        // fields. This prevents setup/recovery from drifting to different bytes.
        let mut start_attempted = false;
        let setup: Result<(), CoreError> = async {
            let planned = backup.expected_scratch.as_ref()
                .ok_or_else(|| CoreError::Invalid("Missing exact scratch plan".into()))?;
            for (leaf, raw) in planned {
                let original = backup.leaves.iter().find(|(name, _)| name == leaf)
                    .ok_or_else(|| CoreError::Invalid("Missing original scratch leaf".into()))?;
                if original.1 == *raw { continue; }
                stop.read_only(vault_require_idle(&dev)).await?;
                if stop.read_only(dev.read_f("active_slot")).await? != f64::from(original_slot) {
                    return Err(CoreError::Invalid("Active slot changed during curve setup; backup retained".into()));
                }
                if stop.read_only(dev.read_scoped_backup_leaf(CURVE_SLOT, leaf)).await? != original.1 {
                    return Err(CoreError::Invalid("Scratch profile changed before setup; backup retained".into()));
                }
                // A started flash write must settle before another write/Stop.
                // Do not begin another mutation once the same-owner Stop queues.
                stop.check()?;
                let result = dev.write_leaf_raw(CURVE_SLOT, leaf, raw).await;
                // Preserve existing optional Peak boost/intensity handling; a
                // rejected leaf remains original, which recovery accepts.
                if !matches!(leaf.as_str(), "btmp" | "btim" | "intn") { result?; }
            }
            // Proxy scratch keeps its exact original LED projector, boost and
            // intensity bytes. No compact LED encoding or unrelated writes.
            let readback = stop.read_only(dev.read_profile(CURVE_SLOT)).await?;
            if (readback.temp_f - initial_temp_f).abs() > 2.5 {
                return Err(CoreError::Invalid("Device did not accept the curve starting temperature.".into()));
            }
            if (readback.duration_s - duration).abs() > duration.max(10.0) * 0.12 {
                return Err(CoreError::Invalid("Device did not accept the curve duration.".into()));
            }
            stop.read_only(vault_require_idle(&dev)).await?;
            if stop.read_only(dev.read_f("active_slot")).await? != f64::from(original_slot) {
                return Err(CoreError::Invalid("Active slot changed before selecting the curve scratch".into()));
            }
            stop.check()?;
            dev.select_slot(CURVE_SLOT).await?;
            tokio::time::sleep(Duration::from_millis(40)).await;
            stop.read_only(self.verify_peak_activation_intensity(&dev, CURVE_SLOT)).await?;
            stop.read_only(vault_require_idle(&dev)).await?;
            if stop.read_only(dev.read_f("active_slot")).await? != f64::from(CURVE_SLOT) {
                return Err(CoreError::Invalid("Curve scratch slot was not confirmed before Start".into()));
            }
            stop.check()?;
            dev.start_session_checked(CURVE_SLOT, || {
                stop.check()?;
                start_attempted = true;
                Ok(())
            }).await?;
            Ok(())
        }
        .await;
        if let Err(e) = setup {
            if stop.check().is_err() {
                // The urgent command must be next, not a long flash restore.
                // The journal is already durable; the normal idle recovery
                // path verifies ownership and exact bytes before restoring it.
                self.activity("curve", "Curve setup superseded by Stop; profile backup retained for verified idle recovery.");
                self.wake_poll();
                return Err(e);
            }
            // A failed pre-Start profile/slot comparison is not authority to
            // stop an unrelated session. Only clean up a possibly applied Start
            // on the exact scratch owner which is observed heating right now.
            if start_attempted
                && curve_vault_owner(&dev, self.device_info.as_ref().map(|info| info.is_demo)).ok().as_ref() == backup.owner.as_ref()
                && dev.read_f("active_slot").await.is_ok_and(|slot| slot == f64::from(CURVE_SLOT))
                && dev.read_state().await.is_ok_and(OpState::is_heating)
            {
                let _ = dev.stop_session().await;
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            match restore_vault(&dev, &backup, original_slot, self.device_info.as_ref().map(|info| info.is_demo)).await {
                Ok(()) => self.clear_vault_if_match(&backup.created_at),
                Err(re) => {
                    tracing::warn!("vault restore after failed curve start failed: {re}");
                    self.activity("error", format!("Curve backup retained: {}. Confirm the device is idle, and export your data before manually recovering any independently edited profile.", friendly_error(&re)));
                }
            }
            self.activity("error", format!("Curve could not start: {}", friendly_error(&e)));
            return Err(e);
        }

        let now = now_ms();
        let driver = if self.settings.curve_driver_live { "live" } else { "boost" };
        let info = CurveRunInfo {
            curve_id: curve.id.clone(),
            curve_name: curve.name.clone(),
            phase: CurvePhase::Preheat,
            elapsed_s: 0.0,
            duration_s: duration,
            remaining_s: duration,
            setpoint_f: initial_temp_f,
            actual_f: self.live.temp_f,
            peak_f: 0.0,
            driver: driver.to_string(),
            message: "Waiting for preheat…".to_string(),
            slot: CURVE_SLOT,
        };
        self.pending_start = Some(StartHint {
            slot: CURVE_SLOT,
            profile_name: curve.name.clone(),
            planned_s: duration,
            curve: Some((curve.id.clone(), curve.name.clone(), duration)),
            at_ms: now,
        });
        self.curve_run = Some(CurveRun {
            curve: curve.clone(),
            info,
            started_ms: now,
            curve_start_ms: None,
            backup,
            original_slot,
            stop_requested: false,
            stop_issued: false,
            stop_started_ms: 0,
            idle_reads: 0,
            live_fail_streak: 0,
            verify_misses: 0,
            extended_s: 0.0,
            initial_temp_f,
            peak_f: 0.0,
            natural_end: false,
            aborted: false,
            proxy_drive: None,
            proxy_owner_lost: false,
        });
        self.activity("curve", format!("Curve '{}' started — {} (slot {})", curve.name, crate::curve::summarize_temps(&curve), CURVE_SLOT + 1));
        self.wake_poll();
        Ok(())
    }

    async fn op_stop_curve(&mut self) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        let demo = self.device_info.as_ref().map(|info| info.is_demo);
        let Some(run) = self.curve_run.as_mut() else {
            return Err(CoreError::Invalid("No curve run is active.".into()));
        };
        if matches!(run.info.phase, CurvePhase::Stopping | CurvePhase::Restoring) {
            return Ok(());
        }
        if !run.stop_requested {
            run.stop_requested = true;
            run.info.message = "Stopping curve…".into();
            let name = run.curve.name.clone();
            if dev.family != Family::Proxy || Self::proxy_curve_owns_slot(&dev, run, demo).await {
                let _ = dev.stop_session().await;
            } else {
                run.proxy_owner_lost = true;
                run.aborted = true;
                run.info.message = "Proxy curve owner changed; no unrelated session was stopped.".into();
            }
            self.activity("curve", format!("Curve '{name}' aborted by user"));
            self.wake_poll();
        }
        Ok(())
    }

    async fn tick_curve(&mut self, now: u64) {
        let Some(dev) = self.dev.clone() else {
            self.curve_run = None;
            return;
        };
        let demo = self.device_info.as_ref().map(|info| info.is_demo);
        let mut finish = false;
        let mut skip_restore_while_hot = false;
        let mut switched = false;
        let (natural, aborted);
        {
            let Some(run) = self.curve_run.as_mut() else { return };
            run.info.actual_f = self.live.temp_f;
            run.peak_f = run.peak_f.max(self.live.temp_f);
            run.info.peak_f = run.peak_f;
            let since_start = now.saturating_sub(run.started_ms);
            match run.info.phase {
                CurvePhase::Preheat => {
                    if run.stop_requested && !run.stop_issued {
                        run.info.phase = CurvePhase::Stopping;
                        run.stop_issued = false;
                        run.stop_started_ms = now;
                        run.idle_reads = 0;
                    } else if self.live.heating {
                        // The curve clock only starts once the device reports ACTIVE/HEATING. The
                        // scratch session's own elapsed timer starts at the preheat -> active
                        // transition, so starting the clock earlier (for example on a warm chamber
                        // that satisfies warm while the device is still in preheat) would make the
                        // curve finish early relative to the device session. A device that never
                        // leaves preheat is still caught by PREHEAT_TIMEOUT_MS.
                        if self.live.state.is_ready() {
                            run.info.phase = CurvePhase::Running;
                            run.curve_start_ms = Some(now);
                            run.info.message = "Preheat reached - tracking curve".into();
                            run.idle_reads = 0;
                        } else if since_start > PREHEAT_TIMEOUT_MS {
                            run.info.message = "Preheat timed out".into();
                            run.stop_requested = true;
                            run.info.phase = CurvePhase::Stopping;
                            run.stop_issued = false;
                            run.stop_started_ms = now;
                            run.idle_reads = 0;
                            run.aborted = true;
                        }
                    } else if since_start > 1500 {
                        run.idle_reads += 1;
                        if run.idle_reads >= 3 {
                            run.info.message = "Device did not start the curve session".into();
                            run.aborted = true;
                            run.info.phase = CurvePhase::Stopping;
                            run.stop_issued = false;
                            run.stop_started_ms = now;
                            run.idle_reads = 0;
                        }
                    }
                }
                CurvePhase::Running => {
                    let elapsed = run.curve_start_ms.map(|t| (now.saturating_sub(t)) as f64 / 1000.0).unwrap_or(0.0);
                    let duration = run.info.duration_s;
                    let clamped = elapsed.min(duration);
                    let setpoint = run.curve.sample(clamped);
                    run.info.elapsed_s = clamped;
                    run.info.remaining_s = (duration - clamped).max(0.0);
                    run.info.setpoint_f = setpoint;

                    if run.stop_requested && !run.stop_issued {
                        run.info.phase = CurvePhase::Stopping;
                        run.stop_started_ms = now;
                        run.idle_reads = 0;
                        // Keep a more specific reason (for example the emergency cutoff message).
                        if !run.aborted {
                            run.info.message = "Stopping curve…".into();
                        }
                    } else if elapsed >= duration {
                        // Apply the final setpoint once while the session is still live so the
                        // curve always reaches its last keyframe value before the stop is issued.
                        if self.live.heating && dev.family != Family::Proxy {
                            switched |= Self::apply_curve_setpoint(&dev, run, &self.live, setpoint).await;
                        }
                        run.info.phase = CurvePhase::Stopping;
                        run.stop_issued = false;
                        run.stop_started_ms = now;
                        run.idle_reads = 0;
                        run.info.message = "Curve finished - restoring profiles".into();
                        run.natural_end = true;
                    } else if elapsed > 3.0 && !self.live.heating {
                        run.idle_reads += 1;
                        if run.idle_reads >= 2 {
                            if elapsed >= duration - 3.5 {
                                run.natural_end = true;
                                run.info.message = "Curve finished - restoring profiles".into();
                            } else {
                                run.aborted = true;
                                run.info.message = "Session ended early by the device".into();
                            }
                            finish = true;
                        }
                    } else {
                        run.idle_reads = 0;
                        if dev.family == Family::Proxy {
                            let demo = self.device_info.as_ref().map(|info| info.is_demo);
                            match Self::apply_proxy_curve_setpoint(&dev, run, &self.settings, demo, setpoint, now).await {
                                Ok(changed) => switched |= changed,
                                Err(ProxyCurveStepError::IdleObserved) => {
                                    // The same owner/slot became idle between the live poll
                                    // and the governor's fresh reads. Do not send a Stop or a
                                    // target write to an already ended session. Let the next
                                    // successful poll prove idle again before restoring flash.
                                    let observed_elapsed = run.curve_start_ms.map_or(elapsed, |start| {
                                        now_ms().saturating_sub(start) as f64 / 1000.0
                                    });
                                    run.natural_end = observed_elapsed >= duration - 3.5;
                                    run.aborted = !run.natural_end;
                                    run.info.phase = CurvePhase::Restoring;
                                    run.info.message = if run.natural_end {
                                        "Curve finished - restoring profiles".into()
                                    } else {
                                        "Session ended early by the device".into()
                                    };
                                }
                                Err(ProxyCurveStepError::Control(err)) => {
                                    run.aborted = true;
                                    run.stop_requested = true;
                                    run.info.phase = CurvePhase::Stopping;
                                    run.stop_issued = false;
                                    run.stop_started_ms = now;
                                    run.idle_reads = 0;
                                    run.info.message = if matches!(control_cutoff(&self.settings), Ok(Some(limit)) if setpoint >= limit) {
                                        format!("EMERGENCY CUTOFF: planned curve target {setpoint:.0} F reached the safety limit; no new target applied")
                                    } else {
                                        format!("Proxy curve stopped: {}", friendly_error(&err))
                                    };
                                }
                            }
                        } else {
                            switched |= Self::apply_curve_setpoint(&dev, run, &self.live, setpoint).await;
                        }
                    }
                }
                CurvePhase::Stopping => {
                    if dev.family == Family::Proxy {
                        // A new profile selection can belong to another user session.
                        // Never issue an abort or restore flash against that session.
                        if !Self::proxy_curve_owns_slot(&dev, run, demo).await {
                            run.proxy_owner_lost = true;
                            run.aborted = true;
                            finish = true;
                            skip_restore_while_hot = true;
                            run.info.message = "Curve ownership no longer confirmed; backup retained. Confirm the device is idle before recovery.".into();
                        }
                    }
                    if !finish && !run.stop_issued {
                        run.stop_issued = true;
                        run.stop_started_ms = now;
                        run.idle_reads = 0;
                        let _ = dev.stop_session().await;
                    } else if !finish && self.live.heating {
                        run.idle_reads = 0;
                        // Device still heating: nag it with another stop command, and never restore while hot.
                        let _ = dev.stop_session().await;
                    } else {
                        run.idle_reads += 1;
                    }
                    let graced = now.saturating_sub(run.stop_started_ms) > STOP_GRACE_MS && !self.live.heating;
                    let hard_cap = now.saturating_sub(run.stop_started_ms) > 15_000;
                    if run.idle_reads >= 2 || graced {
                        finish = true;
                    } else if hard_cap {
                        // Give up waiting, but never rewrite slot 4 while the device is still hot.
                        finish = true;
                        skip_restore_while_hot |= self.live.heating;
                    }
                }
                CurvePhase::Restoring => {
                    finish = true;
                }
            }
        }
        if switched {
            self.activity("curve", "Curve driver switched to boost fallback: the live setpoint was not confirmed by the device");
        }
        if !finish {
            return;
        }
        // Restore the profile vault and close out the run.
        let Some(mut run) = self.curve_run.take() else { return };
        natural = run.natural_end;
        aborted = run.aborted;
        run.info.phase = CurvePhase::Restoring;
        let still_hot = self.live.heating || skip_restore_while_hot;
        let mut restore_ok = false;
        if still_hot {
            tracing::warn!("curve '{}' ended but the device is still heating; keeping the slot 4 backup", run.curve.name);
        } else {
            for attempt in 0..3 {
                match restore_vault(&dev, &run.backup, run.original_slot, self.device_info.as_ref().map(|info| info.is_demo)).await {
                    Ok(()) => {
                        restore_ok = true;
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("vault restore attempt {} failed: {e}", attempt + 1);
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        }
        // A curve aborted before the device reported heating can leave its
        // StartHint behind. Once the current poll proves idle and the run is
        // over, retire only that run's hint. Vault recovery remains separate.
        if !still_hot && self.pending_start.as_ref().is_some_and(|hint| {
            hint.curve.as_ref().is_some_and(|(id, _, _)| id == &run.curve.id)
        }) && !self.live.stale && control_fresh(self.live.updated_ms, now_ms())
            && matches!(self.live.state, OpState::Idle | OpState::TempSelect)
        {
            self.pending_start = None;
        }
        let how = if natural {
            "completed".to_string()
        } else if aborted {
            format!("ended early - {}", if run.info.message.is_empty() { "stopped" } else { run.info.message.as_str() })
        } else {
            "aborted by user".to_string()
        };
        if restore_ok {
            self.clear_vault_if_match(&run.backup.created_at);
            self.activity("curve", format!("Curve '{}' {how} · driver {}", run.curve.name, run.info.driver));
        } else if run.proxy_owner_lost {
            self.activity("error", format!("Curve '{}' ownership could not be verified; no unrelated session was stopped and slot 4 backup was retained. Check the physical device and stop it there if it is heating.", run.curve.name));
        } else if still_hot {
            self.activity("error", format!("Curve '{}' stopped but the device is still heating - slot 4 backup kept and will be restored once the device is idle", run.curve.name));
        } else {
            self.activity("error", format!("Curve '{}' finished but the profile backup could not be fully restored", run.curve.name));
        }
        self.wake_poll();
    }

/// Proxy cumulative override is an absolute offset from the verified live base;
/// not a per-tick error from the current heater command. Never extend duration
/// or write unrelated time override. Use the pinned Puffsn0w governor envelope (-60..+15 F).
fn proxy_curve_offset_c(base_f: f64, desired_f: f64) -> Result<f64, CoreError> {
    if !base_f.is_finite() || !desired_f.is_finite() {
        return Err(CoreError::Invalid("Proxy curve target unavailable".into()));
    }
    let delta = desired_f - base_f;
    if !(-60.0..=15.0).contains(&delta) {
        return Err(CoreError::Unsupported("Proxy override cannot safely reach this curve target".into()));
    }
    Ok(delta * 5.0 / 9.0)
}

async fn proxy_curve_owns_slot(dev: &PuffcoDevice, run: &CurveRun, demo: Option<bool>) -> bool {
    !run.proxy_owner_lost && run.backup.owner.is_some() && run.backup.slot == CURVE_SLOT
        && curve_vault_owner(dev, demo).ok().as_ref() == run.backup.owner.as_ref()
        && matches!(dev.read_f("active_slot").await, Ok(v) if v == CURVE_SLOT as f64)
}

async fn proxy_curve_session_guard(dev: &PuffcoDevice, run: &mut CurveRun, demo: Option<bool>) -> Result<(), ProxyCurveStepError> {
    if !Self::proxy_curve_owns_slot(dev, run, demo).await {
        run.proxy_owner_lost = true;
        return Err(CoreError::Invalid("Proxy curve ownership or selected slot changed".into()).into());
    }
    match dev.read_state().await? {
        state if state.is_ready() => Ok(()),
        OpState::Idle | OpState::TempSelect => Err(ProxyCurveStepError::IdleObserved),
        _ => Err(CoreError::Invalid("Proxy curve no longer has an active session".into()).into()),
    }
}

async fn proxy_curve_base_f(dev: &PuffcoDevice) -> Result<f64, CoreError> {
    let raw = dev.read_live_target_raw().await?;
    if raw.len() != 4 {
        return Err(CoreError::Protocol("Proxy live base has invalid length".into()));
    }
    // Official Toad uses signed int32 tenths Celsius; never infer an encoding
    // from a plausible float, or guess a temperature when this register is absent.
    let c = i32::from_le_bytes(raw.try_into().map_err(|_| CoreError::Protocol("Proxy base read malformed".into()))?) as f64 / 10.0;
    let f = crate::codec::c_to_f(c);
    if !(SAFE_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(&f) {
        return Err(CoreError::Protocol("Proxy live base outside safe bounds".into()));
    }
    Ok(f)
}

async fn apply_proxy_curve_setpoint(
    dev: &PuffcoDevice, run: &mut CurveRun, settings: &crate::store::Settings,
    demo: Option<bool>, desired: f64, now: u64,
) -> Result<bool, ProxyCurveStepError> {
    control_target(settings, desired, SAFE_TEMP_MIN_F)?;
    Self::proxy_curve_session_guard(dev, run, demo).await?;
    let temperature = dev.read_f("user_temp").await?;
    let (heater, heater_status) = read_control_heater(settings, dev).await?;
    control_thermal(settings, dev.family, temperature, heater, heater_status, false)?;
    let measured_base = Self::proxy_curve_base_f(dev).await?;
    let override_c = dev.read_f("temp_override").await?;
    let command = dev.heater_cmd_f().await?;
    control_target(settings, command, SAFE_TEMP_MIN_F)?;
    if !override_c.is_finite() || override_c.abs() > 60.0 * 5.0 / 9.0 {
        return Err(CoreError::Protocol("Proxy temperature override unavailable or outside bounds".into()).into());
    }

    if run.proxy_drive.is_none() {
        // Starting from a stale/other temporary profile is not evidence the curve
        // owns the live base. Also don't silently clear an existing user override.
        if (measured_base - run.initial_temp_f).abs() > 3.0
            || override_c.abs() > 0.2 || (command - measured_base).abs() > 6.0 {
            return Err(CoreError::Protocol("Proxy starting live base/override not confirmed".into()).into());
        }
        run.proxy_drive = Some(ProxyCurveDrive {
            base_f: measured_base, last_base_f: measured_base, last_override_c: override_c, pending: None, last_send_ms: None,
        });
    }
    let mut drive = run.proxy_drive.take().ok_or_else(|| CoreError::Protocol("Missing Proxy drive state".into()))?;
    // Keep ownership state in the run even if a transport operation fails.
    let result: Result<bool, ProxyCurveStepError> = async {
        let mut switched = false;
        if (measured_base - drive.last_base_f).abs() > 1.0
            || (override_c - drive.last_override_c).abs() > 0.11 {
            return Err(CoreError::Protocol("Proxy curve base or cumulative override changed externally".into()).into());
        }
        if let Some((expected, issued)) = drive.pending {
            if (command - expected).abs() <= 5.0 {
                drive.pending = None;
            } else if now.saturating_sub(issued) < 1500 {
                return Ok(false);
            } else if run.info.driver == "live" && override_c.abs() <= 0.2 {
                // The direct write was not confirmed at the read-only heater target.
                // Restore the known original RAM base, then verify before taking the
                // narrowly bounded cumulative-offset route. No retry of the failed target.
                Self::proxy_curve_session_guard(dev, run, demo).await?;
                dev.write_live_target_f(drive.base_f).await?;
                if (Self::proxy_curve_base_f(dev).await? - drive.base_f).abs() > 0.5
                    || (dev.heater_cmd_f().await? - drive.base_f).abs() > 5.0 {
                    return Err(CoreError::Protocol("Proxy live base restore not confirmed".into()).into());
                }
                drive.last_base_f = drive.base_f;
                drive.pending = None;
                drive.last_send_ms = Some(now);
                run.info.driver = "boost".into();
                run.info.message = "Proxy live target not confirmed; using bounded temperature override".into();
                switched = true;
                return Ok(switched);
            } else {
                return Err(CoreError::Protocol("Proxy heater target did not confirm the curve request".into()).into());
            }
        }
        if drive.last_send_ms.is_some_and(|at| now.saturating_sub(at) < 600) {
            return Ok(false);
        }
        if (desired - command).abs() < 2.0 {
            return Ok(false);
        }
        Self::proxy_curve_session_guard(dev, run, demo).await?;
        if run.info.driver == "live" {
            if override_c.abs() > 0.2 || (measured_base - drive.last_base_f).abs() > 1.0 {
                return Err(CoreError::Protocol("Proxy live target changed outside this curve".into()).into());
            }
            match dev.write_live_target_f(desired).await {
                Ok(()) => {},
                Err(CoreError::Lorax(_)) if (Self::proxy_curve_base_f(dev).await? - drive.base_f).abs() <= 0.5
                    && (dev.heater_cmd_f().await? - drive.base_f).abs() <= 5.0
                    && dev.read_f("temp_override").await?.abs() <= 0.2 => {
                    // Explicit device rejection, original base/command still confirmed:
                    // do not retry the live write; take the bounded cumulative path.
                    drive.last_base_f = drive.base_f;
                    drive.last_send_ms = Some(now);
                    run.info.driver = "boost".into();
                    run.info.message = "Proxy live write rejected; using bounded temperature override".into();
                    return Ok(true);
                },
                Err(err) => return Err(err.into()),
            }
            let confirmed = Self::proxy_curve_base_f(dev).await?;
            if (confirmed - desired).abs() > 0.5 {
                return Err(CoreError::Protocol("Proxy live target readback mismatch".into()).into());
            }
            drive.last_base_f = confirmed;
        } else {
            if (measured_base - drive.base_f).abs() > 1.0 {
                return Err(CoreError::Protocol("Proxy cumulative override base changed".into()).into());
            }
            let absolute_c = Self::proxy_curve_offset_c(drive.base_f, desired)?;
            dev.set_absolute_overrides(Some(absolute_c), None).await?;
            drive.last_override_c = (absolute_c * 10.0).round() / 10.0;
        }
        drive.last_send_ms = Some(now);
        drive.pending = Some((desired, now));
        Ok(switched)
    }.await;
    run.proxy_drive = Some(drive);
    result
}

/// Apply one curve setpoint through the selected driver.
///
/// live: write /p/app/thc/temp and confirm the device's commanded heater target follows within
///       12 F. Five consecutive misses (or two failed writes) switch the run to boost fallback.
/// boost: nudge the device target with tmpo in steps of at most 15 F, and extend session time
///        with timo when the device would otherwise end before the curve clock reaches duration.
/// Returns true when the driver just switched to boost fallback (caller logs it once).
async fn apply_curve_setpoint(dev: &PuffcoDevice, run: &mut CurveRun, live: &LiveTelemetry, setpoint: f64) -> bool {
    let mut switched = false;
    if run.info.driver == "live" {
        match dev.write_live_target_f(setpoint).await {
            Ok(()) => {
                run.live_fail_streak = 0;
                match dev.heater_cmd_f().await {
                    Ok(cmd) if cmd > 0.0 && (cmd - setpoint).abs() <= 12.0 => {
                        run.verify_misses = 0;
                    }
                    _ => {
                        run.verify_misses += 1;
                        if run.verify_misses >= 5 {
                            run.info.driver = "boost".into();
                            run.info.message = "Live target not confirmed - switched to boost fallback".into();
                            run.verify_misses = 0;
                            run.live_fail_streak = 0;
                            switched = true;
                        }
                    }
                }
            }
            Err(_) => {
                run.live_fail_streak += 1;
                if run.live_fail_streak >= 2 {
                    run.info.driver = "boost".into();
                    run.info.message = "Live target write failed - switched to boost fallback".into();
                    run.live_fail_streak = 0;
                    run.verify_misses = 0;
                    switched = true;
                }
            }
        }
        return switched;
    }
    // Boost override driver.
    let cur = if live.heater_cmd_f > 1.0 && live.heating {
        live.heater_cmd_f
    } else if live.session_target_f > 1.0 {
        live.session_target_f
    } else {
        setpoint
    };
    let delta_f = (setpoint - cur).clamp(-15.0, 15.0);
    if delta_f.abs() >= 5.0 {
        let _ = dev.boost(delta_f * 5.0 / 9.0, 0.0).await;
    }
    // Device duration = curve duration + whatever time overrides we already added. Without the
    // accumulator every tick would see the same shortfall again and extend the session forever.
    let wanted = (run.info.duration_s - run.info.elapsed_s).max(0.0);
    let device_remaining = (run.info.duration_s + run.extended_s - live.elapsed_s).max(0.0);
    if run.info.elapsed_s > 1.0 && wanted > device_remaining + 1.5 {
        let ext = (wanted - device_remaining).min(30.0);
        if ext > 0.05 && dev.boost(0.0, ext).await.is_ok() {
            run.extended_s += ext;
        }
    }
    false
}

    async fn drop_device(&mut self, status: ConnStatus, detail: String) {
        // Invalidate the render-only stream before any awaited cleanup or shutdown.
        let invalidated = (*self.temp_display_tx.borrow()).cut();
        self.temp_display_tx.send_replace(invalidated);
        if let Some(dev) = self.dev.take() {
            if let Some(run) = self.curve_run.take() {
                let demo = self.device_info.as_ref().map(|info| info.is_demo);
                if dev.family != Family::Proxy || Self::proxy_curve_owns_slot(&dev, &run, demo).await {
                    let _ = dev.stop_session().await;
                    if restore_vault(&dev, &run.backup, run.original_slot, demo).await.is_ok() {
                        self.clear_vault_if_match(&run.backup.created_at);
                    } else if dev.family == Family::Proxy {
                        self.activity("error", "Proxy curve recovery not verified; slot 4 backup retained. Check the physical device and stop it there if it is heating.");
                    }
                } else {
                    self.activity("error", "Proxy curve ownership not verified; no unrelated session was stopped and slot 4 backup was retained. Check the physical device and stop it there if it is heating.");
                }
            }
            if self.rec.is_some() {
                self.finalize_recording();
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), dev.client.shutdown()).await;
        } else {
            self.curve_run = None;
        }
        self.device_info = None;
        self.live = LiveTelemetry::default();
        self.last_temp_sample_at = None;
        self.reset_targets.fill(None);
        self.profiles = (0..SLOT_COUNT as u8).map(Profile::default_slot).collect();
        self.active_slot = None;
        self.last_slot_observation_at = None;
        self.pending_start = None;
        self.timed_plan_s = None;
        self.poll_fails = 0;
        self.poll_fail_since = None;
        self.poll_due = Instant::now() + Duration::from_secs(3600);
        self.lantern.active = false;
        self.lantern_active = false;
        self.lantern.frame_rgb = None;
        self.lantern.message.clear();
        self.lantern_restore_brightness = None;
        self.lantern_fail_streak = 0;
        self.led_brightness_applied = None;
        self.show_run = None;
        self.session_led_on = false;
        self.led_show_progress = 0.0;
        self.led_sched_was_active = false;
        self.led_sched_due = Instant::now() + Duration::from_secs(10);
        self.set_connection(status, detail);
    }

    // ---------------------------------------------------------------- LED / lantern

    fn led_prefs(&self) -> LedPrefs {
        self.store.lock().unwrap_or_else(|p| p.into_inner()).data.led.clone()
    }

    fn custom_shows(&self) -> Vec<LedShow> {
        self.store.lock().unwrap_or_else(|p| p.into_inner()).data.led_shows.clone()
    }

    fn find_show(&self, id: &str) -> Option<LedShow> {
        merged_shows(self.custom_shows()).into_iter().find(|s| s.id == id)
    }

    fn resolve_frame(kind: LanternKind, color: Rgb, t: u64, params: &LedParams) -> LanternFrame {
        let mut frame = lantern::frame_with(kind, color, t, LANTERN_SEED, params);
        if matches!(kind, LanternKind::Breathing | LanternKind::NightLight) {
            frame.hold_ms = 50;
        } else {
            if kind != LanternKind::Static && params.intensity > 0.0 {
                frame.hold_ms = 50;
            }
            frame.rgb.anim = crate::codec::ANIM_STEADY;
        }
        frame
    }

    fn show_step_params(&self, step: &crate::led_show::LedStep) -> LedParams {
        let brightness = self.led_prefs().params.brightness;
        LedParams {
            speed: step.speed,
            intensity: step.intensity,
            brightness,
            palette: step.palette.clone(),
            secondary: None,
        }
        .normalized()
    }

    async fn apply_frame_brightness(&mut self, dev: &PuffcoDevice, frame: &LanternFrame) {
        let Some(b) = frame.brightness else {
            if self.lantern_restore_brightness.is_some() {
                self.restore_lantern_brightness(dev).await;
            }
            return;
        };
        let b = b.max(38);
        if self.led_brightness_applied == Some(b) {
            return;
        }
        if self.lantern_restore_brightness.is_none() {
            self.lantern_restore_brightness = self.device_info.as_ref().map(|d| d.brightness);
        }
        if dev.set_brightness(b).await.is_ok() {
            if let Some(info) = self.device_info.as_mut() {
                info.brightness = b;
            }
            self.led_brightness_applied = Some(b);
        }
    }

    async fn restore_lantern_brightness(&mut self, dev: &PuffcoDevice) {
        self.led_brightness_applied = None;
        if let Some(b) = self.lantern_restore_brightness.take() {
            let _ = dev.set_brightness(b).await;
            if let Some(info) = self.device_info.as_mut() {
                info.brightness = b;
            }
        }
    }

    async fn push_lantern(&mut self, dev: &PuffcoDevice, frame: &LanternFrame, params: &LedParams, step: usize) -> Result<(), CoreError> {
        let changed = self.lantern_step != Some(step);
        if !changed && self.native_mood { return Ok(()) }
        self.apply_frame_brightness(dev, frame).await;
        if changed {
            let kind = self.lantern.kind.ok_or_else(|| CoreError::Invalid("Missing lantern effect".into()))?;
            self.native_mood = match lantern::mood(kind, self.lantern.color, params) {
                Some(mood) => dev.try_mood(&mood).await?,
                None => false,
            };
            if !self.session_led_on && self.lantern.message != "Session glow" {
                self.lantern.message = if self.native_mood {
                    match kind {
                        LanternKind::Static => "On device · Steady color",
                        LanternKind::Disco if params.palette.is_none() => "On device · Party Mode",
                        LanternKind::Disco => "On device · Disco",
                        LanternKind::Waterfall => "On device · Vertical Slideshow",
                        LanternKind::Meteor => "On device · Spin",
                        LanternKind::Breathing | LanternKind::NightLight => "On device · Breathing",
                        _ => "On device · Fade",
                    }
                } else if kind == LanternKind::Static || params.intensity == 0.0 {
                    "Steady color"
                } else if matches!(kind, LanternKind::Breathing | LanternKind::NightLight) && !dev.lantern_cbor().await? {
                    "On device · Compact breathing"
                } else {
                    "Desktop animation · Keep connected"
                }.into();
                self.lantern.message.push_str(" | ");
                self.lantern.message.push_str(dev.lantern_encoding_label());
            }
        }
        let mut output = *frame;
        if !self.native_mood && frame.rgb.anim == crate::codec::ANIM_BREATHING && dev.lantern_cbor().await? {
            let elapsed = now_ms().saturating_sub(self.lantern_started_ms) as f64;
            let phase = elapsed * params.speed as f64 * std::f64::consts::TAU / 3400.0;
            let scale = 1.0 - 0.35 * params.intensity as f64 * (1.0 - phase.cos());
            let [r, g, b] = [frame.rgb.r, frame.rgb.g, frame.rgb.b].map(|v| (v as f64 * scale).round() as u8);
            output.rgb = Rgb::steady(r, g, b);
        }
        if !self.native_mood && (changed || self.lantern.frame_rgb != Some(output.rgb)) {
            dev.set_led_frame(&output).await?;
        }
        self.lantern_step = Some(step);
        self.lantern.frame_rgb = (!self.native_mood).then_some(output.rgb);
        Ok(())
    }

    async fn send_on_frame(&mut self, dev: &PuffcoDevice, frame: &LanternFrame, params: &LedParams) -> Result<(), CoreError> {
        dev.lantern_cbor().await?;
        self.lantern_step = None;
        let result = async {
            self.push_lantern(dev, frame, params, 0).await?;
            dev.start_lantern_timer().await
        }.await;
        if result.is_err() {
            let _ = dev.lantern_off().await;
            self.restore_lantern_brightness(dev).await;
        }
        result
    }

    /// Start a single-effect lantern (manual, schedule or session glow). Replaces any running show.
    async fn start_lantern(&mut self, dev: &PuffcoDevice, kind: LanternKind, color: Rgb, params: &LedParams, message: &str) -> Result<(), CoreError> {
        let params = params.normalized();
        self.show_run = None;
        self.led_show_progress = 0.0;
        self.session_led_on = false;
        self.led_sched_was_active = false;
        self.active_params = params.clone();
        self.lantern.kind = Some(kind);
        self.lantern.color = color;
        self.lantern.active = true;
        self.lantern.message = message.to_string();
        self.lantern_active = true;
        let now = now_ms();
        self.lantern_started_ms = now;
        self.lantern_fail_streak = 0;
        let frame = Self::resolve_frame(kind, color, 0, &self.active_params);
        if let Err(e) = self.send_on_frame(dev, &frame, &params).await {
            self.lantern_active = false;
            self.lantern.active = false;
            self.lantern.frame_rgb = None;
            self.lantern.message.clear();
            return Err(e);
        }
        self.lantern_due = Instant::now() + Duration::from_millis(frame.hold_ms);
        self.wake_poll();
        Ok(())
    }

    fn note_lantern_effect(&mut self, kind: LanternKind) {
        self.with_store(|s| {
            let id = kind.id().to_string();
            if !s.data.counters.lantern_effects.contains(&id) {
                s.data.counters.lantern_effects.push(id);
                s.mark_dirty();
            }
        });
        self.refresh_unlocks();
    }

    async fn op_lantern_start(&mut self, kind: LanternKind, color: Rgb) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        if self.device_info.as_ref().map(|d| d.stealth).unwrap_or(false) {
            return Err(CoreError::Invalid("Stealth mode is on. Turn it off to use the lantern.".into()));
        }
        let params = self.led_prefs().params.normalized();
        self.with_store(|s| {
            s.data.led.kind = kind;
            s.data.led.color = color;
            s.mark_dirty();
        });
        self.start_lantern(&dev, kind, color, &params, "").await?;
        self.note_lantern_effect(kind);
        self.activity("lantern", format!("Lantern on: {}", kind.name()));
        Ok(())
    }

    async fn op_lantern_start_with(&mut self, kind: LanternKind, color: Rgb, params: LedParams) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        if self.device_info.as_ref().map(|d| d.stealth).unwrap_or(false) {
            return Err(CoreError::Invalid("Stealth mode is on. Turn it off to use the lantern.".into()));
        }
        let params = params.normalized();
        self.with_store(|s| {
            s.data.led.kind = kind;
            s.data.led.color = color;
            s.data.led.params = params.clone();
            s.mark_dirty();
        });
        self.start_lantern(&dev, kind, color, &params, "").await?;
        self.note_lantern_effect(kind);
        self.activity("lantern", format!("Lantern on: {}", kind.name()));
        Ok(())
    }

    async fn op_lantern_stop(&mut self) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        self.show_run = None;
        self.led_show_progress = 0.0;
        self.session_led_on = false;
        self.led_sched_was_active = false;
        self.lantern_active = false;
        self.lantern.active = false;
        self.lantern.frame_rgb = None;
        self.lantern.message.clear();
        let stopped = dev.lantern_off().await;
        self.restore_lantern_brightness(&dev).await;
        stopped?;
        self.activity("lantern", "Lantern off");
        self.wake_poll();
        Ok(())
    }

    async fn op_set_led_params(&mut self, params: LedParams) -> Result<(), CoreError> {
        let params = params.normalized();
        self.with_store(|s| {
            s.data.led.params = params.clone();
            s.mark_dirty();
        });
        if self.active_params == params { return Ok(()) }
        self.active_params = params.clone();
        if self.lantern_active && self.show_run.is_none() {
            if let (Some(dev), Some(kind)) = (self.dev.clone(), self.lantern.kind) {
                let t = now_ms().saturating_sub(self.lantern_started_ms);
                let frame = Self::resolve_frame(kind, self.lantern.color, t, &self.active_params);
                self.lantern_step = None;
                if let Err(e) = self.push_lantern(&dev, &frame, &params, 0).await {
                    let _ = self.op_lantern_stop().await;
                    return Err(e);
                }
                self.lantern_fail_streak = 0;
                self.lantern_due = Instant::now() + Duration::from_millis(frame.hold_ms);
            }
        }
        Ok(())
    }

    async fn op_set_led_schedule(&mut self, schedule: LedSchedule) -> Result<(), CoreError> {
        let schedule = validate_schedule(schedule)?;
        self.schedule_paused = false;
        self.with_store(|s| {
            s.data.led.schedule = schedule;
            s.mark_dirty();
        });
        let was_active = self.led_sched_was_active;
        self.led_sched_was_active = false;
        if was_active && self.lantern_active && self.show_run.is_none() && self.dev.is_some() {
            let _ = self.op_lantern_stop().await;
        }
        if self.dev.is_some() {
            self.led_sched_due = Instant::now();
        }
        Ok(())
    }

    async fn op_run_led_show(&mut self, id: &str) -> Result<(), CoreError> {
        let dev = self.require_dev()?;
        if self.device_info.as_ref().map(|d| d.stealth).unwrap_or(false) {
            return Err(CoreError::Invalid("Stealth mode is on. Turn it off to run LED shows.".into()));
        }
        let show = self.find_show(id).ok_or_else(|| CoreError::Invalid("unknown LED show".into()))?;
        show.validate()?;
        let first = show.steps.first().cloned().ok_or_else(|| CoreError::Invalid("LED show has no steps".into()))?;
        if self.lantern_active {
            self.op_lantern_stop().await?;
        }
        self.show_run = None;
        self.lantern_active = false;
        self.lantern.active = false;
        self.lantern.frame_rgb = None;
        self.session_led_on = false;
        self.led_sched_was_active = false;
        let now = now_ms();
        self.show_run = Some(ShowRun { show: show.clone(), started_ms: now });
        self.lantern_active = true;
        self.lantern.active = true;
        self.lantern.kind = Some(first.effect);
        self.lantern.color = first.color;
        self.lantern.message.clear();
        self.lantern_started_ms = now;
        self.lantern_fail_streak = 0;
        self.led_show_progress = 0.0;
        let params = self.show_step_params(&first);
        let frame = Self::resolve_frame(first.effect, first.color, 0, &params);
        if let Err(e) = self.send_on_frame(&dev, &frame, &params).await {
            self.show_run = None;
            self.lantern_active = false;
            self.lantern.active = false;
            self.lantern.frame_rgb = None;
            self.lantern.message.clear();
            return Err(e);
        }
        let delay = frame.hold_ms.min((first.hold_s * 1000.0) as u64);
        self.lantern_due = Instant::now() + Duration::from_millis(delay);
        self.activity("led", format!("LED show: {}", show.name));
        self.wake_poll();
        Ok(())
    }

    async fn op_stop_led_show(&mut self) -> Result<(), CoreError> {
        self.show_run = None;
        self.led_show_progress = 0.0;
        if self.dev.is_some() {
            self.op_lantern_stop().await?;
        } else {
            self.lantern_active = false;
            self.lantern.active = false;
            self.lantern.frame_rgb = None;
            self.lantern.message.clear();
            self.session_led_on = false;
            self.led_sched_was_active = false;
        }
        Ok(())
    }

    fn op_save_led_show(&mut self, show: LedShow) -> Result<(), CoreError> {
        let claimed_builtin = show.builtin;
        let id_was_empty = show.id.trim().is_empty();
        let mut show = show.sanitized();
        if claimed_builtin || show.builtin {
            return Err(CoreError::Invalid("Built-in LED shows cannot be overwritten; save a copy instead.".into()));
        }
        show.builtin = false;
        show.validate()?;
        let mut shows = self.custom_shows();
        if id_was_empty {
            let mut existing: Vec<String> = led_show::builtin_shows().into_iter().map(|b| b.id).collect();
            existing.extend(shows.iter().map(|s| s.id.clone()));
            show.id = led_show::slug_id(&show.name, &existing);
        } else if led_show::builtin_shows().iter().any(|b| b.id == show.id) {
            return Err(CoreError::Invalid("Built-in LED shows cannot be overwritten; save a copy instead.".into()));
        }
        if show.created_at.trim().is_empty() {
            show.created_at = now_rfc3339();
        }
        let name = show.name.clone();
        if let Some(existing) = shows.iter_mut().find(|x| x.id == show.id) {
            *existing = show;
        } else {
            shows.push(show);
        }
        self.save_field(|data| &mut data.led_shows, shows)?;
        self.activity("led", format!("LED show saved: {name}"));
        Ok(())
    }

    async fn op_delete_led_show(&mut self, id: &str) -> Result<(), CoreError> {
        if led_show::builtin_shows().iter().any(|b| b.id == id) {
            return Err(CoreError::Invalid("built-in LED shows cannot be deleted".into()));
        }
        let mut shows = self.custom_shows();
        let before = shows.len();
        shows.retain(|show| show.id != id);
        if shows.len() == before {
            return Err(CoreError::Invalid("LED show not found".into()));
        }
        self.save_field(|data| &mut data.led_shows, shows)?;
        let active = self.show_run.as_ref().map(|r| r.show.id == id).unwrap_or(false);
        if active {
            if self.dev.is_some() {
                let _ = self.op_lantern_stop().await;
            } else {
                self.show_run = None;
                self.led_show_progress = 0.0;
                self.lantern_active = false;
                self.lantern.active = false;
                self.lantern.frame_rgb = None;
            }
        }
        self.activity("led", "LED show deleted");
        Ok(())
    }

    /// Automatic schedule check (every ~10s): enters the window when the lantern is free, leaves it
    /// only if the schedule itself was the one that turned the lantern on.
    async fn led_schedule_tick(&mut self) {
        let Some(dev) = self.dev.clone() else { return };
        let schedule = self.led_prefs().schedule;
        let now_local = chrono::Local::now().time();
        let in_window = schedule_window(&schedule, now_local);
        self.schedule_paused &= in_window;
        if in_window {
            if matches!(self.live.state, OpState::Off | OpState::Sleep | OpState::CoolDown) { return; }
            if self.schedule_paused || self.led_sched_was_active || self.lantern_active || self.show_run.is_some() || self.session_led_on {
                return;
            }
            if self.connection.status != ConnStatus::Connected {
                return;
            }
            if self.device_info.as_ref().map(|d| d.stealth).unwrap_or(false) || self.live.heating {
                return;
            }
            let params = schedule.params.normalized();
            self.with_store(|s| {
                s.data.led.kind = schedule.kind;
                s.data.led.color = schedule.color;
                s.data.led.params = params.clone();
                s.mark_dirty();
            });
            match self.start_lantern(&dev, schedule.kind, schedule.color, &params, "").await {
                Ok(()) => {
                    self.led_sched_was_active = true;
                    self.activity("lantern", format!("LED schedule on: {}", schedule.kind.name()));
                }
                Err(e) => tracing::debug!("led schedule start failed: {e}"),
            }
        } else if self.led_sched_was_active {
            self.led_sched_was_active = false;
            if self.lantern_active && self.dev.is_some() {
                let _ = self.op_lantern_stop().await;
                self.activity("lantern", "LED schedule off");
            }
        }
    }

    /// Session glow: breathing effect while the device is heating, when enabled in prefs.
    async fn led_session_tick(&mut self) {
        let Some(dev) = self.dev.clone() else { return };
        let heating = self.live.heating;
        let prefs = self.led_prefs();
        self.glow_paused &= heating;
        if self.glow_paused { return; }
        if self.session_led_on {
            if !heating || !prefs.auto_session_led {
                self.session_led_on = false;
                if self.lantern_active && self.show_run.is_none() && self.dev.is_some() {
                    let _ = self.op_lantern_stop().await;
                }
            }
            return;
        }
        if !heating || !prefs.auto_session_led || self.lantern_active || self.show_run.is_some() {
            return;
        }
        if self.connection.status != ConnStatus::Connected {
            return;
        }
        if self.device_info.as_ref().map(|d| d.stealth).unwrap_or(false) {
            return;
        }
        let mut params = prefs.params.clone();
        params.speed = 1.6;
        let params = params.normalized();
        match self.start_lantern(&dev, LanternKind::Breathing, prefs.color, &params, "Session glow").await {
            Ok(()) => {
                self.session_led_on = true;
                self.led_sched_was_active = false;
            }
            Err(e) => tracing::debug!("session glow start failed: {e}"),
        }
    }

    /// Cleanly end the active LED show: lantern off, restore brightness, clear run state.
    async fn finish_show(&mut self, dev: &PuffcoDevice, natural: bool) {
        let name = self.show_run.take().map(|r| r.show.name).unwrap_or_default();
        self.led_show_progress = 0.0;
        self.lantern_active = false;
        self.lantern.active = false;
        self.lantern.frame_rgb = None;
        self.lantern.message.clear();
        self.session_led_on = false;
        let _ = dev.lantern_off().await;
        self.restore_lantern_brightness(dev).await;
        if natural {
            self.activity("led", format!("LED show finished: {name}"));
        }
        self.wake_poll();
    }

    async fn lantern_tick(&mut self) {
        let Some(dev) = self.dev.clone() else {
            self.lantern_active = false;
            return;
        };
        if self.lantern.kind.is_none() {
            self.lantern_active = false;
            return;
        }
        let now = now_ms();

        if now.saturating_sub(self.lantern_started_ms) >= 7_200_000 {
            let _ = self.op_lantern_stop().await;
            return;
        }
        let sampled = Instant::now();
        if let Some(run) = &self.show_run {
            let show = run.show.clone();
            let elapsed_s = now.saturating_sub(run.started_ms) as f64 / 1000.0;
            if !show.loop_forever && elapsed_s >= show.duration_s() {
                self.finish_show(&dev, true).await;
                return;
            }
            let Some(cursor) = show.step_at(elapsed_s) else {
                self.finish_show(&dev, true).await;
                return;
            };
            let Some(step) = show.steps.get(cursor.step_index).cloned() else {
                self.finish_show(&dev, true).await;
                return;
            };
            let params = self.show_step_params(&step);
            let frame = Self::resolve_frame(step.effect, step.color, cursor.local_ms, &params);
            let step_remaining_ms = (step.hold_s * 1000.0 - cursor.local_ms as f64).max(0.0);
            let hold_ms = if self.native_mood { 250 } else { frame.hold_ms }.min(step_remaining_ms.max(1.0) as u64);
            self.lantern.kind = Some(step.effect);
            self.lantern.color = step.color;
            self.led_show_progress = cursor.progress.clamp(0.0, 1.0);
            match self.push_lantern(&dev, &frame, &params, cursor.step_index).await {
                Ok(()) => self.lantern_fail_streak = 0,
                Err(e) => {
                    self.lantern_fail_streak += 1;
                    tracing::debug!("led show frame failed: {e}");
                    if self.lantern_fail_streak >= 8 || self.lantern_step != Some(cursor.step_index) {
                        self.finish_show(&dev, false).await;
                        self.activity("error", format!("LED show stopped: {e}"));
                        return;
                    }
                }
            }
            self.lantern_due = (sampled + Duration::from_millis(hold_ms)).max(Instant::now() + Duration::from_millis(10));
            return;
        }

        let Some(kind) = self.lantern.kind else {
            self.lantern_active = false;
            return;
        };
        if self.native_mood && self.lantern_step.is_some() {
            self.lantern_due = Instant::now() + Duration::from_millis(7_200_000 - now.saturating_sub(self.lantern_started_ms));
            return;
        }
        let t = now.saturating_sub(self.lantern_started_ms);
        let frame = Self::resolve_frame(kind, self.lantern.color, t, &self.active_params);
        match self.push_lantern(&dev, &frame, &self.active_params.clone(), 0).await {
            Ok(()) => self.lantern_fail_streak = 0,
            Err(e) => {
                self.lantern_fail_streak += 1;
                tracing::debug!("lantern frame failed: {e}");
                if self.lantern_fail_streak >= 8 {
                    let _ = self.op_lantern_stop().await;
                    self.activity("error", "Lantern effect stopped: device stopped accepting frames");
                    return;
                }
            }
        }
        let interval = if self.lantern_fail_streak > 0 { 250 } else { frame.hold_ms };
        self.lantern_due = (sampled + Duration::from_millis(interval)).max(Instant::now() + Duration::from_millis(10));
    }

    // ---------------------------------------------------------------- polling & session recording

    async fn read_live(&mut self, dev: &PuffcoDevice, commands_waiting: &impl Fn() -> bool) -> Result<(), CoreError> {
        let prev = self.live.clone();
        let batch_start = Instant::now();
        let ((temperature, temp_received_at, temp_received_unix_ms), state) = tokio::join!(biased;
            async { (dev.read_f("user_temp").await, Instant::now(), now_ms()) },
            dev.read_state()
        );
        let (temp_f, state) = (temperature?, state?);
        // Unknown state is not a successful mandatory observation, even
        // while idle. Preserve the last accepted sample and the bounded loss
        // policy rather than keeping a connected-looking but unusable link
        // alive indefinitely. Known Sleep and Off remain valid observations.
        // Active/pending sessions still take the existing thermal Stop path.
        if !temp_f.is_finite() || state == OpState::Unknown {
            return Err(CoreError::Protocol("mandatory thermal/state observation unverified".into()));
        }
        let display_state = if self.connection.status == ConnStatus::Connected {
            let current = *self.temp_display_tx.borrow();
            if let Some(next) = current.accept(temp_f, state, temp_received_at) {
                self.temp_display_tx.send_replace(next);
                next
            } else { current }
        } else { *self.temp_display_tx.borrow() };
        let (command, raw) = if dev.client.can_group_reads() {
            tokio::join!(biased; dev.read_f("heater_cmd"), dev.read_heater_raw_temperature())
        } else {
            (dev.read_f("heater_cmd").await, dev.read_heater_raw_temperature().await)
        };
        let heater_cmd_read = command.ok().filter(|v| v.is_finite());
        let heater_cmd = heater_cmd_read.unwrap_or(prev.heater_cmd_f);
        let (heater_raw, heater_raw_status) = match raw {
            Ok(Some(value)) => (Some(value), HeaterRawStatus::Measured),
            Ok(None) => (None, HeaterRawStatus::Unavailable),
            Err(error) => {
                tracing::debug!("secondary heater temperature read failed: {error}");
                (None, HeaterRawStatus::ReadFailed)
            }
        };
        let steady_idle = state == OpState::Idle && prev.state == OpState::Idle
            && prev.updated_ms != 0 && !prev.heating && !prev.stale
            && self.curve_run.is_none() && self.rec.is_none() && self.pending_start.is_none();
        let defer = || steady_idle && commands_waiting();
        // While heating these independent, read-only session fields already
        // have to complete before the next authoritative snapshot. Pair them
        // to overlap response latency on a negotiated Lorax read window. The
        // client retains FIFO write barriers and falls back to one in flight
        // if grouping fails. Keep the idle path serial so queued commands can
        // still bypass each optional read at the original safe boundary.
        let (heater_power, session_target, elapsed, total) = if state.is_heating()
            && dev.client.can_group_reads() {
            Self::read_active_session_fields(dev, &prev, heater_cmd_read).await
        } else {
            let heater_power = if defer() { prev.heater_power } else { dev.read_f("heater_power").await.ok().filter(|v| v.is_finite()).unwrap_or(0.0) };
            let session_target = if dev.family == Family::Proxy {
                // Do not substitute the separate temporary-profile target for a
                // selected flash session, or mark a stale command as verified.
                heater_cmd_read.unwrap_or(0.0)
            } else if defer() {
                prev.session_target_f
            } else {
                dev.read_f("session_target").await.unwrap_or(prev.session_target_f)
            };
            let elapsed = if defer() { prev.elapsed_s } else { dev.read_f("elapsed").await.unwrap_or(prev.elapsed_s) };
            let total = if defer() { prev.total_s } else { dev.read_f("total_time").await.unwrap_or(prev.total_s) };
            (heater_power, session_target, elapsed, total)
        };
        let lantern_cmd = if defer() { None } else { dev.read_value("lantern_cmd").await.ok().and_then(|v| v.as_i64()) };
        let lantern_on = match lantern_cmd {
            Some(v) => v != 0 || self.lantern_active,
            None => prev.lantern_on || self.lantern_active,
        };
        let diagnostics_due = prev.updated_ms == 0 || now_ms().saturating_sub(self.last_diag_ms) >= 10_000;
        let mut diagnostics = prev.clone();
        // The mandatory state/temperature and session fields have completed.
        // Initial diagnostic read is always required; after that, a pending
        // Start observation or queued action takes priority over this optional
        // batch. Do not advance last_diag_ms on deferral.
        if diagnostics_due && (!state.is_heating() || prev.updated_ms == 0)
            && (prev.updated_ms == 0 || (self.pending_start.is_none() && !commands_waiting())) {
            if let Some(next) = Self::read_diagnostics(dev, &prev, &|| prev.updated_ms != 0 && commands_waiting()).await {
                diagnostics = next;
                self.last_diag_ms = now_ms();
            }
        }
        // Device-side button cycles must be observed, not inferred from the
        // last desktop click. Never add this optional read to heating polls.
        if self.rec.is_none() && self.curve_run.is_none()
            && self.pending_start.is_none()
            && slot_observation_due(state, prev.state, self.last_slot_observation_at, Instant::now())
        {
            self.active_slot = self.read_active_slot(dev).await;
            self.last_slot_observation_at = Some(Instant::now());
        }
        let heating = state.is_heating();
        // A timed start may be acknowledged while the first poll still
        // reports idle. Retain its accepted duration only for the matching
        // pending profile request, or for a continuously observed hot session
        // after that hint has been consumed. A different hint cannot inherit it.
        let matching_timed_hint = self.pending_start.as_ref().is_some_and(|hint| {
            hint.curve.is_none() && self.timed_plan_s == Some(hint.planned_s)
                && self.active_slot == Some(hint.slot)
                && self.profiles.get(hint.slot as usize).is_some_and(|p| p.name == hint.profile_name)
        });
        if !matching_timed_hint && !(heating && prev.heating && self.pending_start.is_none()) {
            self.timed_plan_s = None;
        }
        let active_profile_temp = self
            .active_slot
            .and_then(|s| self.profiles.get(s as usize))
            .map(|p| p.temp_f)
            .unwrap_or(0.0);
        let planned = self
            .rec
            .as_ref()
            .map(|r| r.planned_s)
            .or_else(|| self.curve_run.as_ref().map(|r| r.info.duration_s))
            .or_else(|| self.pending_start.as_ref().map(|h| h.planned_s))
            .or(self.timed_plan_s)
            .or_else(|| self.active_slot.and_then(|s| self.profiles.get(s as usize)).map(|p| p.duration_s))
            .unwrap_or(0.0);
        let device_target = if heating && dev.family == Family::Proxy {
            session_target
        } else if heating {
            if session_target > 1.0 {
                session_target
            } else if heater_cmd > 1.0 {
                heater_cmd
            } else {
                active_profile_temp
            }
        } else {
            active_profile_temp
        };
        let target_f = match &self.curve_run {
            // Keep reporting the last setpoint while stopping so the recorded trace does not
            // suddenly show the user's cached profile temperature as the target.
            Some(run) if matches!(run.info.phase, CurvePhase::Running | CurvePhase::Stopping) => run.info.setpoint_f,
            Some(run) if run.info.phase == CurvePhase::Preheat => run.initial_temp_f,
            _ => device_target,
        };
        // Only commit an accepted sample after the mandatory reads succeed.
        // Missing/failed polls therefore remain visible in the next gap.
        let temp_cadence = temp_cadence_observation(
            self.last_temp_sample_at,
            batch_start,
            temp_received_at,
            Instant::now(),
            temp_received_unix_ms,
        );
        self.last_temp_sample_at = Some(temp_received_at);
        self.live = LiveTelemetry {
            temp_f,
            target_f,
            heater_cmd_f: heater_cmd,
            heater_raw_f: heater_raw,
            heater_raw_status,
            heater_power,
            state,
            elapsed_s: elapsed,
            total_s: total,
            planned_s: planned,
            remaining_s: if heating { (planned - elapsed).max(0.0) } else { 0.0 },
            session_target_f: session_target,
            heating,
            lantern_on,
            updated_ms: now_ms(),
            stale: false,
            temp_cadence: Some(temp_cadence),
            temp_display_epoch: display_state.epoch(),
            temp_display_sequence: display_state.sequence(),
            ..diagnostics
        };
        Ok(())
    }

    async fn read_active_session_fields(dev: &PuffcoDevice, prev: &LiveTelemetry, heater_cmd_read: Option<f64>) -> (f64, f64, f64, f64) {
        let (power, target) = tokio::join!(biased;
            dev.read_f("heater_power"),
            async {
                if dev.family == Family::Proxy {
                    // Proxy's target is the separately observed heater command,
                    // not Peak's session_target or a temporary flash field.
                    Ok(heater_cmd_read.unwrap_or(0.0))
                } else {
                    dev.read_f("session_target").await
                }
            },
        );
        // If the first pair revealed a single-command peer or a grouped read
        // failure, do not queue another pair behind the fallback client.
        let (elapsed, total) = if dev.client.can_group_reads() {
            tokio::join!(biased; dev.read_f("elapsed"), dev.read_f("total_time"))
        } else {
            (dev.read_f("elapsed").await, dev.read_f("total_time").await)
        };
        (
            power.ok().filter(|v| v.is_finite()).unwrap_or(0.0),
            target.unwrap_or(prev.session_target_f),
            elapsed.unwrap_or(prev.elapsed_s),
            total.unwrap_or(prev.total_s),
        )
    }

    async fn read_diagnostics(dev: &PuffcoDevice, prev: &LiveTelemetry, defer: &impl Fn() -> bool) -> Option<LiveTelemetry> {
        let battery = dev.read_f("battery").await.unwrap_or(prev.battery_pct);
        if defer() { return None; }
        let charge_state = dev.read_value("charge_state").await.ok().and_then(|v| v.as_i64()).map(|v| v as u8).unwrap_or(prev.charge_state);
        if defer() { return None; }
        let charge_source = dev.read_value("charge_source").await.ok().and_then(|v| v.as_i64()).map(|v| v as u8).unwrap_or(prev.charge_source);
        if defer() { return None; }
        let charge_eta = dev.read_f("charge_eta").await.unwrap_or(prev.charge_eta_min);
        if defer() { return None; }
        let batt_volt = dev.read_f("batt_volt").await.unwrap_or(prev.batt_volt);
        if defer() { return None; }
        let batt_curr = dev.read_f("batt_curr").await.unwrap_or(prev.batt_curr);
        if defer() { return None; }
        let batt_temp = dev.read_f("batt_temp").await.unwrap_or(prev.batt_temp_c);
        if defer() { return None; }
        let batt_cap = dev.read_f("batt_cap").await.unwrap_or(prev.batt_cap);
        if defer() { return None; }
        let lantern_rem = dev.read_f("lantern_rem").await.unwrap_or(prev.lantern_remaining_s);
        if defer() { return None; }
        let lantern_color = dev.read_value("lantern_color").await.ok().and_then(|v| match v {
            Value::B(bytes) => Some(crate::codec::decode_rgb(&bytes)),
            _ => None,
        }).unwrap_or(prev.lantern_color);
        Some(LiveTelemetry {
            battery_pct: battery,
            charge_state,
            charge_source,
            charge_eta_min: charge_eta,
            batt_volt,
            batt_curr,
            batt_temp_c: batt_temp,
            batt_cap,
            lantern_remaining_s: lantern_rem,
            lantern_color,
            ..prev.clone()
        })
    }

    async fn slow_refresh(&mut self, dev: &PuffcoDevice) {
        self.refresh_idle_info(dev, &|| false).await;
    }

    async fn refresh_idle_info(&mut self, dev: &PuffcoDevice, defer: &impl Fn() -> bool) {
        let Some(mut info) = self.device_info.clone() else { return };
        if defer() { return; }
        if let Ok(v) = dev.read_f("dabs_total").await {
            info.dabs_total = v.max(0.0) as u32;
        }
        if info.dabs_total == 0 {
            info.dabs_total = info.odom_cycles;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("dabs_per_day").await {
            info.dabs_per_day = v;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("dabs_remaining").await {
            info.dabs_remaining = v.max(0.0) as u32;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("odom_cycles").await {
            info.odom_cycles = v.max(0.0) as u32;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("odom_time").await {
            info.odom_time_s = v;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("trip_cycles").await {
            info.trip_cycles = v.max(0.0) as u32;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("uptime").await {
            info.uptime_s = v;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("birthday").await {
            info.birthday = v.max(0.0) as u32;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("max_soc").await {
            info.max_soc = v.clamp(0.0, 255.0) as u8;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("low_batt_warn").await {
            info.low_batt_warn = v.clamp(0.0, 255.0) as u8;
        }
        if defer() { return; }
        if let Ok(bytes) = dev.read_bytes("brightness").await {
            match dev.family {
                Family::Peak => {
                    if let Some(b) = bytes.first() {
                        info.brightness = *b;
                    }
                }
                Family::Proxy => {
                    if let Some(level) = crate::codec::decode_proxy_brightness(&bytes) {
                        info.brightness = level;
                    }
                }
            }
        }
        if defer() { return; }
        if let Some(v) = dev.read_value("stealth").await.ok().and_then(|v| v.as_i64()) {
            info.stealth = v != 0;
        }
        if defer() { return; }
        if let Ok(v) = dev.read_f("ready_slot").await {
            let s = v.round() as i64;
            info.ready_mode = if (0..SLOT_COUNT as i64).contains(&s) { Some(s as u8) } else { None };
        }
        if defer() { return; }
        if let Ok(name) = dev.read_str("device_name").await {
            if !name.trim().is_empty() {
                info.device_name = name.trim().to_string();
                info.name = info.device_name.clone();
            }
        }
        if defer() { return; }
        if let Ok(ch) = dev.read_chamber_type().await {
            info.chamber = ch;
        }
        self.device_info = Some(info);
        self.last_slow_ms = now_ms();
    }

    async fn request_thermal_stop(&mut self, dev: &PuffcoDevice, reason: &str, now: u64) {
        let announce = self.emergency_tripped_ms == 0
            || now.saturating_sub(self.emergency_tripped_ms) > 5000;
        if announce {
            self.emergency_tripped_ms = now;
            self.activity("error", format!("EMERGENCY CUTOFF: {reason}; stop requested"));
        }
        // Keep sending Stop while unsafe telemetry persists. A command receipt
        // is not proof that the heater has stopped; wait for observed state.
        if let Err(error) = dev.stop_session().await {
            if announce {
                self.activity("error", format!("EMERGENCY CUTOFF: Stop failed ({error}); check device immediately."));
            }
        }
        if let Some(run) = self.curve_run.as_mut() {
            run.stop_requested = true;
            if !run.aborted && matches!(run.info.phase, CurvePhase::Preheat | CurvePhase::Running) {
                run.aborted = true;
                run.info.message = format!("EMERGENCY CUTOFF: {reason}");
            }
        }
    }

    async fn poll_tick(&mut self, commands_waiting: &impl Fn() -> bool) {
        let Some(dev) = self.dev.clone() else { return };
        let poll_start = Instant::now();
        match self.read_live(&dev, commands_waiting).await {
            Ok(()) => {
                let now = now_ms();
                self.poll_fails = 0;
                self.poll_fail_since = None;
                self.last_ok_ms = now;
                if self.live.heating { self.intentional_sleep = false; }
                self.live.updated_ms = now;
                self.live.stale = false;

                // The primary chamber temperature is mandatory. A valid
                // secondary also participates; only Toad's documented explicit
                // unavailable sentinel is optional. Failed reads are not zero.
                if self.settings.emergency_cutoff && (self.live.heating || self.pending_start.is_some()) {
                    if let Err(error) = control_thermal(
                        &self.settings, dev.family, self.live.temp_f,
                        self.live.heater_raw_f, self.live.heater_raw_status, false,
                    ) {
                        self.request_thermal_stop(&dev, &friendly_error(&error), now).await;
                    }
                } else if !self.live.heating && self.emergency_tripped_ms != 0 && now.saturating_sub(self.emergency_tripped_ms) > 1000 {
                    self.emergency_tripped_ms = 0;
                }

                self.observe_session(now).await;
                if self.curve_run.is_some() {
                    self.tick_curve(now).await;
                }
                self.led_session_tick().await;
                // Keep the "will be restored once idle" promise: retry a pending slot 4 backup
                // while the device is idle, at most once every 5 seconds.
                if !self.live.heating && self.curve_run.is_none() && now.saturating_sub(self.vault_retry_ms) >= 5_000 {
                    let pending = self.with_store(|s| s.data.curve_vault.is_some());
                    if pending {
                        self.vault_retry_ms = now;
                        if let Err(e) = self.recover_pending_vault(&dev).await {
                            tracing::warn!("pending curve vault restore failed: {e}");
                        }
                    }
                }
                let slow_due = now.saturating_sub(self.last_slow_ms) >= SLOW_REFRESH_MS;
                // Safety, session/governor, lighting-session and persisted
                // vault recovery above are not deferred by user traffic.
                // Only the optional periodic device-info refresh may yield.
                // Keep it due while awaiting the first verified hot sample.
                if slow_due && !self.live.heating && self.curve_run.is_none()
                    && self.pending_start.is_none() && !commands_waiting() {
                    self.refresh_idle_info(&dev, commands_waiting).await;
                }
                if let Some(cadence) = self.live.temp_cadence.as_mut() {
                    cadence.poll_cycle_ms = Some(host_duration_ms(Instant::now(), poll_start));
                }
            }
            Err(e) => {
                self.poll_fails += 1;
                tracing::debug!("poll failed ({}): {e}", self.poll_fails);
                let now = now_ms();
                let fail_since = *self.poll_fail_since.get_or_insert_with(Instant::now);
                self.live.stale = true;
                self.live.heater_raw_f = None;
                self.live.heater_raw_status = HeaterRawStatus::ReadFailed;
                if self.settings.emergency_cutoff && (self.live.heating || self.live.state.is_heating()
                    || self.pending_start.is_some() || self.rec.is_some() || self.curve_run.is_some())
                {
                    self.request_thermal_stop(&dev, "fresh primary thermal/state telemetry could not be verified", now).await;
                }
                let grace = self.poll_failure_grace_ms();
                let retired_idle = self.retired_idle_client(dev.client.is_dead(), now);
                if retired_idle || poll_link_lost(self.poll_fails, Some(fail_since), Instant::now(), grace) {
                    let reason = if retired_idle {
                        format!("Connection lost (transport retired): {}", friendly_error(&e))
                    } else { format!("Connection lost: {}", friendly_error(&e)) };
                    self.activity("error", reason.clone());
                    let lost = self.connection.device_id.clone().filter(|_| !self.intentional_sleep);
                    self.drop_device(ConnStatus::Error, reason).await;
                    if let Some(id) = lost {
                        self.retry_link(id, 2).await;
                    }
                    self.publish();
                    return;
                }
                // A failed mandatory sample stays stale until a successful poll.
            }
        }
        self.publish();
    }

    async fn observe_session(&mut self, now: u64) {
        let heating = self.live.heating;
        // This is an observation of a completed poll, not an acknowledgement
        // that a start request executed. Consume the hint on verified heating
        // regardless of the optional session recording setting.
        let fresh = !self.live.stale && control_fresh(self.live.updated_ms, now);
        let hint = if fresh && heating && self.live.state.is_heating() {
            let pending = self.pending_start.take();
            let had_pending = pending.is_some();
            let hint = pending.filter(|h| {
                now.checked_sub(h.at_ms).is_some_and(|age| age < START_HINT_MAX_MS)
            });
            // A late heating observation outside the existing hint window
            // does not establish that the old timed request owns this session.
            if had_pending && hint.is_none() {
                self.timed_plan_s = None;
            }
            hint
        } else {
            if fresh && !heating && matches!(self.live.state, OpState::Idle | OpState::TempSelect)
                && self.curve_run.is_none() && self.rec.is_none()
                && self.pending_start.as_ref().is_some_and(|h| {
                    self.live.updated_ms >= h.at_ms
                        && now.checked_sub(h.at_ms).is_some_and(|age| age >= START_HINT_MAX_MS)
                })
            {
                self.pending_start = None;
                if self.timed_plan_s.take().is_some() {
                    self.live.planned_s = self.active_slot
                        .and_then(|slot| self.profiles.get(slot as usize))
                        .map_or(0.0, |profile| profile.duration_s);
                }
                self.activity("error", "Session start was not observed within the request window; the device now reports idle. Review before retrying.");
            }
            None
        };
        if heating {
            if self.rec.is_none() && self.settings.auto_record {
                let slot = hint.as_ref().map(|h| h.slot).or(self.active_slot).unwrap_or(0);
                let profile = self.profiles.get(slot as usize).cloned().unwrap_or_else(|| Profile::default_slot(slot));
                let (kind, profile_slot, profile_name, curve_id, curve_name, planned, label, target) = if let Some(h) = hint {
                    if let Some((cid, cname, cdur)) = h.curve {
                        (SessionKind::Curve, Some(h.slot), h.profile_name.clone(), Some(cid), Some(cname.clone()), cdur, cname, self.live.target_f)
                    } else {
                        (SessionKind::Profile, Some(h.slot), h.profile_name.clone(), None, None, h.planned_s, h.profile_name.clone(), self.live.target_f)
                    }
                } else if let Some(run) = &self.curve_run {
                    let c = &run.curve;
                    (SessionKind::Curve, Some(CURVE_SLOT), c.name.clone(), Some(c.id.clone()), Some(c.name.clone()), run.info.duration_s, c.name.clone(), self.live.target_f)
                } else {
                    (SessionKind::Profile, self.active_slot, profile.name.clone(), None, None, profile.duration_s, profile.name.clone(), self.live.target_f)
                };
                let planned = if planned > 1.0 { planned } else { 45.0 };
                let target = if target > 1.0 { target } else { profile.temp_f };
                self.rec = Some(Recording {
                    battery_start: observed_battery(&self.live),
                    power: Vec::new(),
                    started_at: now_rfc3339(),
                    started_ms: now,
                    kind,
                    profile_slot,
                    profile_name,
                    curve_id,
                    curve_name,
                    planned_s: planned,
                    target_temp_f: target,
                    trace: Vec::new(),
                    active_s: None,
                    last_sample_ms: 0,
                    label,
                });
            }
            if let Some(rec) = self.rec.as_mut() {
                if self.live.charging() { rec.battery_start = None; }
                if fresh && self.live.state == OpState::Active && self.live.elapsed_s.is_finite() && self.live.elapsed_s >= 0. {
                    rec.active_s = Some(rec.active_s.map_or(self.live.elapsed_s, |previous| previous.max(self.live.elapsed_s)));
                }
                if fresh && now.saturating_sub(rec.last_sample_ms) >= TRACE_MIN_DT_MS {
                    let t = now.saturating_sub(rec.started_ms) as f64 / 1000.0;
                    let target = self.live.target_f.max(1.0);
                    let actual = self.live.temp_f;
                    if actual.is_finite() && target.is_finite() {
                        let last_t = rec.trace.last().map(|p| p.t).unwrap_or(-1.0);
                        if t > last_t + 0.05 {
                            rec.power.push((self.live.state == OpState::Active && self.live.heater_power > 0.).then_some(self.live.heater_power));
                            rec.trace.push(TracePoint { t, target_f: target, actual_f: actual });
                        }
                    }
                    rec.last_sample_ms = now;
                }
            }
        } else if self.rec.is_some() {
            self.finalize_recording();
        }
    }

    fn finalize_recording(&mut self) {
        let Some(rec) = self.rec.take() else { return };
        if rec.trace.len() < 3 || rec.active_s.is_none() {
            self.activity("session", format!("'{}' cancelled before heat-up - not scored", rec.label));
            return;
        }
        let mut record = SessionRecord::new(uuid::Uuid::new_v4().to_string(), rec.started_at.clone(), now_rfc3339());
        if let Some(info) = &self.device_info {
            record.device_name = info.name.clone();
            record.device_serial = info.serial.clone();
            record.family = info.family;
            record.chamber = Some(info.chamber);
            record.battery_start = rec.battery_start;
            record.battery_end = observed_battery(&self.live);
        }
        record.kind = rec.kind;
        record.profile_slot = rec.profile_slot;
        record.profile_name = rec.profile_name.clone();
        record.curve_id = rec.curve_id.clone();
        record.curve_name = rec.curve_name.clone();
        record.planned_duration_s = rec.planned_s.max(1.0);
        record.target_temp_f = rec.target_temp_f;
        record.trace = rec.trace;
        record.heater_power = rec.power;
        record.finalize_with_elapsed(rec.active_s);
        let title = record.display_title();
        let grade = record.grade().to_string();
        let total = record.total();
        let xp = record.xp();
        self.with_store(|s| {
            s.data.push_session(record.clone());
            s.mark_dirty();
        });
        self.last_result = Some(record);
        let fresh = self.refresh_unlocks();
        if grade == "-" {
            self.activity("session", format!("'{title}' saved · Unranked"));
        } else {
            self.activity("session", format!("'{title}' scored {grade} · {total:.1} pts (+{xp} XP){}", if fresh.is_empty() { String::new() } else { format!(" · {} achievement(s)", fresh.len()) }));
        }
        self.evaluate_daily(chrono::Local::now());
    }
}

fn curve_vault_owner(dev: &PuffcoDevice, simulator: Option<bool>) -> Result<crate::store::CurveVaultOwner, CoreError> {
    if dev.identity.serial.trim().is_empty() || dev.identity.family != dev.family {
        return Err(CoreError::Invalid("Curve backup device ownership could not be verified".into()));
    }
    Ok(crate::store::CurveVaultOwner {
        serial: dev.identity.serial.clone(),
        family: dev.family,
        simulator: simulator.ok_or_else(|| CoreError::Invalid("Curve backup device kind unavailable".into()))?,
    })
}

fn curve_scratch_bytes(family: Family, originals: &[(String, Vec<u8>)], temp_f: f64, duration_s: f64)
    -> Result<Vec<(String, Vec<u8>)>, CoreError> {
    let scratch_color = Rgb { r: 255, g: 107, b: 44, anim: crate::codec::ANIM_CIRCLING };
    let encode_number = |leaf: &str, value| {
        let kind = crate::fields::profile_kind(leaf, family)
            .ok_or_else(|| CoreError::Invalid(format!("Unknown scratch leaf {leaf}")))?;
        crate::codec::encode(kind, family, &Value::F(value))
    };
    originals.iter().map(|(leaf, raw)| {
        let planned = match leaf.as_str() {
            "name" => b"Dewpoint Curve".to_vec(),
            "temp" => encode_number(leaf, temp_f)?,
            "time" => encode_number(leaf, duration_s)?,
            "colr" if family != Family::Proxy => encode_rgb_for(family, &scratch_color),
            "btmp" if family != Family::Proxy => encode_number(leaf, 10.0)?,
            "btim" if family != Family::Proxy => encode_number(leaf, 15.0)?,
            "intn" if family != Family::Proxy => encode_number(leaf, 0.5)?,
            _ => raw.clone(),
        };
        Ok((leaf.clone(), planned))
    }).collect()
}

fn complete_vault_leaves(leaves: &[(String, Vec<u8>)]) -> bool {
    leaves.len() == CURVE_VAULT_LEAVES.len() && !CURVE_VAULT_LEAVES.iter().any(|leaf| {
        let mut entries = leaves.iter().filter(|(name, _)| name.as_str() == *leaf);
        entries.next().is_none_or(|(_, raw)| match *leaf {
            "name" => raw.is_empty() || raw.len() > 120 || std::str::from_utf8(raw).is_err(),
            "colr" => raw.is_empty() || raw.len() > 4096,
            _ => raw.len() != 4,
        }) || entries.next().is_some()
    })
}

fn validate_vault_shape(backup: &VaultBackup) -> Result<(), CoreError> {
    if backup.slot != CURVE_SLOT || backup.original_slot as usize >= SLOT_COUNT
        || !complete_vault_leaves(&backup.leaves)
        || backup.expected_scratch.as_ref().is_some_and(|leaves| !complete_vault_leaves(leaves))
    {
        return Err(CoreError::Invalid("Curve backup is incomplete or invalid; retained without writing".into()));
    }
    Ok(())
}

async fn vault_require_idle(dev: &PuffcoDevice) -> Result<(), CoreError> {
    if !matches!(dev.read_state().await?, OpState::Idle | OpState::TempSelect) {
        return Err(CoreError::Invalid("Curve backup awaits a verified idle device".into()));
    }
    Ok(())
}

async fn vault_active_slot(dev: &PuffcoDevice, backup: &VaultBackup) -> Result<u8, CoreError> {
    vault_require_idle(dev).await?;
    let slot = dev.read_f("active_slot").await?;
    if slot == f64::from(backup.original_slot) { return Ok(backup.original_slot); }
    if backup.expected_scratch.is_some() && slot == f64::from(backup.slot) { return Ok(backup.slot); }
    Err(CoreError::Invalid("Active slot changed or recovery ownership is unknown; retained without writing".into()))
}

fn matches_vault_leaf(backup: &VaultBackup, leaf: &str, original: &[u8], observed: &[u8]) -> bool {
    observed == original || backup.expected_scratch.as_ref().is_some_and(|leaves| {
        leaves.iter().any(|(name, scratch)| name == leaf && scratch == observed)
    })
}

async fn restore_vault(dev: &PuffcoDevice, backup: &VaultBackup, original_slot: u8, simulator: Option<bool>) -> Result<(), CoreError> {
    let owner = curve_vault_owner(dev, simulator)?;
    if backup.owner.as_ref() != Some(&owner) || original_slot != backup.original_slot {
        return Err(CoreError::Invalid("Curve backup ownership differs or is unknown; retained without writing".into()));
    }
    validate_vault_shape(backup)?;
    // Official Toad API1 profile color uses a numeric-key LED3 projector.
    // A stale compact V2 backup cannot be written to that wire format. Check
    // this before the first persistent leaf write so a failed color restore
    // cannot partially overwrite the original name, setpoint or duration.
    // If bytes already match, this leaf needs no write; unknown native data
    // remains eligible for exact original-byte recovery.
    if dev.family == Family::Proxy && dev.identity.fw_api >> 16 == Family::Proxy.series() {
        if let Some((leaf, raw)) = backup.leaves.iter().find(|(leaf, raw)|
            leaf == "colr" && crate::codec::is_compact_lantern_color(raw))
        {
            vault_require_idle(dev).await?;
            if dev.read_scoped_backup_leaf(backup.slot, leaf).await? != *raw {
                return Err(CoreError::Unsupported("Curve backup contains obsolete compact Proxy lighting; entire vault retained without writing".into()));
            }
        }
    }
    // Compare the whole slot before the first write so independent edits are
    // not partially overwritten. A partially restored journal can contain a
    // mix of exact original and exact attempted scratch bytes, never guesses.
    vault_active_slot(dev, backup).await?;
    for (leaf, raw) in &backup.leaves {
        vault_require_idle(dev).await?;
        let observed = dev.read_scoped_backup_leaf(backup.slot, leaf).await?;
        if !matches_vault_leaf(backup, leaf, raw, &observed) {
            return Err(CoreError::Invalid("Scratch profile was edited or exact recovery evidence is missing; backup retained without writing".into()));
        }
    }
    // Recheck both active slot and the target leaf immediately before writes.
    // Firmware provides no atomic compare-and-swap; any observed conflict
    // retains the journal, including interruption after earlier writes.
    for (leaf, raw) in &backup.leaves {
        vault_active_slot(dev, backup).await?;
        let observed = dev.read_scoped_backup_leaf(backup.slot, leaf).await?;
        if !matches_vault_leaf(backup, leaf, raw, &observed) {
            return Err(CoreError::Invalid("Scratch profile changed during recovery; backup retained".into()));
        }
        if observed != *raw {
            vault_require_idle(dev).await?;
            dev.write_leaf_raw(backup.slot, leaf, raw).await?;
        }
    }
    for (leaf, raw) in &backup.leaves {
        vault_require_idle(dev).await?;
        if dev.read_scoped_backup_leaf(backup.slot, leaf).await? != *raw {
            return Err(CoreError::Protocol("Curve backup byte readback mismatch".into()));
        }
    }
    if vault_active_slot(dev, backup).await? != original_slot {
        dev.select_slot(original_slot).await?;
    }
    if dev.read_f("active_slot").await? != f64::from(original_slot) {
        return Err(CoreError::Protocol("Restored active flash slot was not confirmed".into()));
    }
    vault_require_idle(dev).await?;
    Ok(())
}

#[cfg(test)]
mod physical_control_scope_tests {
    use super::*;
    const NOW:u64=20_000;

    struct IgnoreVaultWrite {
        inner: Arc<dyn crate::link::Link>,
        reject: std::sync::atomic::AtomicBool,
        reply: StdMutex<Option<Vec<u8>>>,
    }

    #[async_trait::async_trait]
    impl crate::link::Link for IgnoreVaultWrite {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            if self.reject.load(std::sync::atomic::Ordering::SeqCst)
                && packet.get(2) == Some(&crate::protocol::OP_WRITE_SHORT)
                && packet.windows(b"/u/app/hc/3/time".len()).any(|w| w == b"/u/app/hc/3/time")
            {
                // Firmware acknowledges but does not apply the duration write.
                *self.reply.lock().unwrap() = Some(vec![packet[0], packet[1], 0]);
                return Ok(());
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> {
            if let Some(reply) = self.reply.lock().unwrap().take() { return Ok(reply); }
            self.inner.recv().await
        }
    }

    async fn synthetic_vault(dev: &PuffcoDevice) -> VaultBackup {
        let mut leaves = Vec::new();
        for leaf in CURVE_VAULT_LEAVES {
            leaves.push((leaf.to_string(), dev.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap()));
        }
        VaultBackup {
            owner: Some(curve_vault_owner(dev, Some(true)).unwrap()), curve_id: "fixture".into(),
            slot: CURVE_SLOT, original_slot: 0, expected_scratch: Some(leaves.clone()), leaves, created_at: "fixture-vault".into(),
        }
    }

    #[tokio::test]
    async fn vault_restore_denies_legacy_different_device_and_nonidle() {
        let dev = PuffcoDevice::open(virtual_link(Family::Peak, "vault synthetic")).await.unwrap();
        let backup = synthetic_vault(&dev).await;
        dev.write_leaf_raw(CURVE_SLOT, "name", b"changed").await.unwrap();
        let mut legacy = backup.clone();
        legacy.owner = None;
        assert!(restore_vault(&dev, &legacy, 0, Some(true)).await.is_err());
        let mut foreign = backup.clone();
        foreign.owner.as_mut().unwrap().serial.push('x');
        assert!(restore_vault(&dev, &foreign, 0, Some(true)).await.is_err());
        assert!(restore_vault(&dev, &backup, 0, Some(false)).await.is_err());
        dev.sleep().await.unwrap();  // synthetic non-idle, no physical heating
        assert!(restore_vault(&dev, &backup, 0, Some(true)).await.is_err());
        assert_eq!(dev.read_scoped_backup_leaf(CURVE_SLOT, "name").await.unwrap(), b"changed");
    }

    #[tokio::test]
    async fn vault_restore_rejects_independent_edit_or_legacy_before_any_write() {
        let dev = PuffcoDevice::open(virtual_link(Family::Peak, "vault conflict fixture")).await.unwrap();
        let mut backup = synthetic_vault(&dev).await;
        dev.write_leaf_raw(CURVE_SLOT, "name", b"Dewpoint Curve").await.unwrap();
        dev.write_leaf_f(CURVE_SLOT, "time", 37.0).await.unwrap();
        backup.expected_scratch = Some(synthetic_vault(&dev).await.leaves);
        dev.select_slot(CURVE_SLOT).await.unwrap();
        // A conflicting duration edit must not restore the earlier name leaf.
        dev.write_leaf_f(CURVE_SLOT, "time", 65.0).await.unwrap();
        let before = synthetic_vault(&dev).await.leaves;
        assert!(restore_vault(&dev, &backup, backup.original_slot, Some(true)).await.is_err());
        assert_eq!(synthetic_vault(&dev).await.leaves, before);
        assert_eq!(dev.read_f("active_slot").await.unwrap(), CURVE_SLOT as f64);
        // Even with exact scratch bytes a changed active slot refuses recovery.
        dev.write_leaf_f(CURVE_SLOT, "time", 37.0).await.unwrap();
        let restored_scratch = synthetic_vault(&dev).await.leaves;
        dev.select_slot(1).await.unwrap();
        assert!(restore_vault(&dev, &backup, backup.original_slot, Some(true)).await.is_err());
        assert_eq!(synthetic_vault(&dev).await.leaves, restored_scratch);
        assert_eq!(dev.read_f("active_slot").await.unwrap(), 1.0);
        // Owner identity alone is not evidence of the temporary write.
        dev.select_slot(backup.original_slot).await.unwrap();
        let mut legacy = backup.clone();
        legacy.expected_scratch = None;
        assert!(restore_vault(&dev, &legacy, legacy.original_slot, Some(true)).await.is_err());
        assert_eq!(synthetic_vault(&dev).await.leaves, restored_scratch);
        assert!(restore_vault(&dev, &backup, backup.original_slot, Some(true)).await.is_ok());
        assert_eq!(synthetic_vault(&dev).await.leaves, backup.leaves);
        // With all originals already present a legacy journal is safe to clear
        // without issuing any writes or selecting a different slot.
        assert!(restore_vault(&dev, &legacy, legacy.original_slot, Some(true)).await.is_ok());
    }

    #[tokio::test]
    async fn proxy_vault_incompatible_compact_retained_before_any_persistent_write() {
        let dev = PuffcoDevice::open(virtual_link(Family::Proxy, "vault toad synthetic")).await.unwrap();
        let backup = synthetic_vault(&dev).await;
        let mut incompatible = backup.clone();
        incompatible.leaves.iter_mut().find(|(leaf, _)| leaf == "colr").unwrap().1 =
            crate::codec::encode_rgb(&Rgb::steady(23, 44, 65));
        dev.write_leaf_raw(CURVE_SLOT, "name", b"current").await.unwrap();
        dev.write_leaf_f(CURVE_SLOT, "time", 37.0).await.unwrap();
        dev.select_slot(CURVE_SLOT).await.unwrap();
        let current = synthetic_vault(&dev).await;
        let mut backup = backup;
        backup.expected_scratch = Some(current.leaves.clone());
        incompatible.expected_scratch = Some(current.leaves.clone());
        let mut host = start_hint_host();
        host.device_info = Some(DeviceInfo { is_demo: true, ..Default::default() });
        host.with_store(|store| { store.data.curve_vault = Some(incompatible.clone()); });
        assert!(host.recover_pending_vault(&dev).await.is_err());
        assert_eq!(host.with_store(|store| store.data.curve_vault.clone()), Some(incompatible));
        for (leaf, raw) in &current.leaves {
            assert_eq!(dev.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap(), *raw, "{leaf} must be untouched");
        }
        assert_eq!(dev.read_f("active_slot").await.unwrap(), CURVE_SLOT as f64);
        host.with_store(|store| { store.data.curve_vault = Some(backup.clone()); });
        assert!(host.recover_pending_vault(&dev).await.unwrap());
        for (leaf, raw) in &backup.leaves {
            assert_eq!(dev.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap(), *raw);
        }
        assert!(host.with_store(|store| store.data.curve_vault.is_none()));
        assert_eq!(dev.read_f("active_slot").await.unwrap(), 0.0);
    }

    #[tokio::test]
    async fn vault_restore_partial_ack_preserves_backup_until_exact_readback() {
        let link = Arc::new(IgnoreVaultWrite {
            inner: virtual_link(Family::Peak, "vault partial synthetic"),
            reject: std::sync::atomic::AtomicBool::new(false),
            reply: StdMutex::default(),
        });
        let dev = PuffcoDevice::open(link.clone()).await.unwrap();
        let backup = synthetic_vault(&dev).await;
        dev.write_leaf_raw(CURVE_SLOT, "name", b"changed").await.unwrap();
        dev.write_leaf_f(CURVE_SLOT, "time", 37.0).await.unwrap();
        dev.select_slot(CURVE_SLOT).await.unwrap();
        let mut backup = backup;
        backup.expected_scratch = Some(synthetic_vault(&dev).await.leaves);
        let mut host = start_hint_host();
        host.device_info = Some(DeviceInfo { is_demo: true, ..Default::default() });
        host.with_store(|store| { store.data.curve_vault = Some(backup.clone()); });
        link.reject.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(host.recover_pending_vault(&dev).await.is_err());
        assert_eq!(host.with_store(|store| store.data.curve_vault.clone()), Some(backup.clone()));
        assert_eq!(dev.read_f("active_slot").await.unwrap(), CURVE_SLOT as f64);
        link.reject.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(host.recover_pending_vault(&dev).await.unwrap());
        assert!(host.with_store(|store| store.data.curve_vault.is_none()));
        for (leaf, raw) in &backup.leaves {
            assert_eq!(dev.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap(), *raw);
        }
        assert_eq!(dev.read_f("active_slot").await.unwrap(), 0.0);
    }

    fn start_hint_host() -> Host {
        let mut host = Host::new(
            Arc::new(StdMutex::new(Store::load_in_memory())),
            watch::channel(Arc::new(Snapshot::default())).0,
            mpsc::unbounded_channel().0,
        );
        host.settings.auto_record = false;
        host.pending_start = Some(StartHint {
            slot: 0, profile_name: "fixture profile".into(), planned_s: 45.0,
            curve: None, at_ms: NOW,
        });
        host
    }

    #[tokio::test]
    async fn start_hint_consumed_even_when_recording_disabled() {
        let mut host = start_hint_host();
        host.live.updated_ms = NOW + 1;
        host.live.stale = false;
        host.live.state = OpState::Active;
        host.live.heating = true;
        host.observe_session(NOW + 1).await;
        assert!(host.pending_start.is_none());
        assert!(host.rec.is_none());
    }

    #[tokio::test]
    async fn start_hint_only_expires_on_fresh_idle_observation() {
        let mut host = start_hint_host();
        let deadline = NOW + START_HINT_MAX_MS;
        host.live.heating = false;
        host.live.state = OpState::Idle;
        host.live.stale = false;
        host.live.updated_ms = deadline - 1;
        host.observe_session(deadline - 1).await;
        assert!(host.pending_start.is_some());
        host.live.updated_ms = deadline;
        host.live.stale = true;
        host.observe_session(deadline).await;
        assert!(host.pending_start.is_some());
        host.live.stale = false;
        host.live.state = OpState::Unknown;
        host.observe_session(deadline).await;
        assert!(host.pending_start.is_some());
        host.live.state = OpState::Idle;
        host.live.updated_ms = deadline + 1;
        host.observe_session(deadline).await;
        assert!(host.pending_start.is_some());
        host.live.updated_ms = deadline - 4_001;
        host.observe_session(deadline).await;
        assert!(host.pending_start.is_some());
        host.live.updated_ms = deadline;
        host.observe_session(deadline).await;
        assert!(host.pending_start.is_none());
        assert!(host.activity.iter().any(|entry| entry.message.contains("Session start was not observed")));
    }

    #[tokio::test]
    async fn start_hint_preserves_recorded_metadata_when_recording_enabled() {
        let mut host = start_hint_host();
        host.settings.auto_record = true;
        host.live.updated_ms = NOW + 1;
        host.live.stale = false;
        host.live.state = OpState::Active;
        host.live.heating = true;
        host.observe_session(NOW + 1).await;
        assert!(host.pending_start.is_none());
        let record = host.rec.as_ref().expect("recording from synthetic observation");
        assert_eq!(record.profile_name, "fixture profile");
        assert_eq!(record.profile_slot, Some(0));
        assert_eq!(record.planned_s, 45.0);
    }
    fn fixture()->Snapshot{
        let mut s=Snapshot::default();
        s.connection.status=ConnStatus::Connected;
        s.connection.device_id=Some("scope-fixture-id".into());
        s.device=Some(DeviceInfo{serial:"scope-fixture-serial".into(),family:Family::Peak,chamber:ChamberType::Xl,..Default::default()});
        s.active_slot=Some(0);
        s.live.temp_display_epoch=Some(1);
        s.live.updated_ms=NOW;
        s.live.state=OpState::Idle;
        s.live.temp_f=74.0;
        s.live.heater_raw_f=Some(80.0);s.live.heater_raw_status=HeaterRawStatus::Measured;
        s.live.battery_pct=82.0;
        s
    }
    fn idle_scope(s:&Snapshot,profile:Profile)->PhysicalControlScope{
        PhysicalControlScope::new(PhysicalDeviceScope::from_snapshot(s).unwrap(),
            PhysicalControlGuard::Idle{expected_active_slot:s.active_slot,expected_profile:profile},s.live.updated_ms)
    }
    fn observation(s:&Snapshot)->ControlObservation<'_>{
        ControlObservation{active_slot:s.active_slot,profiles:&s.profiles,live:&s.live,settings:&s.settings,
            chamber:s.device.as_ref().map(|d|d.chamber).unwrap_or(ChamberType::Unknown),
            recording:s.session.started_at.as_deref().filter(|_|s.session.active).map(|start|(start,s.active_slot,s.session.curve_run)),
            pending_start:false,curve:s.curve_run.is_some(),scanning:s.scan.scanning}
    }
    fn captured_engine(snapshot: Snapshot) -> Engine {
        Engine { tx: command_channel().0,
            snap_rx: watch::channel(Arc::new(snapshot)).1,
            temp_display_rx: watch::channel(DisplayTemperatureState::default()).1,
            store: Arc::new(StdMutex::new(Store::load_in_memory())) }
    }

    #[tokio::test]
    async fn power_and_optional_device_writes_capture_exact_owner_or_absence() {
        let snapshot = fixture();
        let engine = captured_engine(snapshot.clone());
        for op in [Op::PowerOff, Op::Sleep, Op::Wake, Op::SetReadySlot { slot: Some(0) },
            Op::SetBrightness { value: 100 }, Op::LanternStop, Op::StopLedShow] {
            let (scope, _) = engine.capture_command(op).unwrap();
            let Some(ScopedAdmission::Device(scope)) = scope else { panic!("device scope required") };
            assert!(scope.matches_snapshot(&snapshot));
        }
        let disconnected = captured_engine(Snapshot::default());
        assert!(disconnected.capture_command(Op::PowerOff).is_err());
        let (scope, op) = disconnected.capture_command(Op::StopLedShow).unwrap();
        assert!(matches!(scope, Some(ScopedAdmission::LocalWithoutDevice)));
        let store = Arc::new(StdMutex::new(Store::load_in_memory()));
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(store, snap_tx, mpsc::unbounded_channel().0);
        host.dev = Some(PuffcoDevice::open(virtual_link(Family::Peak, "owner transition fixture")).await.unwrap());
        let (_sender, receiver) = command_channel();
        let (reply, response) = oneshot::channel();
        host.handle_command(Cmd::new(scope, op, Some(reply)), &receiver).await;
        assert!(response.await.unwrap().is_err());
    }

    #[test]
    fn ordinary_producers_capture_safety_scope_and_do_not_invent_profile() {
        let mut s = fixture();
        s.live.updated_ms = now_ms();
        let engine = captured_engine(s.clone());
        let (scope, op) = engine.capture_command(Op::Start { slot: None }).unwrap();
        let Some(ScopedAdmission::Control(scope)) = scope else { panic!("ordinary start must be scoped") };
        assert!(matches!(op, Op::Start { slot: Some(0) }));
        assert!(scope.device_scope().matches_snapshot(&s));
        assert!(check_control_observation(&scope, &op, observation(&s), s.live.updated_ms).is_ok());
        // Request-supplied slot and unknown device state cannot create permission.
        assert!(engine.capture_command(Op::Start { slot: Some(1) }).is_err());
        assert!(engine.capture_command(Op::Start { slot: Some(4) }).is_err());
        assert!(engine.capture_command(Op::Boost).is_err());
        let (captured, _) = engine.capture_command(Op::Stop).unwrap();
        assert!(matches!(captured, Some(ScopedAdmission::Control(_))));
        let mut changed = s.clone();
        changed.active_slot = None;
        assert!(captured_engine(changed.clone()).capture_command(Op::Start { slot: None }).is_err());
        changed.active_slot = Some(0);
        changed.profiles.clear();
        assert!(captured_engine(changed.clone()).capture_command(Op::Start { slot: Some(0) }).is_err());
        for invalid in [0.0, f64::NAN, 101.0, START_MIN_BATTERY_PCT - 0.1] {
            let mut bad = s.clone(); bad.live.battery_pct = invalid;
            assert!(check_control_observation(&scope, &op, observation(&bad), s.live.updated_ms).is_err());
        }
        let mut bad = s.clone(); bad.live.temp_f = 0.0;
        assert!(check_control_observation(&scope, &op, observation(&bad), s.live.updated_ms).is_err());
        let mut bad = s.clone(); bad.live.heater_raw_f = Some(0.0);
        assert!(check_control_observation(&scope, &op, observation(&bad), s.live.updated_ms).is_err());
        assert!(check_control_observation(&scope, &op, observation(&s), s.live.updated_ms + TELEMETRY_STALE_MS + 1).is_err());
        let mut replacement = s.clone(); replacement.live.temp_display_epoch = Some(2);
        assert!(!scope.device_scope().matches_snapshot(&replacement));
        let mut demo = s.clone(); demo.device.as_mut().unwrap().is_demo = true;
        assert!(matches!(captured_engine(demo).capture_command(Op::Start { slot: None }).unwrap().0,
            Some(ScopedAdmission::Simulator { family: Family::Peak, epoch: 1 })));
        assert!(captured_engine(Snapshot::default()).capture_command(Op::Start { slot: None }).is_err());
    }

    #[test]
    fn exact_cutoff_boundary_never_raises_explicit_threshold() {
        let mut settings = crate::store::Settings::default();
        settings.emergency_cutoff = true;
        settings.emergency_cutoff_f = 400.0;
        assert_eq!(control_cutoff(&settings).unwrap(), Some(400.0));
        assert!(control_target(&settings, 399.0, SAFE_TEMP_MIN_F).is_ok());
        assert!(control_target(&settings, 400.0, SAFE_TEMP_MIN_F).is_err());
        assert!(control_target(&settings, 480.0, SAFE_TEMP_MIN_F).is_err());
        for invalid in [399.999, 0.0, 644.001, f64::NAN, f64::INFINITY] {
            settings.emergency_cutoff_f = invalid;
            assert!(control_cutoff(&settings).is_err());
            assert!(control_target(&settings, 480.0, SAFE_TEMP_MIN_F).is_err());
        }
    }

    #[test]
    fn idle_expected_profile_active_slot_fresh_and_thermal_gates(){
        let s=fixture();
        let scope=idle_scope(&s,s.profiles[0].clone());
        let start=Op::Start{slot:Some(0)};
        assert!(check_control_observation(&scope,&start,observation(&s),NOW).is_ok());
        assert!(check_control_observation(&scope,&Op::Start{slot:None},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::Start{slot:Some(1)},observation(&s),NOW).is_err());
        let timed=Op::StartTimed{slot:Some(0),duration_s:120.0};
        assert!(check_control_observation(&scope,&timed,observation(&s),NOW).is_ok());
        assert!(check_control_observation(&scope,&Op::StartTimed{slot:Some(1),duration_s:120.0},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::StartTimed{slot:Some(0),duration_s:14.9},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::StartTimed{slot:Some(0),duration_s:120.1},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::StartTimed{slot:Some(0),duration_s:f64::NAN},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::QuickTemp{temp_f:f64::NAN},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::QuickTemp{temp_f:590.1},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::QuickTemp{temp_f:480.0},observation(&s),NOW).is_err());
        assert!(check_control_observation(&scope,&Op::QuickTemp{temp_f:500.0},observation(&s),NOW).is_ok());
        assert!(check_control_observation(&scope,&start,observation(&s),NOW+4_001).is_err());
        for change in 0..10{
            let mut current=s.clone();
            match change {
                0=>current.active_slot=Some(1),
                1=>current.profiles[0].duration_s+=5.0,
                2=>current.live.battery_pct=0.0,
                3=>current.live.battery_pct=11.9,
                4=>current.device.as_mut().unwrap().chamber=ChamberType::Unknown,
                5=>current.live.temp_f=580.0,
                6=>current.live.stale=true,
                7=>current.live.state=OpState::Unknown,
                8=>current.settings.emergency_cutoff_f=f64::NAN,
                _=>current.scan.scanning=true,
            }
            if change==8{current.settings.emergency_cutoff=true;}
            assert!(check_control_observation(&scope,&start,observation(&current),NOW).is_err(), "change {change}");
        }
        let mut pending=observation(&s);pending.pending_start=true;
        assert!(check_control_observation(&scope,&start,pending,NOW).is_err());
        let choose=idle_scope(&s,s.profiles[1].clone());
        assert!(check_control_observation(&choose,&Op::SelectSlot{slot:1},observation(&s),NOW).is_ok());
        assert!(check_control_observation(&choose,&Op::SelectSlot{slot:2},observation(&s),NOW).is_err());
        let mut duplicate=s.clone();duplicate.profiles.push(duplicate.profiles[1].clone());
        assert!(check_control_observation(&choose,&Op::SelectSlot{slot:1},observation(&duplicate),NOW).is_err());
    }

    #[test]
    fn simulated_observation_of_active_session_checks_exact_guard_and_bounded_delta(){
        // Pure Snapshot fields only; no simulator/physical heater run.
        let mut s=fixture();
        s.live.heating=true;s.live.state=OpState::Active;s.live.target_f=480.0;s.live.total_s=50.0;s.live.elapsed_s=10.0;
        s.session.active=true;s.session.started_at=Some("fixture-session".into());
        let scope=PhysicalControlScope::new(PhysicalDeviceScope::from_snapshot(&s).unwrap(),
            PhysicalControlGuard::ProfileHeating{expected_active_slot:0,expected_profile:s.profiles[0].clone(),expected_session_started_at:"fixture-session".into(),expected_target_f:480.0,expected_total_s:50.0},NOW);
        for op in [Op::Boost,Op::AddTemp{delta_f:10.0},Op::AddTime{delta_s:-10.0}]{
            assert!(check_control_observation(&scope,&op,observation(&s),NOW).is_ok());
        }
        for op in [Op::AddTemp{delta_f:f64::NAN},Op::AddTemp{delta_f:20.0},Op::AddTime{delta_s:60.0},Op::Start{slot:Some(0)},Op::PowerOff]{
            assert!(check_control_observation(&scope,&op,observation(&s),NOW).is_err());
        }
        for change in 0..7{
            let mut current=s.clone();
            match change{
                0=>current.session.started_at=Some("different-session".into()),
                1=>current.live.target_f=495.0,
                2=>current.live.total_s=55.0,
                3=>current.active_slot=Some(1),
                4=>current.session.active=false,
                5=>current.live.heating=false,
                _=>current.profiles[0].boost_temp_f=20.0,
            }
            assert!(check_control_observation(&scope,&Op::Boost,observation(&current),NOW).is_err(),"change {change}");
        }
        let mut wrong_recording=observation(&s);wrong_recording.recording=Some(("fixture-session",Some(1),false));
        assert!(check_control_observation(&scope,&Op::Boost,wrong_recording,NOW).is_err());
        let mut expired=s.clone();expired.live.elapsed_s=45.0;
        assert!(check_control_observation(&scope,&Op::AddTime{delta_s:-10.0},observation(&expired),NOW).is_err());
    }

    #[test]
    fn proxy_hidden_boost_zero_allows_only_idle_slot_selection() {
        let mut s = fixture();
        s.device.as_mut().unwrap().family = Family::Proxy;
        s.active_slot = Some(1);
        s.profiles[0].boost_temp_f = 0.0;
        s.profiles[0].boost_time_s = 0.0;
        let choose = idle_scope(&s, s.profiles[0].clone());
        assert!(check_control_observation(&choose, &Op::SelectSlot { slot: 0 }, observation(&s), NOW).is_ok());
        let mut changed = s.clone();
        changed.profiles[0].duration_s += 1.0;
        assert!(check_control_observation(&choose, &Op::SelectSlot { slot: 0 }, observation(&changed), NOW).is_err());
        s.active_slot = Some(0);
        let start = idle_scope(&s, s.profiles[0].clone());
        assert!(check_control_observation(&start, &Op::Start { slot: Some(0) }, observation(&s), NOW).is_err());
        s.active_slot = Some(1);
        s.device.as_mut().unwrap().family = Family::Peak;
        let choose_peak = idle_scope(&s, s.profiles[0].clone());
        assert!(check_control_observation(&choose_peak, &Op::SelectSlot { slot: 0 }, observation(&s), NOW).is_err());
    }

    #[test]
    fn peak_xl_selection_allowed_without_chamber_but_activation_requires_3dxl() {
        let mut s = fixture();
        s.profiles[0].intensity = crate::fields::PEAK_XL_INTENSITY;
        s.device.as_mut().unwrap().chamber = ChamberType::ThreeD;
        s.active_slot = Some(1);
        let choose = idle_scope(&s,s.profiles[0].clone());
        assert!(check_control_observation(&choose,&Op::SelectSlot { slot: 0 },observation(&s),NOW).is_ok());
        s.active_slot = Some(0);
        let scope = idle_scope(&s,s.profiles[0].clone());
        assert!(check_control_observation(&scope,&Op::Start { slot: Some(0) },observation(&s),NOW).is_err());
        s.device.as_mut().unwrap().chamber = ChamberType::Xl;
        assert!(check_control_observation(&scope,&Op::Start { slot: Some(0) },observation(&s),NOW).is_ok());
        s.device.as_mut().unwrap().family = Family::Proxy;
        s.device.as_mut().unwrap().chamber = ChamberType::Toad;
        s.active_slot = Some(1);
        let proxy = idle_scope(&s,s.profiles[0].clone());
        assert!(check_control_observation(&proxy,&Op::SelectSlot { slot: 0 },observation(&s),NOW).is_err());
    }

    #[test]
    fn proxy_relative_control_checks_actual_quantized_boundary() {
        let mut settings = crate::store::Settings::default();
        settings.emergency_cutoff = false;
        let p = Profile::default_slot(0);
        // 5 F rounds to 2.8 C = 5.04 F in Toad's integer format.
        assert!(control_relative_safety(Family::Proxy, &settings, &p,
            &Op::AddTemp { delta_f: 5.0 }, 584.98, 50.0, 10.0).is_err());
        assert!(control_relative_safety(Family::Proxy, &settings, &p,
            &Op::AddTemp { delta_f: 5.0 }, 584.9, 50.0, 10.0).is_ok());
    }

    #[test]
    fn proxy_sentinel_optional_only_with_fresh_safe_primary_for_idle_and_active() {
        let settings = crate::store::Settings::default();
        for start in [true, false] {
            let check = |family, temp, heater, status| {
                control_thermal(&settings, family, temp, heater, status, start)
            };
            assert!(check(Family::Proxy, 77.36, None, HeaterRawStatus::Unavailable).is_ok());
            assert!(check(Family::Peak, 77.36, None, HeaterRawStatus::Unavailable).is_err());
            assert!(check(Family::Proxy, 77.36, None, HeaterRawStatus::ReadFailed).is_err());
            assert!(check(Family::Proxy, 77.36, None, HeaterRawStatus::Unobserved).is_err());
            assert!(check(Family::Proxy, 77.36, Some(0.0), HeaterRawStatus::Unavailable).is_err());
            assert!(check(Family::Proxy, 77.36, Some(80.0), HeaterRawStatus::Measured).is_ok());
            assert!(check(Family::Proxy, 77.36, Some(650.0), HeaterRawStatus::Measured).is_err());
            assert!(check(Family::Proxy, 650.0, None, HeaterRawStatus::Unavailable).is_err());
            assert!(check(Family::Proxy, f64::NAN, None, HeaterRawStatus::Unavailable).is_err());
        }
        let mut s = fixture();
        s.device.as_mut().unwrap().family = Family::Proxy;
        s.device.as_mut().unwrap().chamber = ChamberType::Toad;
        s.live.heater_raw_f = None;
        s.live.heater_raw_status = HeaterRawStatus::Unavailable;
        let scope = idle_scope(&s, s.profiles[0].clone());
        let start = Op::Start { slot: Some(0) };
        assert!(check_control_observation(&scope,&start,observation(&s),NOW).is_ok());
        s.live.stale = true;
        assert!(check_control_observation(&scope,&start,observation(&s),NOW).is_err());
        s.live.stale = false;
        s.live.battery_pct = 11.9;
        assert!(check_control_observation(&scope,&start,observation(&s),NOW).is_err());
    }

    #[tokio::test]
    async fn emergency_stop_admission_same_identity_without_wire_reads_even_when_busy(){
        let observed=fixture();
        let scope=PhysicalControlScope::new(PhysicalDeviceScope::from_snapshot(&observed).unwrap(),PhysicalControlGuard::EmergencyStop,0);
        let (snap_tx,_)=watch::channel(Arc::new(Snapshot::default()));
        let mut host=Host::new(Arc::new(StdMutex::new(Store::load_in_memory())),snap_tx,mpsc::unbounded_channel().0);
        // Virtual link opening only. Metadata condition is synthesized to test
        // exact Host guard; no handler, physical hardware, or heat is executed.
        host.dev=Some(PuffcoDevice::open(virtual_link(Family::Peak,"stop scope predicate")).await.unwrap());
        host.connection=observed.connection.clone();host.device_info=observed.device.clone();host.live=observed.live.clone();
        host.live.stale=true;host.live.heating=true;host.live.state=OpState::Active;
        host.pending_start=Some(StartHint{slot:0,profile_name:String::new(),planned_s:50.0,curve:None,at_ms:NOW});
        let epoch=(*host.temp_display_tx.borrow()).cut();host.temp_display_tx.send_replace(epoch);
        assert!(host.admit_control_scope(&scope,&Op::Stop).await.is_ok());
        assert!(host.admit_control_scope(&scope,&Op::Start{slot:Some(0)}).await.is_err());
        host.connection.device_id=Some("new-id".into());
        assert!(host.admit_control_scope(&scope,&Op::Stop).await.is_err());
        host.connection=observed.connection.clone();let next=(*host.temp_display_tx.borrow()).cut();host.temp_display_tx.send_replace(next);host.live.temp_display_epoch=next.epoch();
        assert!(host.admit_control_scope(&scope,&Op::Stop).await.is_err());
        assert!(host.pending_start.is_some(),"predicate must not execute Stop handler");
    }

    #[tokio::test]
    async fn quick_temp_keeps_scoped_start_reset_and_reselection_usable() {
        for family in [Family::Peak, Family::Proxy] {
            let dev = PuffcoDevice::open(virtual_link(family, "Setpoint readback")).await.unwrap();
            let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
            let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), snap_tx, mpsc::unbounded_channel().0);
            let mut observed = fixture();
            let info = observed.device.as_mut().unwrap();
            info.family = family;
            info.serial = dev.identity.serial.clone();
            info.chamber = dev.read_chamber_type().await.unwrap();
            let original = dev.read_profile_verified(0).await.unwrap();
            let epoch = (*host.temp_display_tx.borrow()).cut();
            host.temp_display_tx.send_replace(epoch);
            observed.live.temp_display_epoch = epoch.epoch();
            observed.live.updated_ms = now_ms();
            host.dev = Some(dev.clone());
            host.connection = observed.connection.clone();
            host.device_info = observed.device.clone();
            host.active_slot = Some(0);
            host.live = observed.live.clone();
            host.profiles[0] = original.clone();
            let first = idle_scope(&observed, original.clone());
            host.admit_control_scope(&first, &Op::QuickTemp { temp_f: 485.0 }).await.unwrap();
            host.op_quick_temp(485.0).await.unwrap();
            assert_eq!(host.build_snapshot().reset_target_f, Some(original.temp_f));
            let edited = idle_scope(&observed, host.profiles[0].clone());
            for op in [Op::Start { slot: Some(0) }, Op::QuickTemp { temp_f: original.temp_f }] {
                host.admit_control_scope(&edited, &op).await.unwrap_or_else(|e| panic!("{family:?} {op:?}: {e}"));
            }
            dev.select_slot(1).await.unwrap();
            host.active_slot = Some(1);
            observed.active_slot = Some(1);
            let reselect = idle_scope(&observed, host.profiles[0].clone());
            host.admit_control_scope(&reselect, &Op::SelectSlot { slot: 0 }).await.unwrap();
            dev.select_slot(0).await.unwrap();
            host.active_slot = Some(0);
            observed.active_slot = Some(0);
            host.op_quick_temp(490.0).await.unwrap();
            let reset = host.build_snapshot().reset_target_f.unwrap();
            assert_eq!(reset, original.temp_f);
            host.op_quick_temp(reset).await.unwrap();
            assert_eq!(host.build_snapshot().reset_target_f, None);
            assert_eq!(host.profiles[0], original);
            dev.write_leaf_f(0, "temp", 500.0).await.unwrap();
            let stale = idle_scope(&observed, original);
            assert!(host.admit_control_scope(&stale, &Op::Start { slot: Some(0) }).await.is_err());
            dev.client.shutdown().await;
        }
    }

    mod command_timing;

    struct SlowLink {
        inner: Arc<dyn crate::link::Link>,
        delay: Duration,
    }
    #[async_trait::async_trait]
    impl crate::link::Link for SlowLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            tokio::time::sleep(self.delay).await;
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    struct ControlProfileReadCountingLink {
        inner: Arc<dyn crate::link::Link>,
        profile_reads: std::sync::atomic::AtomicUsize,
    }
    #[async_trait::async_trait]
    impl crate::link::Link for ControlProfileReadCountingLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            if packet.get(2) == Some(&crate::protocol::OP_READ_SHORT)
                && packet.get(7..).is_some_and(|path| path.starts_with(b"/u/app/hc/"))
            {
                self.profile_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn slow_but_working_ble_start_admission_uses_realistic_budget() {
        let link = Arc::new(SlowLink { inner: virtual_link(Family::Peak, "Slow BLE admission"), delay: Duration::from_millis(280) });
        let dev = PuffcoDevice::open(link).await.unwrap();
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), snap_tx, mpsc::unbounded_channel().0);
        host.dev = Some(dev.clone());
        host.settings.emergency_cutoff = true;
        let mut observed = fixture();
        let chamber = dev.read_chamber_type().await.unwrap();
        let profile = dev.read_profile_verified(0).await.unwrap();
        observed.device.as_mut().unwrap().serial = dev.identity.serial.clone();
        observed.device.as_mut().unwrap().chamber = chamber;
        observed.profiles[0] = profile.clone();
        observed.live.updated_ms = now_ms();
        let epoch = (*host.temp_display_tx.borrow()).cut();
        host.temp_display_tx.send_replace(epoch);
        observed.live.temp_display_epoch = epoch.epoch();
        host.connection = observed.connection.clone();
        host.device_info = observed.device.clone();
        host.profiles = observed.profiles.clone();
        host.active_slot = observed.active_slot;
        host.live = observed.live.clone();
        let scope = idle_scope(&observed, profile);
        let started = Instant::now();
        let result = host.admit_control_scope(&scope, &Op::Start { slot: Some(0) }).await;
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(1500), "fixture must exceed the old budget: {elapsed:?}");
        assert!(result.is_ok(), "slow working BLE link must not time out after {elapsed:?}: {result:?}");
        dev.client.shutdown().await;
    }

    #[tokio::test]
    async fn scoped_start_and_select_admission_read_each_profile_leaf_once() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let link = Arc::new(ControlProfileReadCountingLink {
            inner: virtual_link(Family::Peak, "Scoped profile read fixture"),
            profile_reads: AtomicUsize::new(0),
        });
        let dev = PuffcoDevice::open(link.clone()).await.unwrap();
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), snap_tx, mpsc::unbounded_channel().0);
        host.dev = Some(dev.clone());
        host.settings.emergency_cutoff = true;
        let mut observed = fixture();
        let chamber = dev.read_chamber_type().await.unwrap();
        let profile = dev.read_profile_verified(0).await.unwrap();
        observed.device.as_mut().unwrap().serial = dev.identity.serial.clone();
        observed.device.as_mut().unwrap().chamber = chamber;
        observed.profiles[0] = profile.clone();
        observed.live.updated_ms = now_ms();
        let epoch = (*host.temp_display_tx.borrow()).cut();
        host.temp_display_tx.send_replace(epoch);
        observed.live.temp_display_epoch = epoch.epoch();
        host.connection = observed.connection.clone();
        host.device_info = observed.device.clone();
        host.profiles = observed.profiles.clone();
        host.active_slot = observed.active_slot;
        host.live = observed.live.clone();
        let scope = idle_scope(&observed, profile);
        link.profile_reads.store(0, SeqCst);
        host.admit_control_scope(&scope, &Op::Start { slot: Some(0) }).await.unwrap();
        assert_eq!(link.profile_reads.load(SeqCst), 7, "scoped Start admission reads each profile leaf once");
        let other = dev.read_profile_verified(1).await.unwrap();
        observed.profiles[1] = other.clone();
        host.profiles = observed.profiles.clone();
        let select_scope = idle_scope(&observed, other);
        link.profile_reads.store(0, SeqCst);
        host.admit_control_scope(&select_scope, &Op::SelectSlot { slot: 1 }).await.unwrap();
        assert_eq!(link.profile_reads.load(SeqCst), 7, "scoped slot admission reads each profile leaf once");
        dev.client.shutdown().await;
    }

    #[tokio::test]
    async fn proxy_start_preflight_requires_fresh_official_heater_telemetry_no_heat_command() {
        use crate::virtual_dev::{HeaterRegisterFixture, proxy_link_with_heater_fixture};
        use crate::codec::encode_temp_c;
        let cases = [
            ("normal", virtual_link(Family::Proxy, "Proxy verified thermal registry"), true),
            ("missing heater", proxy_link_with_heater_fixture(HeaterRegisterFixture::Missing), false),
            ("malformed heater", proxy_link_with_heater_fixture(HeaterRegisterFixture::Raw(vec![0, 0, 0])), false),
            ("explicit optional secondary sentinel", proxy_link_with_heater_fixture(HeaterRegisterFixture::Raw(i32::MIN.to_le_bytes().to_vec())), true),
            ("unsafe heater", proxy_link_with_heater_fixture(HeaterRegisterFixture::Raw(encode_temp_c(350.0, Family::Proxy))), false),
        ];
        for (name, link, accepted) in cases {
            let dev = PuffcoDevice::open(link).await.unwrap();
            assert_eq!(dev.family, Family::Proxy);
            assert_eq!(dev.read_chamber_type().await.unwrap(), ChamberType::Toad);
            // The simulated official Proxy registry does not contain the old
            // Peak-only path. Primary must be freshly read, and only the exact
            // Proxy secondary sentinel is optional; no cached or command value.
            assert!(matches!(dev.read_raw("/p/htr/temp", 4).await, Err(CoreError::Lorax(2))));
            let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
            let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), snap_tx, mpsc::unbounded_channel().0);
            host.dev = Some(dev.clone());
            host.settings.emergency_cutoff = true;
            let mut observed = fixture();
            observed.device.as_mut().unwrap().family = Family::Proxy;
            observed.device.as_mut().unwrap().serial = dev.identity.serial.clone();
            observed.device.as_mut().unwrap().chamber = ChamberType::Toad;
            observed.profiles[0] = dev.read_profile_verified(0).await.unwrap();
            observed.live.updated_ms = now_ms();
            let epoch = (*host.temp_display_tx.borrow()).cut();
            host.temp_display_tx.send_replace(epoch);
            observed.live.temp_display_epoch = epoch.epoch();
            host.connection = observed.connection.clone();
            host.device_info = observed.device.clone();
            host.profiles = observed.profiles.clone();
            host.active_slot = observed.active_slot;
            host.live = observed.live.clone();
            let scope = idle_scope(&observed, observed.profiles[0].clone());
            let result = host.admit_control_scope(&scope, &Op::Start { slot: Some(0) }).await;
            assert_eq!(result.is_ok(), accepted, "{name}: {result:?}");
            assert_eq!(dev.read_state().await.unwrap(), OpState::Idle);
            assert!(host.pending_start.is_none());
            host.read_live(&dev, &|| false).await.unwrap();
            let (raw_expected, status_expected) = match name {
                "explicit optional secondary sentinel" => (false, HeaterRawStatus::Unavailable),
                "normal" | "unsafe heater" => (true, HeaterRawStatus::Measured),
                _ => (false, HeaterRawStatus::ReadFailed),
            };
            assert_eq!(host.live.heater_raw_f.is_some(), raw_expected, "{name}");
            assert_eq!(host.live.heater_raw_status, status_expected, "{name}");
            dev.client.shutdown().await;
        }
    }
}
#[cfg(test)]
mod physical_scope_tests {
    use super::*;

    fn observed_fixture() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection = ConnectionInfo {
            status: ConnStatus::Connected, detail: String::new(),
            device_id: Some("fixture-transport".into()),
        };
        s.device = Some(DeviceInfo {
            serial: "fixture-serial".into(), family: Family::Peak,
            is_demo: false, ..Default::default()
        });
        s.live.temp_display_epoch = Some(1);
        s.live.state = OpState::Idle;
        s
    }

    #[test]
    fn scope_rejects_transport_serial_family_epoch_and_demo_or_carta() {
        let observed = observed_fixture();
        let scope = PhysicalDeviceScope::from_snapshot(&observed).unwrap();
        assert!(scope.matches_snapshot(&observed));
        for field in 0..6 {
            let mut current = observed.clone();
            match field {
                0 => current.connection.device_id = Some("other".into()),
                1 => current.device.as_mut().unwrap().serial = "other".into(),
                2 => current.device.as_mut().unwrap().family = Family::Proxy,
                3 => current.live.temp_display_epoch = Some(2),
                4 => current.device.as_mut().unwrap().is_demo = true,
                _ => current.carta = Some(CartaPreviewInfo {
                    name: "fixture".into(), model_hint: None, connected: true, stale: false, sample: None,
                }),
            }
            assert!(!scope.matches_snapshot(&current));
        }
        let mut missing = observed.clone();
        missing.connection.device_id = None;
        assert!(PhysicalDeviceScope::from_snapshot(&missing).is_none());
        missing = observed.clone();
        missing.device.as_mut().unwrap().serial.clear();
        assert!(PhysicalDeviceScope::from_snapshot(&missing).is_none());
        missing = observed;
        missing.live.temp_display_epoch = Some(0);
        assert!(PhysicalDeviceScope::from_snapshot(&missing).is_none());
    }

    #[tokio::test]
    async fn scoped_current_device_teardown_and_remember_keep_exact_identity() {
        let observed = observed_fixture();
        let scope = PhysicalDeviceScope::from_snapshot(&observed).unwrap();
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(
            Arc::new(StdMutex::new(Store::load_in_memory())), snap_tx, mpsc::unbounded_channel().0,
        );
        // In-process fixture metadata only. The test evaluates admission;
        // it never invokes the handler, physical BLE or a user Store.
        host.dev = Some(PuffcoDevice::open(virtual_link(Family::Peak, "teardown scope fixture")).await.unwrap());
        host.connection = observed.connection.clone();
        host.device_info = observed.device.clone();
        host.live = observed.live.clone();
        host.live.updated_ms = now_ms();
        let epoch = (*host.temp_display_tx.borrow()).cut();
        host.temp_display_tx.send_replace(epoch);
        assert!(host.admit_physical_scope(&scope, &Op::Disconnect).is_ok());
        assert!(host.admit_physical_scope(&scope, &Op::RememberDevice(true)).is_ok());
        assert!(host.admit_physical_scope(&scope, &Op::RememberDevice(false)).is_ok());
        let save = Op::SaveProfileIfCurrent {
            profile: Profile::default_slot(0), expected: Profile::default_slot(0),
        };
        assert!(host.admit_physical_scope(&scope, &save).is_ok());
        // Same exact current device can always be explicitly disconnected;
        // Remember and other writes remain blocked while busy/stale.
        host.live.heating = true;
        host.live.state = OpState::Active;
        host.live.stale = true;
        assert!(host.admit_physical_scope(&scope, &Op::Disconnect).is_ok());
        // Exact-owner teardown remains available even during heating/stale telemetry.
        for op in [Op::PowerOff, Op::Sleep, Op::Wake] {
            assert!(requires_observed_scope(&op));
            assert!(host.admit_physical_scope(&scope, &op).is_ok());
        }
        for op in [Op::SetReadySlot { slot: Some(0) }, Op::SetBrightness { value: 100 }, Op::SetDeviceName { name: "fixture".into() }] {
            assert!(requires_observed_scope(&op));
            assert!(host.admit_physical_scope(&scope, &op).is_err());
        }
        assert!(host.admit_physical_scope(&scope, &Op::RememberDevice(true)).is_err());
        assert!(host.admit_physical_scope(&scope, &Op::RememberDevice(false)).is_err());
        assert!(host.admit_physical_scope(&scope, &Op::LanternStop).is_err());
        assert!(host.admit_physical_scope(&scope, &save).is_err());
        for op in [
            Op::Start { slot: None }, Op::Boost, Op::AddTemp { delta_f: 1.0 },
            Op::AddTime { delta_s: 1.0 }, Op::QuickTemp { temp_f: 480.0 },
            Op::Scan, Op::Connect { id: "fixture".into() },
            Op::ConnectDiscovered { id: "fixture".into() },
        ] {
            assert!(host.admit_physical_scope(&scope, &op).is_err());
        }
        // Old device, changed serial or cut generation may not be torn down or
        // remembered by a delayed click intended for its predecessor.
        host.connection.device_id = Some("different".into());
        assert!(host.admit_physical_scope(&scope, &Op::Disconnect).is_err());
        for op in [Op::PowerOff, Op::Sleep, Op::Wake, Op::SetReadySlot { slot: None }, Op::SetBrightness { value: 100 }] {
            assert!(host.admit_physical_scope(&scope, &op).is_err());
        }
        assert!(host.admit_physical_scope(&scope, &Op::RememberDevice(true)).is_err());
        host.connection = observed.connection.clone();
        host.device_info.as_mut().unwrap().serial = "different".into();
        assert!(host.admit_physical_scope(&scope, &Op::Disconnect).is_err());
        host.device_info = observed.device.clone();
        let later = (*host.temp_display_tx.borrow()).cut();
        host.temp_display_tx.send_replace(later);
        host.live.temp_display_epoch = later.epoch();
        assert!(host.admit_physical_scope(&scope, &Op::Disconnect).is_err());
        assert!(host.admit_physical_scope(&scope, &Op::RememberDevice(false)).is_err());
        let current = PhysicalDeviceScope::from_parts(
            &host.connection, host.device_info.as_ref(), false, host.live.temp_display_epoch,
        ).unwrap();
        assert!(host.admit_physical_scope(&current, &Op::Disconnect).is_ok());
        assert!(host.admit_physical_scope(&current, &Op::RememberDevice(true)).is_err());
        assert!(host.store.lock().unwrap().data.settings.startup_device.is_none());
    }
    #[tokio::test]
    async fn serialized_host_admission_rejects_stale_queued_identity_before_handler() {
        let observed = observed_fixture();
        let scope = PhysicalDeviceScope::from_snapshot(&observed).unwrap();
        let store = Store::load_in_memory();
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), snap_tx, mpsc::unbounded_channel().0);
        // In-process link only, never Bluetooth. Set fixture metadata directly
        // to exercise the exact Host predicate without issuing a scoped Op.
        host.dev = Some(PuffcoDevice::open(virtual_link(Family::Peak, "scope-only fixture")).await.unwrap());
        host.connection = observed.connection.clone();
        host.device_info = observed.device.clone();
        host.live = observed.live.clone();
        let epoch = (*host.temp_display_tx.borrow()).cut();
        assert_eq!(epoch.epoch(), Some(scope.epoch));
        host.temp_display_tx.send_replace(epoch);
        let queued = Op::SetAutoSessionLed { on: true };
        assert!(host.admit_physical_scope(&scope, &queued).is_ok());
        // Simulate a reconnect cut after the click, before queued dispatch.
        let later = (*host.temp_display_tx.borrow()).cut();
        host.temp_display_tx.send_replace(later);
        host.live.temp_display_epoch = later.epoch();
        assert!(host.admit_physical_scope(&scope, &queued).is_err());
        assert!(!host.led_prefs().auto_session_led);
        let fresh = PhysicalDeviceScope::from_parts(&host.connection, host.device_info.as_ref(), false, host.live.temp_display_epoch).unwrap();
        assert!(host.admit_physical_scope(&fresh, &queued).is_ok());
        host.live.heating = true;
        assert!(host.admit_physical_scope(&fresh, &queued).is_err());
        assert!(!host.led_prefs().auto_session_led);
    }

    #[tokio::test]
    async fn public_scoped_api_denies_demo_and_unlisted_op_without_mutating_store() {
        let engine = Engine::spawn(Store::load_in_memory());
        let scope = PhysicalDeviceScope::from_snapshot(&observed_fixture()).unwrap();
        assert!(engine.call_scoped(scope.clone(), Op::SetAutoSessionLed { on:true }).await.is_err());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        assert!(engine.snapshot().device.as_ref().unwrap().is_demo);
        assert!(engine.call_scoped(scope.clone(), Op::SetAutoSessionLed { on:true }).await.is_err());
        assert!(engine.call_scoped(scope, Op::Scan).await.is_err());
        assert!(!engine.snapshot().led.auto_session_led);
        assert!(!engine.snapshot().scan.scanning);
        engine.call(Op::Disconnect).await.unwrap();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::{Interp, Keyframe};
    use std::sync::atomic::{AtomicU32, Ordering};

    fn test_store() -> Store {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("dewpoint-engine-{}-{n}.json", uuid::Uuid::new_v4()));
        Store::load(p)
    }

    #[test]
    fn failed_connection_is_published_without_requiring_a_device_poll() {
        let (tx,rx) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())),tx,mpsc::unbounded_channel().0);
        host.set_connection(ConnStatus::Connecting, "fixture connecting");
        host.publish();
        assert_eq!(rx.borrow().connection.status,ConnStatus::Connecting);
        host.publish_connection_failure("fixture transport denied".into());
        let observed=rx.borrow();
        assert_eq!(observed.connection.status,ConnStatus::Error);
        assert!(observed.connection.detail.contains("fixture transport denied"));
        assert!(observed.activity.iter().any(|entry|entry.message.contains("fixture transport denied")));
        assert!(host.dev.is_none());
    }

    #[tokio::test]
    async fn device_switch_rejects_active_or_pending_without_touching_current_link() {
        let (tx,_) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())),tx,mpsc::unbounded_channel().0);
        let dev=PuffcoDevice::open(virtual_link(Family::Peak,"switch fixture")).await.unwrap();
        host.dev=Some(dev.clone());
        host.connection.status=ConnStatus::Connected;
        host.live.state=OpState::Idle;
        assert!(host.ensure_connection_switch_idle().is_ok());
        for pending in [false,true] {
            host.live.state=if pending {OpState::Idle} else {OpState::Active};
            host.live.heating=!pending;
            host.pending_start=pending.then(||StartHint{
                slot:0,profile_name:"fixture".into(),planned_s:45.0,curve:None,at_ms:now_ms(),
            });
            // Guard must reject before even looking up a BLE adapter/id.
            assert!(matches!(host.op_connect("not-a-real-device".into()).await, Err(CoreError::Invalid(_))));
            assert!(matches!(host.op_connect_carta("not-a-real-device".into()).await, Err(CoreError::Invalid(_))));
            assert!(matches!(host.op_connect_simulator(Family::Proxy).await, Err(CoreError::Invalid(_))));
            assert!(Arc::ptr_eq(host.dev.as_ref().unwrap(),&dev));
            assert_eq!(host.connection.status,ConnStatus::Connected);
        }
        host.live.heating=false;
        host.pending_start=None;
        host.live.state=OpState::Idle;
        host.drop_device(ConnStatus::Disconnected,"fixture".into()).await;
    }

    #[tokio::test]
    async fn newly_connected_state_waits_for_first_mandatory_poll() {
        let (tx,rx) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())),tx,mpsc::unbounded_channel().0);
        let dev=PuffcoDevice::open(virtual_link(Family::Proxy,"connection fixture")).await.unwrap();
        host.finish_connect(dev.clone(),true).await.unwrap();
        host.publish();
        assert_eq!(rx.borrow().connection.status,ConnStatus::Connected);
        assert_eq!(rx.borrow().live.state,OpState::Unknown);
        assert!(rx.borrow().live.stale);
        assert_eq!(rx.borrow().live.updated_ms,0);
        host.read_live(&dev,&||false).await.unwrap();
        host.publish();
        assert_eq!(rx.borrow().live.state,OpState::Idle);
        assert!(!rx.borrow().live.stale);
        assert!(rx.borrow().live.updated_ms>0);
        host.drop_device(ConnStatus::Disconnected,"fixture".into()).await;
    }

    #[test]
    fn initial_snapshot_has_no_active_daily_goal_before_host_runs() {
        let initial = base_snapshot(&Store::load_in_memory());
        assert!(initial.daily.retired);
        assert_eq!(initial.daily.goal, 0.0);
        assert_eq!(initial.daily.reward_xp, 0);
    }

    #[test]
    fn unreadable_storage_warning_remains_in_snapshot_activity() {
        let p = std::env::temp_dir().join(format!("dewpoint-store-warning-{}.json", uuid::Uuid::new_v4()));
        std::fs::create_dir(&p).unwrap();
        let mut host = Host::new(
            Arc::new(StdMutex::new(Store::load(&p))),
            watch::channel(Arc::new(Snapshot::default())).0,
            mpsc::unbounded_channel().0,
        );
        for i in 0..70 {
            host.activity("fixture", i.to_string());
        }
        let snapshot = host.build_snapshot();
        assert_eq!(snapshot.activity[0].kind, "storage");
        assert!(snapshot.activity[0].message.contains("Saving disabled"));
        assert_eq!(snapshot.activity.iter().filter(|entry| entry.kind == "storage").count(), 1);
        std::fs::remove_dir(&p).unwrap();
    }

    #[test]
    fn no_op_unlock_refresh_never_dirties_store_but_new_unlock_does() {
        let mut initial = test_store();
        initial.save().unwrap();
        let path = initial.path().to_path_buf();
        let mut untouched = std::fs::read(&path).unwrap();
        // A valid but noncanonical serialization is a deterministic witness:
        // an unnecessary save would erase the harmless trailing whitespace.
        untouched.extend_from_slice(b"  \n");
        std::fs::write(&path, &untouched).unwrap();
        let store = Arc::new(StdMutex::new(Store::load(&path)));
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(store.clone(), snap_tx, mpsc::unbounded_channel().0);
        assert!(host.refresh_unlocks().is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), untouched);

        // A preexisting dirty mutation must still be flushed by with_store,
        // not lost just because achievement refresh is itself a no-op.
        store.lock().unwrap().mutate(|data| data.settings.theme = "fixture-p2".into());
        assert!(host.refresh_unlocks().is_empty());
        assert_eq!(Store::load(&path).data.settings.theme, "fixture-p2");
        assert!(!store.lock().unwrap().is_dirty());

        // Emulate a loaded pre-unlock state without manufacturing a dirty flag.
        store.lock().unwrap().data.counters.profiles_saved = 1;
        assert!(host.refresh_unlocks().iter().any(|a| a.id == "tinkerer"));
        let persisted = Store::load(&path);
        assert!(persisted.data.unlocked.contains_key("tinkerer"));
        assert_eq!(persisted.data.counters.profiles_saved, 1);
        let mut after_unlock = std::fs::read(&path).unwrap();
        after_unlock.extend_from_slice(b"  \n");
        std::fs::write(&path, &after_unlock).unwrap();
        assert!(host.refresh_unlocks().is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), after_unlock);
        std::fs::remove_file(&path).unwrap();
    }

    #[tokio::test]
    async fn daily_commands_credit_and_persist_without_device() {
        let today = chrono::Local::now().date_naive();
        let mut store = test_store();
        store.data.counters.challenges_completed.push(today.to_string());
        for (i, kind) in [SessionKind::Profile, SessionKind::Curve].into_iter().enumerate() {
            let started = today.and_hms_opt(12 + i as u32, 0, 0).unwrap()
                .and_local_timezone(chrono::Local).earliest().unwrap();
            let ended = started + chrono::Duration::seconds(60);
            let mut record = SessionRecord::new(format!("daily-{i}"), started.to_rfc3339(), ended.to_rfc3339());
            record.kind = kind;
            record.planned_duration_s = 60.0;
            record.target_temp_f = 450.0;
            for t in 0..=60 {
                record.trace.push(TracePoint { t: t as f64, target_f: 450.0, actual_f: 450.0 });
            }
            record.score = Some(crate::scoring::score_session(&record.trace, record.planned_duration_s, record.kind));
            store.data.sessions.push(record);
        }
        store.mark_dirty();
        store.save().unwrap();
        let engine = Engine::spawn(store);
        let before = engine.snapshot();
        assert!(before.daily.completed && before.daily.can_reroll);
        assert_eq!(before.daily.earned_xp_today, before.daily.reward_xp);
        assert_eq!(before.daily.round, 1);
        engine.call(Op::RerollDaily).await.unwrap();
        let after = engine.snapshot();
        assert_ne!(after.daily.id, before.daily.id);
        assert_eq!(after.stats.total_xp, before.stats.total_xp + after.daily.reward_xp);
        assert_eq!(after.daily.round, 2);
        assert_eq!(after.stats.counters.challenges_completed.len(), 1);
        engine.call(Op::DismissDaily).await.unwrap();
        assert!(engine.snapshot().daily.dismissed);
        let disk = Store::load(engine.store_path());
        assert!(disk.data.counters.daily.selection.as_ref().unwrap().dismissed);
        assert_eq!(disk.data.counters.daily.bonus_claims.len(), 1);
        engine.call(Op::ShowDaily).await.unwrap();
        engine.call(Op::ShowDaily).await.unwrap();
        assert!(!engine.snapshot().daily.dismissed);
        assert_eq!(engine.snapshot().stats.total_xp, after.stats.total_xp);
        engine.call(Op::ClearSessions).await.unwrap();
        let sticky = engine.snapshot();
        assert!(sticky.daily.completed && !sticky.daily.can_reroll);
        assert_eq!(sticky.stats.total_xp, after.daily.earned_xp_today);
        assert!(engine.call(Op::RerollDaily).await.is_err());
        assert_eq!(engine.snapshot().stats.total_xp, sticky.stats.total_xp);
        let disk = Store::load(engine.store_path());
        assert!(disk.data.sessions.is_empty());
        assert_eq!(disk.data.counters.daily.bonus_claims.len(), 1);
        assert!(!disk.data.counters.daily.selection.unwrap().dismissed);
    }

    #[tokio::test]
    async fn flash_save_preserves_active_slot_and_rejects_busy_or_reserved_slot() {
        let store = test_store();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let dev = PuffcoDevice::open(virtual_link(Family::Peak, "Flash save fixture")).await.unwrap();
        host.dev = Some(dev.clone());
        dev.select_slot(0).await.unwrap();
        host.active_slot = Some(0);
        let mut profile = dev.read_profile_verified(2).await.unwrap();
        profile.name = "Verified slot three".into();
        host.op_save_profile(profile.clone()).await.unwrap();
        assert_eq!(host.active_slot, Some(0));
        assert_eq!(host.profiles[2].name, "Verified slot three");
        assert_eq!(host.read_active_slot(&dev).await, Some(0));
        let before = dev.read_profile_verified(2).await.unwrap();
        host.live.heating = true;
        profile.name = "Reject this change".into();
        assert!(host.op_save_profile(profile).await.is_err());
        assert_eq!(dev.read_profile_verified(2).await.unwrap().name, before.name);
        host.live.heating = false;
        host.with_store(|s| {
            s.data.curve_vault = Some(VaultBackup { owner: None, curve_id: "fixture".into(), slot: 3, original_slot: 0, leaves: vec![], expected_scratch: None, created_at: "fixture".into() });
            s.mark_dirty();
        });
        let profile = dev.read_profile_verified(3).await.unwrap();
        assert!(host.op_save_profile(profile).await.is_err());
        host.with_store(|s| { s.data.curve_vault = None; s.mark_dirty(); });
        host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
    }

    #[tokio::test]
    async fn conditional_flash_save_rejects_stale_baseline_then_accepts_exact_readback() {
        for family in [Family::Peak, Family::Proxy] {
            let store = Store::load_in_memory();
            let (tx, rx) = watch::channel(Arc::new(base_snapshot(&store)));
            let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
            let dev = PuffcoDevice::open(virtual_link(family, "Conditional flash save fixture")).await.unwrap();
            host.dev = Some(dev.clone());
            dev.select_slot(0).await.unwrap();
            host.active_slot = Some(0);
            let slot = 2;
            let before = dev.read_profile_verified(slot).await.unwrap();
            host.profiles[slot as usize] = before.clone();
            let mut user_draft = before.clone();
            user_draft.name = "Old draft".into();
            let mut external_edit = before.clone();
            external_edit.name = "Other editor".into();
            dev.write_profile(&external_edit).await.unwrap();
            let observed = dev.read_profile_verified(slot).await.unwrap();
            assert_ne!(observed, before);

            let before_count = host.with_store(|s| s.data.counters.profiles_saved);
            let err = host.op_save_profile_checked(user_draft.clone(), Some(before.clone())).await.unwrap_err();
            assert!(friendly_error(&err).contains("Nothing was written"));
            assert_eq!(dev.read_profile_verified(slot).await.unwrap(), observed);
            assert_eq!(host.profiles[slot as usize], observed);
            assert_eq!(rx.borrow().profiles[slot as usize], observed);
            assert_eq!(host.active_slot, Some(0));
            assert_eq!(host.with_store(|s| s.data.counters.profiles_saved), before_count);

            // Unscoped dispatch never accepts the internal conditional variant,
            // even with a matching observed slot.
            assert!(host.handle_op(Op::SaveProfileIfCurrent {
                profile: user_draft.clone(), expected: observed.clone(),
            }).await.is_err());
            assert_eq!(dev.read_profile_verified(slot).await.unwrap(), observed);
            assert!(host.op_save_profile_checked(user_draft.clone(), Some(
                dev.read_profile_verified(1).await.unwrap(),
            )).await.is_err());
            assert_eq!(dev.read_profile_verified(slot).await.unwrap(), observed);

            host.op_save_profile_checked(user_draft, Some(observed)).await.unwrap();
            assert_eq!(dev.read_profile_verified(slot).await.unwrap().name, "Old draft");
            assert_eq!(host.profiles[slot as usize].name, "Old draft");
            assert_eq!(host.active_slot, Some(0));
            assert_eq!(host.with_store(|s| s.data.counters.profiles_saved), before_count + 1);
            host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
        }
    }

    struct ConditionalSaveStateLink {
        inner: Arc<dyn crate::link::Link>,
        states: AtomicU32,
        writes: AtomicU32,
        reply: StdMutex<Option<Vec<u8>>>,
    }

    #[async_trait::async_trait]
    impl crate::link::Link for ConditionalSaveStateLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            use crate::protocol::{OP_READ_SHORT, OP_WRITE_SHORT, OP_FILE_WRITE};
            if matches!(packet.get(2), Some(&OP_WRITE_SHORT) | Some(&OP_FILE_WRITE)) {
                self.writes.fetch_add(1, Ordering::Relaxed);
            }
            if packet.get(2) == Some(&OP_READ_SHORT)
                && packet.get(7..) == Some(b"/p/app/stat/id".as_slice())
                && self.states.fetch_add(1, Ordering::Relaxed) == 1
            {
                // In-process response only: report a session started by an
                // external owner during the multi-read profile verification.
                // No start command is issued even to the virtual device.
                *self.reply.lock().unwrap() = Some(vec![packet[0], packet[1], 0, 8]);
                return Ok(());
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> {
            if let Some(reply) = self.reply.lock().unwrap().take() { return Ok(reply) }
            self.inner.recv().await
        }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn conditional_flash_save_rechecks_idle_after_profile_readback() {
        let link = Arc::new(ConditionalSaveStateLink {
            inner: virtual_link(Family::Peak, "Conditional idle fixture"),
            states: AtomicU32::new(0), writes: AtomicU32::new(0), reply: StdMutex::default(),
        });
        let dev = PuffcoDevice::open(link.clone()).await.unwrap();
        let store = Store::load_in_memory();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        host.dev = Some(dev.clone());
        let before = dev.read_profile_verified(2).await.unwrap();
        let mut draft = before.clone();
        draft.name = "Should not write".into();
        link.states.store(0, Ordering::Relaxed);
        link.writes.store(0, Ordering::Relaxed);
        let err = host.op_save_profile_checked(draft, Some(before.clone())).await.unwrap_err();
        assert!(friendly_error(&err).contains("no longer idle"));
        assert_eq!(link.states.load(Ordering::Relaxed), 2);
        assert_eq!(link.writes.load(Ordering::Relaxed), 0);
        assert_eq!(dev.read_profile_verified(2).await.unwrap(), before);
        assert_eq!(host.with_store(|s| s.data.counters.profiles_saved), 0);
        host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
    }

    #[test]
    fn temp_cadence_uses_monotonic_response_gap_and_distinct_latencies() {
        let start = Instant::now();
        let previous = start - Duration::from_millis(250);
        let received = start + Duration::from_millis(23);
        let end = start + Duration::from_millis(181);
        let observation = temp_cadence_observation(Some(previous), start, received, end, 12345);
        assert_eq!(observation.received_unix_ms, 12345);
        assert_eq!(observation.sample_interval_ms, Some(273));
        assert_eq!(observation.temp_request_ms, 23);
        assert_eq!(observation.read_batch_ms, 181);
        assert_eq!(observation.poll_cycle_ms, None);
        let first = temp_cadence_observation(None, start, received, end, 555);
        assert_eq!(first.sample_interval_ms, None);
    }

    #[test]
    fn poll_link_lost_waits_for_grace_then_reports_lost() {
        let start = Instant::now();
        assert!(!poll_link_lost(2, Some(start), start + Duration::from_secs(60), POLL_FAIL_IDLE_GRACE_MS));
        assert!(!poll_link_lost(3, Some(start), start + Duration::from_secs(14), POLL_FAIL_IDLE_GRACE_MS));
        assert!(poll_link_lost(3, Some(start), start + Duration::from_secs(15), POLL_FAIL_IDLE_GRACE_MS));
        assert!(poll_link_lost(3, None, start, POLL_FAIL_IDLE_GRACE_MS) == false);
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), watch::channel(Arc::new(Snapshot::default())).0, mpsc::unbounded_channel().0);
        assert_eq!(host.poll_failure_grace_ms(), POLL_FAIL_IDLE_GRACE_MS);
        host.live.heating = true;
        assert_eq!(host.poll_failure_grace_ms(), POLL_FAIL_HEATING_GRACE_MS);
        host.live.heating = false;
        host.pending_start = Some(StartHint { slot: 0, profile_name: "fixture".into(), planned_s: 45., curve: None, at_ms: 0 });
        assert_eq!(host.poll_failure_grace_ms(), POLL_FAIL_HEATING_GRACE_MS);
    }

    #[tokio::test]
    async fn confirmed_dead_idle_client_retires_without_waiting_or_reacquiring_unremembered_device() {
        let store = Store::load_in_memory();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let dev = PuffcoDevice::open(virtual_link(Family::Peak, "Retired idle fixture")).await.unwrap();
        host.dev = Some(dev.clone());
        host.connection.status = ConnStatus::Connected;
        host.connection.device_id = Some("unremembered-fixture".into());
        let now = now_ms();
        host.live.updated_ms = now;
        host.live.state = OpState::Idle;
        assert!(!host.retired_idle_client(false, now), "ordinary read errors keep grace");
        assert!(!host.retired_idle_client(true, now + 60_000), "stale historical idle is insufficient");
        host.live.state = OpState::Unknown;
        assert!(!host.retired_idle_client(true, now));
        host.live.state = OpState::Idle;
        host.live.heating = true;
        assert!(!host.retired_idle_client(true, now));
        host.live.heating = false;
        host.pending_start = Some(StartHint { slot: 0, profile_name: "fixture".into(), planned_s: 45., curve: None, at_ms: now });
        assert!(!host.retired_idle_client(true, now));
        host.pending_start = None;
        assert!(host.retired_idle_client(true, now));
        dev.client.mark_dead();
        // The mock client is already retired. No BLE scan or command can be
        // sent: the prior connection has no remembered-target consent.
        host.poll_tick(&|| false).await;
        assert!(host.dev.is_none());
        assert_eq!(host.connection.status, ConnStatus::Error);
        assert!(host.connection.detail.contains("transport retired"));
        assert!(host.recovery.is_none() && !host.scan.scanning);
        assert_eq!(host.live.state, OpState::Unknown);
    }

    #[test]
    fn idle_poll_compensation_is_bounded_and_never_catches_up() {
        let idle = Duration::from_millis(POLL_IDLE_MS);
        let heat = Duration::from_millis(POLL_HEATING_MS);
        // Read took 100 ms: the next start is 600 ms from this start, not 700 ms.
        assert_eq!(idle_poll_delay(idle, Duration::from_millis(100), true), Duration::from_millis(500));
        // Read took 400 ms: keep at least 300 ms of wire-quiet time.
        assert_eq!(idle_poll_delay(idle, Duration::from_millis(400), true), Duration::from_millis(300));
        // Overrun, failure, queued request, or active work retain the old full cooldown.
        assert_eq!(idle_poll_delay(idle, Duration::from_millis(601), true), idle);
        assert_eq!(idle_poll_delay(idle, Duration::from_millis(100), false), idle);
        assert_eq!(idle_poll_delay(heat, Duration::from_millis(100), false), heat);
        for elapsed in 0..1_200 {
            let elapsed = Duration::from_millis(elapsed);
            let delay = idle_poll_delay(idle, elapsed, true);
            assert!(delay >= idle / 2 && elapsed + delay >= idle);
        }
    }

    #[tokio::test]
    async fn idle_compensation_rejects_busy_stale_or_led_work() {
        let store = Store::load_in_memory();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let now = Instant::now();
        assert!(!host.quiescent_idle_poll(now));
        host.dev = Some(PuffcoDevice::open(virtual_link(Family::Proxy, "Idle cadence fixture")).await.unwrap());
        host.connection.status = ConnStatus::Connected;
        host.live.state = OpState::Idle;
        host.live.stale = false;
        host.live.heating = false;
        host.led_sched_due = now + Duration::from_secs(10);
        assert!(host.quiescent_idle_poll(now));
        host.live.state = OpState::Preheat;
        assert!(!host.quiescent_idle_poll(now));
        host.live.state = OpState::Idle;
        host.live.stale = true;
        assert!(!host.quiescent_idle_poll(now));
        host.live.stale = false;
        host.poll_fails = 1;
        assert!(!host.quiescent_idle_poll(now));
        host.poll_fails = 0;
        host.pending_start = Some(StartHint { slot: 0, profile_name: "fixture".into(), planned_s: 45., curve: None, at_ms: 0 });
        assert!(!host.quiescent_idle_poll(now));
        host.pending_start = None;
        host.lantern_active = true;
        assert!(!host.quiescent_idle_poll(now));
        host.lantern_active = false;
        host.native_mood = true;
        assert!(!host.quiescent_idle_poll(now));
        host.native_mood = false;
        host.led_sched_due = now + Duration::from_millis(100);
        assert!(!host.quiescent_idle_poll(now));
        host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
    }

    #[test]
    fn slot_observation_validates_register_and_limits_idle_polling() {
        for n in 0..SLOT_COUNT {
            assert_eq!(decode_active_slot(n as f64), Some(n as u8));
        }
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.5, 2.9, SLOT_COUNT as f64] {
            assert_eq!(decode_active_slot(bad), None);
        }
        let now = Instant::now();
        let recent = Some(now - Duration::from_millis(100));
        assert!(!slot_observation_due(OpState::Idle, OpState::Idle, recent, now));
        assert!(slot_observation_due(OpState::TempSelect, OpState::Idle, recent, now));
        assert!(slot_observation_due(OpState::Idle, OpState::TempSelect, recent, now));
        assert!(slot_observation_due(OpState::Idle, OpState::Idle,
            Some(now - Duration::from_millis(1200)), now));
        assert!(!slot_observation_due(OpState::Active, OpState::Idle, None, now));
    }

    #[tokio::test]
    async fn external_flash_slot_cycle_updates_live_and_select_is_readback_verified() {
        let store = Store::load_in_memory();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        for family in [Family::Peak, Family::Proxy] {
            let dev = PuffcoDevice::open(virtual_link(family, "Physical slot observation fixture")).await.unwrap();
            host.dev = Some(dev.clone());
            host.profiles = host.load_profiles(&dev).await;
            host.active_slot = Some(0);
            dev.select_slot(1).await.unwrap();
            host.last_slot_observation_at = None;
            host.read_live(&dev, &|| false).await.unwrap();
            assert_eq!(host.active_slot, Some(1));
            assert_eq!(host.live.target_f, host.profiles[1].temp_f);
            for slot in [2, 3, 0, 1] {
                host.handle_op(Op::SelectSlot { slot }).await.unwrap();
                assert_eq!(host.active_slot, Some(slot));
                assert_eq!(host.read_active_slot(&dev).await, Some(slot));
                let profile = &host.profiles[slot as usize];
                assert_eq!(host.live.target_f, profile.temp_f);
                assert_eq!(host.live.planned_s, profile.duration_s);
            }
            host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
        }
    }

    struct SlotFeedbackRecordingLink {
        inner: Arc<dyn crate::link::Link>,
        writes: StdMutex<Vec<Vec<u8>>>,
    }

    #[async_trait::async_trait]
    impl crate::link::Link for SlotFeedbackRecordingLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            use crate::protocol::{OP_WRITE_SHORT, OP_FILE_WRITE, OP_UNLINK};
            if matches!(packet.get(2), Some(&OP_WRITE_SHORT) | Some(&OP_FILE_WRITE) | Some(&OP_UNLINK)) {
                self.writes.lock().unwrap().push(packet.clone());
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn confirmed_slot_change_does_not_duplicate_unverified_firmware_feedback() {
        use crate::protocol::{write_short_payload, OP_WRITE_SHORT};
        for family in [Family::Peak, Family::Proxy] {
            let store = Store::load_in_memory();
            let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
            let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
            let link = Arc::new(SlotFeedbackRecordingLink {
                inner: virtual_link(family, "Slot feedback fixture"),
                writes: StdMutex::new(Vec::new()),
            });
            let dev = PuffcoDevice::open(link.clone()).await.unwrap();
            host.dev = Some(dev.clone());
            host.profiles = host.load_profiles(&dev).await;
            dev.select_slot(0).await.unwrap();
            host.active_slot = Some(0);
            host.read_live(&dev, &|| false).await.unwrap();
            link.writes.lock().unwrap().clear();

            host.handle_op(Op::SelectSlot { slot: 1 }).await.unwrap();
            assert_eq!(host.active_slot, Some(1));
            let writes = std::mem::take(&mut *link.writes.lock().unwrap());
            assert_eq!(writes.len(), 1, "one slot write, no mode, preview, lantern or profile mutation");
            assert_eq!(writes[0][2], OP_WRITE_SHORT);
            assert_eq!(&writes[0][3..], write_short_payload("/p/app/hcs", 0, &[1]).as_slice());

            // A physical-side selection is an observation, never a command to
            // repeat the device's own feedback or mutate its active lights.
            dev.select_slot(2).await.unwrap();
            link.writes.lock().unwrap().clear();
            host.last_slot_observation_at = None;
            host.read_live(&dev, &|| false).await.unwrap();
            assert_eq!(host.active_slot, Some(2));
            assert!(link.writes.lock().unwrap().is_empty());
            host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
        }
    }

    #[test]
    fn legacy_live_telemetry_deserializes_without_cadence() {
        let mut json = serde_json::to_value(LiveTelemetry::default()).unwrap();
        json.as_object_mut().unwrap().remove("temp_cadence");
        let legacy: LiveTelemetry = serde_json::from_value(json).unwrap();
        assert_eq!(legacy.temp_cadence, None);
    }

    #[tokio::test]
    async fn queued_control_defers_only_optional_due_reads_until_idle_queue() {
        let store = test_store();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let dev = PuffcoDevice::open(virtual_link(Family::Peak, "Queued-control poll fixture")).await.unwrap();
        host.dev = Some(dev.clone());
        host.device_info = Some(DeviceInfo { is_demo: true, ..Default::default() });
        host.profiles = host.load_profiles(&dev).await;
        host.poll_tick(&|| true).await;
        assert!(host.last_diag_ms > 1, "first diagnostic batch is mandatory");
        assert!(host.live.temp_cadence.is_some());
        assert_eq!(host.live.state, OpState::Idle);
        // Both periodic batches are now overdue. A command arriving after
        // mandatory telemetry must preserve their due timestamps.
        host.last_diag_ms = 1;
        host.last_slow_ms = 1;
        dev.select_slot(2).await.unwrap();
        host.last_slot_observation_at = None;
        host.poll_tick(&|| true).await;
        assert_eq!(host.active_slot, Some(2), "physical profile observation remains mandatory");
        assert_eq!(host.live.target_f, host.profiles[2].temp_f);
        assert!(!host.live.stale);
        assert_eq!(host.last_diag_ms, 1);
        assert_eq!(host.last_slow_ms, 1);
        host.poll_tick(&|| false).await;
        assert!(host.last_diag_ms > 1, "deferred diagnostic stays due");
        assert!(host.last_slow_ms > 1, "deferred slow refresh stays due");
        host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
    }

    #[tokio::test]
    async fn pending_start_uses_hot_cadence_and_defers_periodic_reads_only() {
        for family in [Family::Peak, Family::Proxy] {
            let store = Store::load_in_memory();
            let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
            let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
            let dev = PuffcoDevice::open(virtual_link(family, "Pending start cadence fixture")).await.unwrap();
            host.dev = Some(dev.clone());
            host.settings.emergency_cutoff = true;
            host.device_info = Some(DeviceInfo { family, is_demo: true, ..Default::default() });
            host.connection.status = ConnStatus::Connected;
            let initial = (*host.temp_display_tx.borrow()).cut();
            host.temp_display_tx.send_replace(initial);
            host.live.temp_display_epoch = initial.epoch();
            assert_eq!(host.poll_interval(), Duration::from_millis(POLL_IDLE_MS));

            // Represent a prior request awaiting firmware observation, without
            // issuing a heat command even to the virtual device.
            host.pending_start = Some(StartHint { slot: 0, profile_name: "fixture".into(),
                planned_s: 45., curve: None, at_ms: now_ms() });
            host.last_diag_ms = 0;
            host.last_slow_ms = 1;
            assert_eq!(host.poll_interval(), Duration::from_millis(POLL_HEATING_MS));
            host.poll_tick(&|| false).await;
            assert_eq!(host.live.state, OpState::Idle);
            assert!(host.pending_start.is_some());
            assert!(!host.live.stale);
            assert!(host.last_diag_ms > 1, "initial diagnostic batch is mandatory");
            assert_eq!(host.last_slow_ms, 1, "periodic info stays due");
            assert_eq!(host.poll_interval(), Duration::from_millis(POLL_HEATING_MS));

            // An overdue optional batch must not occupy the Host while the
            // start remains unobserved. Mandatory temperature/state/secondary
            // continue to produce real samples on every pass.
            let previous_sequence = host.live.temp_display_sequence.unwrap();
            host.last_diag_ms = 1;
            host.poll_tick(&|| false).await;
            assert_eq!(host.live.temp_display_sequence, Some(previous_sequence + 1));
            assert_eq!(host.live.state, OpState::Idle);
            assert!(!host.live.stale);
            assert_eq!(host.live.heater_raw_status, HeaterRawStatus::Measured);
            assert!(host.pending_start.is_some());
            assert_eq!(host.last_diag_ms, 1);
            assert_eq!(host.last_slow_ms, 1);
            assert_eq!(host.poll_interval(), Duration::from_millis(POLL_HEATING_MS));

            // The existing expiry is not shortened by faster polling. Once
            // reached and idle is actually re-observed, resume the idle
            // cadence and both overdue periodic refreshes.
            host.pending_start.as_mut().unwrap().at_ms = now_ms().saturating_sub(START_HINT_MAX_MS + 1);
            host.poll_tick(&|| false).await;
            assert!(host.pending_start.is_none());
            assert_eq!(host.poll_interval(), Duration::from_millis(POLL_IDLE_MS));
            host.poll_tick(&|| false).await;
            assert!(host.last_diag_ms > 1);
            assert!(host.last_slow_ms > 1);
            host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
        }
    }

    struct PollStateOverrideLink {
        inner: Arc<dyn crate::link::Link>,
        state_override: AtomicU32,
        state_seq: AtomicU32,
        stop_requests: AtomicU32,
    }

    #[async_trait::async_trait]
    impl crate::link::Link for PollStateOverrideLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            use crate::protocol::{OP_READ_SHORT, OP_WRITE_SHORT, WRITE_FLAG_TRUNCATE, write_short_payload};
            if packet.get(2) == Some(&OP_READ_SHORT)
                && packet.get(7..) == Some(b"/p/app/stat/id".as_slice())
                && self.state_override.load(Ordering::Relaxed) <= u32::from(u8::MAX)
            {
                let seq = u16::from_le_bytes([packet[0], packet[1]]);
                self.state_seq.store(u32::from(seq), Ordering::Relaxed);
            }
            if packet.get(2) == Some(&OP_WRITE_SHORT)
                && packet.get(3..) == Some(write_short_payload("/p/app/mc", WRITE_FLAG_TRUNCATE, &[8]).as_slice())
            {
                self.stop_requests.fetch_add(1, Ordering::Relaxed);
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> {
            let mut packet = self.inner.recv().await?;
            if packet.len() >= 3 && packet[2] == 0
                && u32::from(u16::from_le_bytes([packet[0], packet[1]])) == self.state_seq.load(Ordering::Relaxed)
            {
                let state = self.state_override.load(Ordering::Relaxed);
                if let Ok(state) = u8::try_from(state) {
                    packet.truncate(3);
                    packet.push(state);
                }
                self.state_seq.store(u32::MAX, Ordering::Relaxed);
            }
            Ok(packet)
        }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn unknown_poll_state_during_active_or_pending_session_is_stale_not_idle() {
        for pending in [false, true] {
            let store = Store::load_in_memory();
            let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
            let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
            let link = Arc::new(PollStateOverrideLink {
                inner: virtual_link(Family::Peak, "Unknown state fixture"),
                state_override: AtomicU32::new(u32::MAX),
                state_seq: AtomicU32::new(u32::MAX), stop_requests: AtomicU32::new(0),
            });
            let dev = PuffcoDevice::open(link.clone()).await.unwrap();
            host.dev = Some(dev.clone());
            host.settings.emergency_cutoff = true;
            host.connection.status = ConnStatus::Connected;
            let initial = (*host.temp_display_tx.borrow()).cut();
            host.temp_display_tx.send_replace(initial);
            host.live.temp_display_epoch = initial.epoch();
            host.poll_tick(&|| false).await;
            assert_eq!(host.live.state, OpState::Idle);
            assert!(!host.live.stale);
            let sequence = host.live.temp_display_sequence;
            let previous_ms = host.live.updated_ms;
            if pending {
                host.pending_start = Some(StartHint { slot: 0, profile_name: "fixture".into(),
                    planned_s: 45., curve: None, at_ms: previous_ms });
            } else {
                // No real or virtual heat command: represent the prior hot observation only.
                host.live.state = OpState::Active;
                host.live.heating = true;
                host.timed_plan_s = Some(60.);
            }
            // Official initialization state is not proof of idle.
            link.state_override.store(0, Ordering::Relaxed);
            host.poll_tick(&|| false).await;
            assert!(host.live.stale);
            assert_eq!(host.live.updated_ms, previous_ms);
            assert_eq!(host.live.temp_display_sequence, sequence);
            assert_eq!(host.temp_display_tx.borrow().sequence(), sequence);
            assert_eq!(host.poll_fails, 1);
            assert_eq!(host.pending_start.is_some(), pending);
            assert_eq!(host.live.heating, !pending);
            if !pending { assert_eq!(host.timed_plan_s, Some(60.)); }
            assert_eq!(link.stop_requests.load(Ordering::Relaxed), 1);
            host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
        }
    }

    #[tokio::test]
    async fn unknown_idle_poll_preserves_state_uses_failure_grace_and_recovers() {
        for family in [Family::Peak, Family::Proxy] {
            let store = Store::load_in_memory();
            let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
            let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
            let link = Arc::new(PollStateOverrideLink {
                inner: virtual_link(family, "Idle Unknown state fixture"),
                state_override: AtomicU32::new(u32::MAX),
                state_seq: AtomicU32::new(u32::MAX), stop_requests: AtomicU32::new(0),
            });
            let dev = PuffcoDevice::open(link.clone()).await.unwrap();
            host.dev = Some(dev.clone());
            host.settings.emergency_cutoff = true;
            host.connection.status = ConnStatus::Connected;
            let initial = (*host.temp_display_tx.borrow()).cut();
            host.temp_display_tx.send_replace(initial);
            host.live.temp_display_epoch = initial.epoch();
            host.poll_tick(&|| false).await;
            assert_eq!(host.live.state, OpState::Idle);
            let updated_ms = host.live.updated_ms;
            let sequence = host.live.temp_display_sequence;
            link.state_override.store(0, Ordering::Relaxed);
            host.poll_tick(&|| false).await;
            assert!(host.live.stale);
            assert_eq!(host.live.state, OpState::Idle);
            assert_eq!(host.live.updated_ms, updated_ms);
            assert_eq!(host.live.temp_display_sequence, sequence);
            assert_eq!(host.poll_fails, 1);
            assert!(host.poll_fail_since.is_some());
            assert_eq!(host.poll_failure_grace_ms(), POLL_FAIL_IDLE_GRACE_MS);
            assert_eq!(host.connection.status, ConnStatus::Connected, "initial ambiguity retains current owner");
            assert_eq!(link.stop_requests.load(Ordering::Relaxed), 0);

            // Known sleep/off answers are not link failures and must not be
            // classified like the unverified initialization/unknown state.
            for (raw, expected) in [(4, OpState::Sleep), (3, OpState::Off), (5, OpState::Idle)] {
                link.state_override.store(raw, Ordering::Relaxed);
                host.poll_tick(&|| false).await;
                assert_eq!(host.live.state, expected);
                assert!(!host.live.stale);
                assert_eq!(host.poll_fails, 0);
                assert!(host.poll_fail_since.is_none());
                assert_eq!(link.stop_requests.load(Ordering::Relaxed), 0);
            }
            // A subsequent persistent Unknown must exhaust the existing idle
            // grace and retire without reconnecting an unremembered device.
            host.connection.device_id = Some("unremembered-unknown-fixture".into());
            link.state_override.store(0, Ordering::Relaxed);
            host.poll_tick(&|| false).await;
            host.poll_fails = 2;
            host.poll_fail_since = Some(Instant::now() - Duration::from_millis(POLL_FAIL_IDLE_GRACE_MS));
            host.poll_tick(&|| false).await;
            assert!(host.dev.is_none());
            assert_eq!(host.connection.status, ConnStatus::Error);
            assert!(host.recovery.is_none() && !host.scan.scanning);
            assert_eq!(link.stop_requests.load(Ordering::Relaxed), 0);
        }
    }

    struct RejectWakeLink { inner: Arc<dyn crate::link::Link> }

    #[async_trait::async_trait]
    impl crate::link::Link for RejectWakeLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            use crate::protocol::{OP_WRITE_SHORT, WRITE_FLAG_TRUNCATE, write_short_payload};
            if packet.get(2) == Some(&OP_WRITE_SHORT)
                && packet.get(3..) == Some(write_short_payload("/p/app/mc", WRITE_FLAG_TRUNCATE, &[2]).as_slice())
            {
                return Err(CoreError::Ble("synthetic Wake transport failure".into()));
            }
            self.inner.send(packet).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn successful_wake_clears_intentional_sleep_but_failed_wake_retains_it() {
        for family in [Family::Peak, Family::Proxy] {
            for rejects_wake in [false, true] {
                let store = Store::load_in_memory();
                let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
                let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
                let inner = virtual_link(family, "Intentional Wake fixture");
                let link: Arc<dyn crate::link::Link> = if rejects_wake { Arc::new(RejectWakeLink { inner }) } else { inner };
                let dev = PuffcoDevice::open(link).await.unwrap();
                host.dev = Some(dev);
                host.intentional_sleep = true;
                assert_eq!(host.handle_op(Op::Wake).await.is_err(), rejects_wake);
                assert_eq!(host.intentional_sleep, rejects_wake);
                host.drop_device(ConnStatus::Disconnected, "fixture done".into()).await;
            }
        }
    }

    #[tokio::test]
    async fn timed_start_retains_matching_plan_through_delayed_idle_and_unrecorded_heating() {
        for family in [Family::Peak, Family::Proxy] {
            let store = Store::load_in_memory();
            let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
            let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
            let link = Arc::new(PollStateOverrideLink {
                inner: virtual_link(family, "Delayed timed start fixture"),
                state_override: AtomicU32::new(u32::MAX),
                state_seq: AtomicU32::new(u32::MAX), stop_requests: AtomicU32::new(0),
            });
            let dev = PuffcoDevice::open(link.clone()).await.unwrap();
            let profile = dev.read_profile_verified(0).await.unwrap();
            host.dev = Some(dev.clone());
            host.settings.auto_record = false;
            host.settings.emergency_cutoff = true;
            host.connection = ConnectionInfo { status: ConnStatus::Connected, detail: String::new(),
                device_id: Some("virtual-timed-plan".into()) };
            host.device_info = Some(DeviceInfo { serial: dev.identity.serial.clone(), family, is_demo: false,
                ..Default::default() });
            host.profiles[0] = profile.clone();
            host.active_slot = Some(0);
            let initial = (*host.temp_display_tx.borrow()).cut();
            host.temp_display_tx.send_replace(initial);
            host.live.temp_display_epoch = initial.epoch();
            host.poll_tick(&||false).await;
            assert_eq!(host.live.state, OpState::Idle);
            let planned = 90.0;
            assert_ne!(planned, profile.duration_s);
            host.handle_op(Op::StartTimed { slot: Some(0), duration_s: planned }).await.unwrap();
            assert_eq!(host.timed_plan_s, Some(planned));
            assert!(dev.read_state().await.unwrap().is_heating(), "in-process virtual start only");

            // Inject a delayed idle reply, exactly matching its sequence. The
            // accepted temporary duration must survive that non-heating sample.
            link.state_override.store(5, Ordering::Relaxed);
            host.poll_tick(&||false).await;
            assert_eq!(host.live.state, OpState::Idle);
            assert_eq!(host.timed_plan_s, Some(planned));
            assert!(host.pending_start.is_some());
            assert_eq!(host.live.planned_s, planned);
            link.state_override.store(u32::MAX, Ordering::Relaxed);
            host.poll_tick(&||false).await;
            assert!(host.live.heating);
            assert!(host.pending_start.is_none());
            assert!(host.rec.is_none(), "recording disabled");
            host.poll_tick(&||false).await;
            assert_eq!(host.live.planned_s, planned);
            assert_eq!(host.timed_plan_s, Some(planned));

            // An externally ended virtual session restores the flash duration.
            dev.stop_session().await.unwrap();
            host.poll_tick(&||false).await;
            assert!(!host.live.heating);
            assert!(host.timed_plan_s.is_none());
            assert_eq!(host.live.planned_s, profile.duration_s);

            let hint = |at_ms| StartHint { slot: 0, profile_name: profile.name.clone(),
                planned_s: planned, curve: None, at_ms };
            // A different hint must not inherit an accepted timed duration.
            host.timed_plan_s = Some(planned + 1.0);
            host.pending_start = Some(hint(now_ms()));
            host.poll_tick(&||false).await;
            assert!(host.timed_plan_s.is_none());
            assert!(host.pending_start.is_some());

            // Confirmed idle at expiry retires both the hint and its duration.
            host.timed_plan_s = Some(planned);
            host.pending_start = Some(hint(now_ms().saturating_sub(START_HINT_MAX_MS + 1)));
            host.poll_tick(&||false).await;
            assert!(host.pending_start.is_none());
            assert!(host.timed_plan_s.is_none());
            assert_eq!(host.live.planned_s, profile.duration_s);

            // Scoped Stop uses the existing immediate abort handler. The
            // fixture's transport is virtual even with matching scope metadata.
            host.timed_plan_s = Some(planned);
            host.pending_start = Some(hint(now_ms()));
            let device = PhysicalDeviceScope::from_parts(&host.connection, host.device_info.as_ref(),
                false, host.live.temp_display_epoch).unwrap();
            let stop = PhysicalControlScope::new(device, PhysicalControlGuard::EmergencyStop, host.live.updated_ms);
            host.admit_control_scope(&stop, &Op::Stop).await.unwrap();
            host.handle_op(Op::Stop).await.unwrap();
            assert!(host.pending_start.is_none());
            assert!(host.timed_plan_s.is_none());
            host.timed_plan_s = Some(planned);
            host.pending_start = Some(hint(now_ms()));
            host.drop_device(ConnStatus::Disconnected, "Fixture done".into()).await;
            assert!(host.pending_start.is_none());
            assert!(host.timed_plan_s.is_none());
        }
    }

    #[tokio::test]
    async fn simulator_temperature_cadence_is_observed_and_cleared_on_drop() {
        let store = test_store();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let device = PuffcoDevice::open(virtual_link(Family::Peak, "Cadence test")).await.unwrap();
        host.dev = Some(device);
        // Diagnostic cadence does not affect the active governor or poll delay.
        assert_eq!(host.poll_interval(), Duration::from_millis(POLL_IDLE_MS));
        host.poll_tick(&|| false).await;
        let first = host.live.temp_cadence.clone().expect("temperature read");
        assert!(first.received_unix_ms > 0);
        assert_eq!(first.sample_interval_ms, None);
        assert!(first.read_batch_ms >= first.temp_request_ms);
        assert!(first.poll_cycle_ms.unwrap() >= first.read_batch_ms);
        host.poll_tick(&|| false).await;
        let second = host.live.temp_cadence.clone().expect("second temperature read");
        assert!(second.sample_interval_ms.is_some());
        assert!(second.read_batch_ms >= second.temp_request_ms);
        assert!(second.poll_cycle_ms.unwrap() >= second.read_batch_ms);
        host.drop_device(ConnStatus::Disconnected, "Test complete".into()).await;
        assert_eq!(host.live.temp_cadence, None);
        assert_eq!(host.last_temp_sample_at, None);
    }

    // Explicitly stop one OPTIONAL read on an in-process link to show that
    // early presentation precedes the unchanged full-poll commit.
    struct PreviewGateLink {
        inner: Arc<dyn crate::link::Link>,
        gated: std::sync::atomic::AtomicBool,
        reached: tokio::sync::Notify,
        release: tokio::sync::Notify,
    }

    #[async_trait::async_trait]
    impl crate::link::Link for PreviewGateLink {
        async fn send(&self, data: Vec<u8>) -> Result<(), CoreError> {
            // Lorax frame: seq(2), opcode(1), read offset(2), max len(2), path.
            if data.get(2) == Some(&crate::protocol::OP_READ_SHORT)
                && data.get(7..) == Some(b"/p/app/htr/tcmd".as_slice())
                && self.gated.swap(false, Ordering::Relaxed)
            {
                self.reached.notify_one();
                self.release.notified().await;
            }
            self.inner.send(data).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
        async fn disconnect(&self) { self.inner.disconnect().await; }
    }

    #[tokio::test]
    async fn early_preview_precedes_optional_read_and_never_precommits_full_state() {
        let store = test_store();
        let (tx, snap_rx) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let gate = Arc::new(PreviewGateLink {
            inner: virtual_link(Family::Peak, "Display preview test"),
            gated: std::sync::atomic::AtomicBool::new(true),
            reached: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        });
        host.dev = Some(PuffcoDevice::open(gate.clone()).await.unwrap());
        host.connection.status = ConnStatus::Connected;
        let initial = (*host.temp_display_tx.borrow()).cut();
        host.temp_display_tx.send_replace(initial);
        host.live.temp_display_epoch = initial.epoch();
        host.publish();
        let preview_rx = host.temp_display_tx.subscribe();
        let task = tokio::spawn(async move { host.poll_tick(&|| false).await; host.publish(); host });
        tokio::time::timeout(Duration::from_secs(2), gate.reached.notified()).await.unwrap();

        // OPTIONAL heater_cmd transport is held; temperature/state already passed.
        let preview = preview_rx.borrow().visible(true, initial.epoch(), None, Instant::now())
            .expect("temperature preview before optional read");
        assert_eq!(preview.sequence, 1);
        assert!(preview.temp_f.is_finite() && preview.temp_f != 0.0);
        let before = snap_rx.borrow().clone();
        assert_eq!(before.live.temp_display_sequence, None);
        assert_eq!(before.live.temp_f, 0.0);
        assert_eq!(before.live.temp_cadence, None);

        gate.release.notify_one();
        let mut host = tokio::time::timeout(Duration::from_secs(3), task).await.unwrap().unwrap();
        let committed = snap_rx.borrow().clone();
        assert_eq!(committed.live.temp_display_sequence, Some(preview.sequence));
        assert_eq!(committed.live.temp_f, preview.temp_f);
        assert_eq!(host.live.temp_f, preview.temp_f);
        host.drop_device(ConnStatus::Disconnected, "Preview test complete".into()).await;
        assert!(preview_rx.borrow().visible(true, initial.epoch(), Some(preview.sequence), Instant::now()).is_none());
    }

    fn scan_fixture(id: &str, hint: &str) -> ScannedDevice {
        ScannedDevice { id:id.into(), name:"Fixture".into(), address:String::new(), rssi:None,
            is_puffco: hint != "carta", hint:hint.into(), model_label:None, services:vec![] }
    }

    #[tokio::test]
    async fn discovered_connect_interrupts_full_scan_but_waits_for_radio_stop() {
        let store = Store::load_in_memory();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let selected = scan_fixture("selected", "lorax");
        host.scan.bluetooth_on = true;
        host.scan.scanning = true;
        host.scan.devices = vec![selected.clone()];
        host.scan_generation = 1;
        let (cancel, mut rx) = watch::channel(false);
        let (stop_started, stopped) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        let final_devices = vec![selected.clone()];
        let join = tokio::spawn(async move {
            tokio::select! {
                _ = rx.changed() => { assert!(*rx.borrow()); }
                _ = tokio::time::sleep(Duration::from_secs(6)) => panic!("full scan should be interrupted"),
            }
            let _ = stop_started.send(());
            release_rx.await.unwrap();
            Ok(final_devices)
        });
        host.scan_task = Some(ScanTask { generation:1, cancel, join });
        {
            let connect = host.prepare_discovered_connect("selected");
            tokio::pin!(connect);
            tokio::select! {
                early = &mut connect => panic!("connect admitted before radio stop: {early:?}"),
                stopped = stopped => stopped.unwrap(),
                _ = tokio::time::sleep(Duration::from_secs(1)) => panic!("connect did not cancel discovery promptly"),
            }
            assert!(tokio::time::timeout(Duration::from_millis(20), &mut connect).await.is_err());
            release.send(()).unwrap();
            tokio::time::timeout(Duration::from_secs(1), &mut connect).await.unwrap().unwrap();
        }
        assert!(!host.scan.scanning && host.scan_task.is_none());
        assert_eq!(host.scan.devices, vec![selected.clone()]);
        assert!(!host.accept_scan_update(1, vec![scan_fixture("stale","lorax")]));
        assert!(!host.accept_scan_done(1, Ok(vec![scan_fixture("stale","lorax")])));
        assert_eq!(host.scan.devices, vec![selected.clone()]);
        // A new scan's visible rows must survive old task events.
        let (cancel, _rx) = watch::channel(false);
        let join = tokio::spawn(async { Ok(Vec::<ScannedDevice>::new()) });
        host.scan_generation = 2;
        host.scan.scanning = true;
        host.scan_task = Some(ScanTask { generation:2, cancel, join });
        let newer = scan_fixture("newer","carta");
        assert!(host.accept_scan_update(2, vec![newer.clone()]));
        assert!(!host.accept_scan_done(1, Ok(vec![selected])));
        assert_eq!(host.scan.devices, vec![newer]);
        assert!(host.scan.scanning);
    }

    #[tokio::test]
    async fn discovered_connect_revalidates_when_scan_done_wins_before_click() {
        let store = Store::load_in_memory();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        host.scan.bluetooth_on = true;
        let selected = scan_fixture("selected", "lorax");
        host.scan.devices = vec![selected.clone()];
        assert!(host.prepare_discovered_connect("selected").await.is_err(),
            "registry-like row without a current scan witness cannot admit picker connect");
        host.scan.scanning = true;
        let (cancel, _rx) = watch::channel(false);
        let join = tokio::spawn(async { Ok(Vec::<ScannedDevice>::new()) });
        host.scan_task = Some(ScanTask { generation:1, cancel, join });
        // ScanDone wins the Host actor race and invalidates the original row.
        assert!(host.accept_scan_done(1, Ok(vec![scan_fixture("other", "lorax")])));
        assert!(!host.scan.scanning);
        assert!(host.prepare_discovered_connect("selected").await.is_err());
        // Preserve legacy direct-ID preparation for explicitly authorized API
        // callers; the actual registry/transport verification still happens later.
        assert!(host.prepare_manual_connect("selected").await.is_ok());
        host.scan.devices = vec![scan_fixture("selected", "legacy")];
        assert!(host.prepare_discovered_connect("selected").await.is_err());
        host.scan.devices = vec![selected.clone(), selected.clone()];
        assert!(host.prepare_discovered_connect("selected").await.is_err());
        host.scan.devices = vec![selected];
        assert!(host.prepare_discovered_connect("selected").await.is_ok());
        host.scan.error = Some("fixture failure".into());
        assert!(host.prepare_discovered_connect("selected").await.is_err());
    }

    #[tokio::test]
    async fn connect_rejects_ambiguous_rows_and_unconfirmed_scan_stop() {
        let store = Store::load_in_memory();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        host.scan.bluetooth_on = true;
        host.scan.scanning = true;
        let selected = scan_fixture("selected", "lorax");
        host.scan.devices = vec![selected.clone(), selected.clone()];
        let (cancel,mut rx) = watch::channel(false);
        let join = tokio::spawn(async move {
            rx.changed().await.unwrap();
            Err(CoreError::Ble("fixture stop failed".into()))
        });
        host.scan_task = Some(ScanTask { generation:1, cancel, join });
        assert!(host.prepare_manual_connect("selected").await.is_err());
        assert!(!*host.scan_task.as_ref().unwrap().cancel.borrow(), "ambiguous selection must not cancel discovery");
        host.scan.devices.pop();
        assert!(host.prepare_manual_connect("unknown").await.is_err());
        assert!(host.prepare_manual_connect("selected").await.is_err(), "stop error cannot admit connect");
        assert!(!host.scan.scanning && host.scan_task.is_none());
        assert!(host.scan.error.is_some());
        assert!(host.connection.status != ConnStatus::Connecting);
        assert!(host.prepare_manual_connect("selected").await.is_err(), "a second request cannot bypass uncertain radio stop");
    }

    #[tokio::test]
    async fn startup_connect_only_matches_saved_id_once() {
        let store = test_store();
        let file = store.path().to_owned();
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        assert!(host.handle_op(Op::RememberDevice(true)).await.is_err());
        host.connection.device_id = Some("preferred".into());
        host.device_info = Some(DeviceInfo { name: "Peak".into(), ..Default::default() });
        host.handle_op(Op::RememberDevice(true)).await.unwrap();
        assert_eq!(Store::load(file.clone()).data.settings.startup_device.unwrap().id, "preferred");
        let device = |id: &str| ScannedDevice { id: id.into(), name: "Peak".into(), address: String::new(),
            rssi: None, is_puffco: true, hint: String::new(), model_label: None, services: vec![] };
        host.scan.devices = vec![device("different")];
        host.startup_pending = Some("preferred".into());
        assert_eq!(host.startup_target(), None);
        host.scan.devices.push(device("preferred"));
        assert_eq!(host.startup_target(), None);
        host.startup_pending = Some("preferred".into());
        assert_eq!(host.startup_target().as_deref(), Some("preferred"));
        assert_eq!(host.startup_target(), None);
        host.scan.devices.push(device("preferred"));
        host.startup_pending = Some("preferred".into());
        assert_eq!(host.startup_target(), None, "ambiguous scan cannot auto-connect");
        host.scan.devices.pop();
        host.startup_pending = Some("preferred".into());
        host.recovery = Some(("preferred".into(), 1));
        host.handle_op(Op::Disconnect).await.unwrap();
        assert!(host.recovery.is_none());
        assert_eq!(host.startup_target(), None);
        host.handle_op(Op::RememberDevice(false)).await.unwrap();
        assert!(Store::load(file.clone()).data.settings.startup_device.is_none());
        host.retry_link("preferred".into(), 2).await;
        assert_eq!(host.connection.status, ConnStatus::Disconnected);
        assert!(host.recovery.is_none());
        assert!(!host.scan.scanning, "forgotten target cannot start another scan");
        let _ = std::fs::remove_file(file);
    }

    #[tokio::test]
    async fn automatic_connect_scope_requires_exact_current_consent_and_a_unique_supported_candidate() {
        let mut store = Store::load_in_memory();
        store.data.settings.startup_device = Some(crate::store::StartupDevice {
            id: "preferred".into(), name: "Remembered".into(),
        });
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        let device = |id: &str, hint: &str, is_puffco| ScannedDevice {
            id: id.into(), name: "Fixture".into(), address: String::new(), rssi: None,
            is_puffco, hint: hint.into(), model_label: None, services: vec![],
        };
        // Stale startup ID cannot scan, even though a different saved device exists.
        assert!(host.handle_op(Op::StartupScanFor { expected_id: "old-id".into() }).await.is_err());
        assert!(!host.scan.scanning);
        // Unremembered loss must not open a scan, even if it was most recently connected.
        host.retry_link("other-id".into(), 2).await;
        assert!(host.recovery.is_none() && !host.scan.scanning);
        host.scan.devices = vec![device("preferred", "legacy", true)];
        assert!(!host.scanned_remembered_target("preferred"));
        host.scan.devices = vec![device("preferred", "carta", false)];
        assert!(!host.scanned_remembered_target("preferred"));
        host.scan.devices = vec![device("preferred", "lorax", true)];
        assert!(host.scanned_remembered_target("preferred"));
        host.scan.devices.push(device("preferred", "unknown", false));
        assert!(!host.scanned_remembered_target("preferred"));
        host.scan.devices.pop();
        // If preferences changed between scan request and scan completion,
        // neither the old nor new target may be automatically connected.
        host.startup_pending = Some("preferred".into());
        host.settings.startup_device.as_mut().unwrap().id = "new-id".into();
        host.scan.devices.push(device("new-id", "lorax", true));
        assert_eq!(host.startup_target(), None);
        assert!(host.startup_pending.is_none());
        // Existing user discovery must never become automatic just because a
        // link was lost while the scan was running. No BLE operation here.
        host.scan.scanning = true;
        host.retry_link("new-id".into(), 2).await;
        assert!(host.recovery.is_none());
        assert!(host.scan.scanning);
        assert!(host.handle_op(Op::StartupScanFor { expected_id: "new-id".into() }).await.is_err());
        // Two exhausted attempts terminate without initiating another scan.
        host.scan.scanning = false;
        host.retry_link("new-id".into(), 0).await;
        assert_eq!(host.connection.status, ConnStatus::Error);
        assert!(host.recovery.is_none() && !host.scan.scanning);
    }

    #[tokio::test]
    async fn cancellation_is_target_scoped_and_converts_existing_scan_to_manual_discovery() {
        let mut store = Store::load_in_memory();
        store.data.settings.startup_device = Some(crate::store::StartupDevice {
            id: "remembered".into(), name: "Fixture".into(),
        });
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        host.startup_pending = Some("remembered".into());
        host.scan.scanning = true;
        host.set_connection(ConnStatus::Connecting, "fixture auto scan");
        assert!(host.build_snapshot().scan.auto_connecting);
        assert!(host.handle_op(Op::CancelAutoConnect { expected_id: "other".into() }).await.is_err());
        assert!(host.build_snapshot().scan.auto_connecting);
        host.handle_op(Op::CancelAutoConnect { expected_id: "remembered".into() }).await.unwrap();
        assert!(!host.build_snapshot().scan.auto_connecting);
        assert!(host.scan.scanning, "already-started discovery is not aborted");
        assert_eq!(host.connection.status, ConnStatus::Disconnected);
        assert_eq!(host.startup_target(), None);
        assert!(host.handle_op(Op::CancelAutoConnect { expected_id: "remembered".into() }).await.is_err());
        // Explicit Scan remains manual even when interrupting an automatic
        // recovery scan. op_scan early returns so the test never accesses BLE.
        host.recovery = Some(("remembered".into(), 1));
        host.set_connection(ConnStatus::Connecting, "fixture reconnect scan");
        host.handle_op(Op::Scan).await.unwrap();
        assert!(host.recovery.is_none() && host.scan.scanning);
        assert!(!host.build_snapshot().scan.auto_connecting);
        // Forget clears the pending automatic intent even if scan completion
        // will arrive later. In-memory fixture settings never touch disk.
        host.recovery = Some(("remembered".into(), 1));
        host.set_connection(ConnStatus::Connecting, "fixture reconnect scan");
        host.handle_op(Op::RememberDevice(false)).await.unwrap();
        assert!(host.settings.startup_device.is_none());
        assert!(host.recovery.is_none());
        assert!(!host.build_snapshot().scan.auto_connecting);
        assert_eq!(host.connection.status, ConnStatus::Disconnected);
    }

    #[tokio::test]
    async fn remember_decisions_are_per_serial_without_forgetting_another_saved_target() {
        let mut store = Store::load_in_memory();
        store.data.settings.last_device_serial = Some("older".into());
        let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
        let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
        host.connection.status = ConnStatus::Connected;
        host.connection.device_id = Some("A".into());
        host.device_info = Some(DeviceInfo { name: "Fixture A".into(), serial: "serial-A".into(), ..Default::default() });
        host.handle_op(Op::RememberDevice(true)).await.unwrap();
        host.connection.device_id = Some("B".into());
        host.device_info.as_mut().unwrap().serial = "serial-B".into();
        host.handle_op(Op::RememberDevice(false)).await.unwrap();
        assert_eq!(host.settings.startup_device.as_ref().unwrap().id, "A");
        assert!(host.settings.remember_decided_serials.contains("older"));
        assert!(host.settings.remember_decided_serials.contains("serial-A"));
        assert!(host.settings.remember_decided_serials.contains("serial-B"));
        assert_eq!(host.with_store(|s| s.data.settings.remember_decided_serials.clone()), host.settings.remember_decided_serials);
    }

    async fn wait_for(engine: &Engine, secs: u64, mut pred: impl FnMut(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let s = engine.snapshot();
            if pred(&s) {
                return (*s).clone();
            }
            if Instant::now() > deadline {
                panic!("timed out waiting; snapshot: conn={:?} live={:?} session={:?} curve_run={:?} activity={:?}", s.connection, s.live.temp_f, s.session.active, s.curve_run.as_ref().map(|c| (c.phase, c.elapsed_s, c.message.clone())), s.activity.iter().take(5).map(|a| a.message.clone()).collect::<Vec<_>>());
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn demo_profile_session_records_and_scores() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        let dev = s.device.clone().expect("device info");
        assert!(dev.is_demo);
        assert_eq!(dev.family, Family::Peak);
        assert_eq!(dev.chamber, crate::fields::ChamberType::Xl);
        assert_eq!(s.profiles.len(), 4);
        assert!(s.curves.iter().any(|c| c.builtin && c.id == "step-down"));
        assert_eq!(s.active_slot, Some(0));

        // Edit slot 1 to a short session so the test is quick.
        let mut prof = s.profiles[1].clone();
        prof.name = "Test Rip".into();
        prof.temp_f = 500.0;
        prof.duration_s = 15.0;
        engine.call(Op::SaveProfile { profile: prof.clone() }).await.unwrap();

        engine.call(Op::Start { slot: Some(1) }).await.unwrap();
        let s = wait_for(&engine, 5, |s| s.session.active && s.live.heating).await;
        assert_eq!(s.session.label, "Test Rip");
        assert!(s.session.curve_run == false);
        assert_eq!(s.active_slot, Some(1));

        // Wait until the chamber has warmed and reached active.
        let s = wait_for(&engine, 14, |s| s.live.state == OpState::Active && s.live.temp_f > 400.0).await;
        assert!(s.trace.len() >= 3, "trace should have samples: {}", s.trace.len());
        assert!(s.live.target_f > 480.0 && s.live.target_f < 520.0, "target {}", s.live.target_f);
        tokio::time::sleep(Duration::from_millis(2500)).await;

        engine.call(Op::Stop).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.last_result.is_some() && s.sessions.len() == 1).await;
        let res = s.last_result.clone().unwrap();
        assert_eq!(res.kind, SessionKind::Profile);
        assert_eq!(res.profile_name, "Test Rip");
        assert!(res.trace.len() >= 5);
        assert!(res.score.is_some());
        let measurement = res.score.as_ref().unwrap().measurement.expect("v3 telemetry");
        assert!(measurement.valid_samples >= 5);
        assert!(measurement.avg_temp_f.is_some());
        assert_eq!(res.total(), 0.0);
        assert_eq!(res.xp(), 0);
        assert_eq!(res.trace.len(), res.heater_power.len());
        assert!(res.heater_power.iter().any(Option::is_some));
        assert_eq!(s.stats.total_xp, res.xp().saturating_add(s.daily.earned_xp_today));
        assert_eq!(s.stats.best_score, res.total());
        assert!(!s.achievements.iter().any(|a| a.id == "first_dab" && a.unlocked));
        assert!(!s.celebrations.iter().any(|c| c.id == "first_dab"));
        assert!(!s.session.active);

        // Session detail is retrievable from the store.
        let detail = engine.session_detail(&res.id).unwrap();
        assert_eq!(detail.id, res.id);
        assert!(detail.trace.len() >= 5);

        // Dismiss result.
        engine.call(Op::DismissResult).await.unwrap();
        let s = engine.snapshot();
        assert!(s.last_result.is_none());
        assert!(s.celebrations.is_empty());

        engine.call(Op::Disconnect).await.unwrap();
        let s = wait_for(&engine, 3, |s| s.connection.status == ConnStatus::Disconnected).await;
        assert!(s.device.is_none());
        assert!(!s.live.heating);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn remembered_device_family_follows_connection_and_persists() {
        use crate::fields::DeviceFamily;
        let store = test_store();
        let path = store.path().to_path_buf();
        let engine = Engine::spawn(store);
        assert_eq!(engine.snapshot().device_family(), DeviceFamily::Peak);
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.device_family(), DeviceFamily::Proxy);
        assert_eq!(s.settings.last_device_family, DeviceFamily::Proxy);
        engine.call(Op::Disconnect).await.unwrap();
        let s = wait_for(&engine, 3, |s| s.connection.status == ConnStatus::Disconnected).await;
        assert!(s.device.is_none());
        assert_eq!(s.device_family(), DeviceFamily::Proxy);
        assert_eq!(Store::load(&path).data.settings.last_device_family, DeviceFamily::Proxy);
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.device_family(), DeviceFamily::Peak);
        let patch = SettingsPatch { last_device_family: Some(DeviceFamily::Carta), ..Default::default() };
        engine.call(Op::UpdateSettings(Box::new(patch))).await.unwrap();
        assert_eq!(engine.snapshot().settings.last_device_family, DeviceFamily::Carta);
        engine.call(Op::Disconnect).await.unwrap();
        let s = wait_for(&engine, 3, |s| s.connection.status == ConnStatus::Disconnected).await;
        assert_eq!(s.device_family(), DeviceFamily::Carta);
        assert_eq!(Store::load(&path).data.settings.last_device_family, DeviceFamily::Carta);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_run_tracks_and_restores_profile_vault() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.device.as_ref().unwrap().family, Family::Proxy);

        // Write a distinctive user profile into slot 3 so we can prove it gets restored.
        let mut slot3 = s.profiles[3].clone();
        slot3.name = "My Precious".into();
        slot3.temp_f = 520.0;
        slot3.duration_s = 90.0;
        engine.call(Op::SaveProfile { profile: slot3.clone() }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.profiles[3].name, "My Precious");

        // Save a custom 15 second curve.
        let curve = Curve::new(
            "test-ramp",
            "Test Ramp",
            vec![Keyframe::new(0.0, 400.0, Interp::Linear), Keyframe::new(15.0, 480.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        let s = engine.snapshot();
        assert!(s.curves.iter().any(|c| c.id == "test-ramp" && !c.builtin));
        // Saved profile was flagged on the device counters.
        assert!(s.stats.counters.profiles_saved >= 1);

        engine.call(Op::RunCurve { id: "test-ramp".into() }).await.unwrap();
        let s = wait_for(&engine, 6, |s| s.curve_run.is_some()).await;
        assert_eq!(s.curve_run.as_ref().unwrap().phase, CurvePhase::Preheat);

        // Wait for the governor to enter the running phase.
        let s = wait_for(&engine, 20, |s| s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running).unwrap_or(false)).await;
        assert!(s.session.active);
        assert!(s.session.curve_run);
        let driver = s.curve_run.as_ref().unwrap().driver.clone();
        assert!(driver == "live" || driver == "boost", "driver {driver}");

        // Sample mid-run state.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let s = engine.snapshot();
        let run = s.curve_run.as_ref().unwrap();
        assert!(run.elapsed_s > 0.5 && run.elapsed_s < 15.0, "elapsed {}", run.elapsed_s);
        assert!(run.setpoint_f >= 400.0 && run.setpoint_f <= 480.0, "setpoint {}", run.setpoint_f);
        assert!(s.live.heating);

        // Wait for completion: curve run clears and the session is recorded as a curve run.
        let s = wait_for(&engine, 40, |s| s.curve_run.is_none() && s.last_result.is_some()).await;
        let res = s.last_result.clone().unwrap();
        assert_eq!(res.kind, SessionKind::Curve);
        assert_eq!(res.curve_name.as_deref(), Some("Test Ramp"));
        assert_eq!(res.grade(), "-");
        assert!(res.score.as_ref().unwrap().measurement.is_some_and(|m| m.valid_samples > 20));
        assert!(res.trace.len() > 20, "trace {}", res.trace.len());
        assert!(s.last_result.as_ref().unwrap().score.is_some());

        // Slot 3 must be back to the user's profile and the original active slot re-selected.
        assert_eq!(s.profiles[3].name, "My Precious");
        assert!((s.profiles[3].temp_f - 520.0).abs() < 1.0);
        assert!((s.profiles[3].duration_s - 90.0).abs() < 1.5);
        assert_eq!(s.active_slot, Some(0));
        assert!(!s.achievements.iter().any(|a| a.id == "curve_curious" && a.unlocked));
        let msgs: Vec<String> = s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(s.activity.iter().any(|a| a.message.contains("Curve 'Test Ramp' completed")), "{msgs:?}");
        assert!(engine.store_data().curve_vault.is_none(), "vault backup should be cleared after a completed run");

        // Second run can be aborted by the user.
        engine.call(Op::RunCurve { id: "test-ramp".into() }).await.unwrap();
        let _ = wait_for(&engine, 20, |s| s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running).unwrap_or(false)).await;
        engine.call(Op::StopCurve).await.unwrap();
        let s = wait_for(&engine, 12, |s| s.curve_run.is_none()).await;
        assert_eq!(s.profiles[3].name, "My Precious");
        assert!((s.profiles[3].temp_f - 520.0).abs() < 1.0);
        assert!(s.sessions.len() >= 1);
    }

    struct MoodLink {
        inner: Arc<dyn crate::link::Link>,
        commands: StdMutex<Vec<Vec<u8>>>,
        reply: StdMutex<Option<Vec<u8>>>,
        reject_write: bool,
    }

    #[async_trait::async_trait]
    impl crate::link::Link for MoodLink {
        async fn send(&self, packet: Vec<u8>) -> Result<(), CoreError> {
            self.commands.lock().unwrap().push(packet.clone());
            if matches!(packet[2], 0x20 | 0x22 | 0x26) {
                let mut reply = vec![packet[0], packet[1], 0];
                if packet[2] == 0x20 { reply.extend([0x34, 0x12]); }
                if self.reject_write && packet[2] == 0x22 { reply[2] = 22; }
                *self.reply.lock().unwrap() = Some(reply);
                Ok(())
            } else {
                self.inner.send(packet).await
            }
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> {
            if let Some(reply) = self.reply.lock().unwrap().take() { return Ok(reply) }
            self.inner.recv().await
        }
    }

    #[tokio::test]
    async fn lantern_uploads_once_and_recovers_from_rejected_projector() {
        for reject_write in [false, true] {
            let link = Arc::new(MoodLink {
                inner: virtual_link(Family::Peak, "Lamp"),
                commands: StdMutex::default(), reply: StdMutex::default(), reject_write,
            });
            let dev = PuffcoDevice::open(link.clone()).await.unwrap();
            let color = Rgb::steady(10, 20, 30);
            dev.set_lantern_frame(&crate::codec::encode_color_cbor(&color)).await.unwrap();
            link.commands.lock().unwrap().clear();
            let store = test_store();
            let (tx, _) = watch::channel(Arc::new(base_snapshot(&store)));
            let mut host = Host::new(Arc::new(StdMutex::new(store)), tx, mpsc::unbounded_channel().0);
            host.dev = Some(dev.clone());
            let params = LedParams::default();
            host.start_lantern(&dev, LanternKind::Disco, color, &params, "").await.unwrap();
            assert_eq!(host.native_mood, !reject_write);
            let commands = link.commands.lock().unwrap().clone();
            assert_eq!(commands[1][2..], *b"\x20\x04/p/app/ltrn/colr");
            let mut payload = Vec::new();
            let mut next = 2;
            while commands[next][2] == 0x22 {
                let chunk = &commands[next];
                assert!(chunk.len() <= dev.limits.max_payload as usize);
                assert_eq!(&chunk[3..5], &[0x34, 0x12]);
                assert_eq!(&chunk[5..7], &(payload.len() as u16).to_le_bytes());
                payload.extend_from_slice(&chunk[7..]);
                next += 1;
            }
            assert_eq!(&commands[next][2..], &[0x26, 0x34, 0x12]);
            if reject_write {
                let fallback = &commands[next + 1];
                assert!(fallback.ends_with(&crate::codec::encode_color_cbor(&Rgb::steady(255, 0, 0))));
                next += 1;
            } else {
                assert!(next >= 4);
                assert_eq!(crate::codec::decode_color_cbor(&payload), Some(Rgb::steady(255, 0, 0)));
                assert!(payload.ends_with(b"pikaled2-classic-disco-mood-light"));
            }
            assert!(commands[next + 1].ends_with(b"/p/app/ltrn/cmd\0\x01"));
            assert!(commands[next + 2].ends_with(&7200f32.to_le_bytes()));
            host.lantern_started_ms -= 1100;
            host.lantern_tick().await;
            assert_eq!(link.commands.lock().unwrap().len(), commands.len() + usize::from(reject_write));
            host.op_set_led_params(LedParams { speed: 2.0, ..params }).await.unwrap();
            let opens = link.commands.lock().unwrap().iter().filter(|c| c[2] == 0x20).count();
            assert_eq!(opens, if reject_write { 1 } else { 2 });
            let steady = Rgb::steady(17, 33, 49);
            host.start_lantern(&dev, LanternKind::Static, steady, &LedParams::default(), "").await.unwrap();
            let count = link.commands.lock().unwrap().len();
            host.lantern_tick().await;
            assert_eq!(link.commands.lock().unwrap().len(), count);
            host.op_lantern_stop().await.unwrap();
            dev.client.shutdown().await;
        }
    }

    #[tokio::test]
    async fn proxy_led3_lantern_all_effects_use_valid_toad_frames() {
        let dev = PuffcoDevice::open(virtual_link(Family::Proxy, "Toad LED3 fixture")).await.unwrap();
        let (tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), tx, mpsc::unbounded_channel().0);
        host.dev = Some(dev.clone());
        let color = Rgb::steady(15, 65, 130);
        for kind in LanternKind::ALL {
            host.start_lantern(&dev, kind, color, &LedParams::default(), "").await
                .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert!(host.lantern_active);
            assert_eq!(host.native_mood, kind == LanternKind::Static);
            assert!(host.lantern.message.contains("Proxy LED3 numeric CBOR"));
            assert!(crate::codec::decode_toad_rgb(&dev.read_raw("/p/app/ltrn/colr", 256).await.unwrap()).is_some());
            assert_eq!(dev.read_raw("/p/app/ltrn/time", 4).await.unwrap(), 1_440_000i32.to_le_bytes());
            assert_eq!(dev.read_state().await.unwrap(), OpState::Idle, "fixture never heats");
            host.lantern_started_ms -= 700;
            host.lantern_tick().await;
            assert!(crate::codec::decode_toad_rgb(&dev.read_raw("/p/app/ltrn/colr", 256).await.unwrap()).is_some());
            host.op_lantern_stop().await.unwrap();
            assert!(!host.lantern_active);
        }
        dev.client.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn lantern_runs_and_stops() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        engine.call(Op::LanternStart { kind: LanternKind::Aurora, color: Rgb::default() }).await.unwrap();
        let s = wait_for(&engine, 3, |s| s.lantern.active).await;
        assert_eq!(s.lantern.kind, Some(LanternKind::Aurora));
        tokio::time::sleep(Duration::from_millis(900)).await;
        let s = engine.snapshot();
        assert!(s.live.lantern_on);
        assert!(s.lantern.frame_rgb.is_some());
        engine.call(Op::LanternStart { kind: LanternKind::Disco, color: Rgb::default() }).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let s = engine.snapshot();
        assert!(s.live.lantern_on);
        assert_eq!(s.stats.counters.lantern_effects.len(), 2);
        engine.call(Op::LanternStop).await.unwrap();
        let s = wait_for(&engine, 3, |s| !s.lantern.active && !s.live.lantern_on).await;
        assert!(!s.live.lantern_on);
        engine.call(Op::LanternStart { kind: LanternKind::NightLight, color: Rgb::default() }).await.unwrap();
        engine.call(Op::SetBrightness { value: 138 }).await.unwrap();
        engine.call(Op::Sleep).await.unwrap();
        let s = engine.snapshot();
        assert!(!s.lantern.active);
        assert_eq!(s.device.as_ref().unwrap().brightness, 138);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_sharing_saving_and_validation_through_engine() {
        let engine = Engine::spawn(test_store());
        let code = Curve::builtin_presets()[0].share_code();
        engine.call(Op::ImportCurve { code: code.clone() }).await.unwrap();
        engine.call(Op::ImportCurve { code }).await.unwrap_or(()); // duplicate name gets suffix, same id gets -2
        let s = engine.snapshot();
        let imported: Vec<_> = s.curves.iter().filter(|c| !c.builtin).collect();
        assert!(imported.len() >= 1);
        assert_ne!(imported[0].name, "Step Down");
        let id = imported[0].id.clone();
        engine.call(Op::MarkCurveShared { id: id.clone() }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.stats.counters.curves_shared, 1);
        assert!(s.achievements.iter().any(|a| a.id == "ambassador" && a.unlocked));
        assert!(s.achievements.iter().any(|a| a.id == "remix" && a.unlocked));
        // Built-in presets cannot be deleted.
        assert!(engine.call(Op::DeleteCurve { id: "step-down".into() }).await.is_err());
        engine.call(Op::DeleteCurve { id: id.clone() }).await.unwrap();
        let s = engine.snapshot();
        assert!(!s.curves.iter().any(|c| c.id == id && !c.builtin));
        // Settings patch persists in the store.
        let patch = SettingsPatch { auto_record: Some(false), ..Default::default() };
        engine.call(Op::UpdateSettings(Box::new(patch))).await.unwrap();
        assert!(!engine.snapshot().settings.auto_record);
        // Opacity clamps to the safe range and ignores non-finite values.
        let patch = SettingsPatch { window_opacity: Some(0.1), hud_opacity: Some(0.55), ..Default::default() };
        engine.call(Op::UpdateSettings(Box::new(patch))).await.unwrap();
        let s = engine.snapshot();
        assert!((s.settings.window_opacity - 0.35).abs() < 1e-6);
        assert!((s.settings.hud_opacity - 0.55).abs() < 1e-6);
        let patch = SettingsPatch { window_opacity: Some(f32::NAN), hud_opacity: Some(2.0), ..Default::default() };
        engine.call(Op::UpdateSettings(Box::new(patch))).await.unwrap();
        let s = engine.snapshot();
        assert!((s.settings.window_opacity - 0.35).abs() < 1e-6);
        assert!((s.settings.hud_opacity - 1.0).abs() < 1e-6);
    }

    /// Poll snapshots until the curve run clears (and a session result exists when want_result).
    /// Returns (final snapshot, max elapsed seen while Running/Stopping, (elapsed, setpoint)
    /// samples, drivers seen).
    async fn drive_curve_to_end(engine: &Engine, secs: u64, want_result: bool) -> (Snapshot, f64, Vec<(f64, f64)>, Vec<String>) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        let mut max_elapsed = 0.0_f64;
        let mut setpoints: Vec<(f64, f64)> = Vec::new();
        let mut drivers: Vec<String> = Vec::new();
        loop {
            let s = (*engine.snapshot()).clone();
            if let Some(r) = &s.curve_run {
                if matches!(r.phase, CurvePhase::Running | CurvePhase::Stopping) {
                    max_elapsed = max_elapsed.max(r.elapsed_s);
                    setpoints.push((r.elapsed_s, r.setpoint_f));
                }
                if !drivers.contains(&r.driver) {
                    drivers.push(r.driver.clone());
                }
            }
            if s.curve_run.is_none() && (!want_result || s.last_result.is_some()) {
                return (s, max_elapsed, setpoints, drivers);
            }
            if Instant::now() > deadline {
                panic!(
                    "timed out driving curve; curve_run={:?} live={:?} session={:?} activity={:?}",
                    s.curve_run.as_ref().map(|c| (c.phase, c.elapsed_s, c.message.clone())),
                    (s.live.state, s.live.heating, s.live.temp_f),
                    s.session.active,
                    s.activity.iter().take(8).map(|a| a.message.clone()).collect::<Vec<_>>()
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn save_slot3(engine: &Engine, name: &str, temp_f: f64, duration_s: f64) {
        let s = engine.snapshot();
        let mut slot3 = s.profiles[3].clone();
        slot3.name = name.into();
        slot3.temp_f = temp_f;
        slot3.duration_s = duration_s;
        engine.call(Op::SaveProfile { profile: slot3 }).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_peak_live_driver_runs_full_duration_and_restores() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.device.as_ref().unwrap().family, Family::Peak);
        save_slot3(&engine, "Peak Precious", 530.0, 80.0).await;
        let curve = Curve::new(
            "peak-ramp",
            "Peak Ramp",
            vec![Keyframe::new(0.0, 420.0, Interp::Linear), Keyframe::new(15.0, 500.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::RunCurve { id: "peak-ramp".into() }).await.unwrap();
        let s = wait_for(&engine, 15, |s| s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running).unwrap_or(false)).await;
        assert_eq!(s.curve_run.as_ref().unwrap().driver, "live");
        assert_eq!(s.live.state, OpState::Active, "the curve clock must start when the device reports ACTIVE");
        assert!((s.curve_run.as_ref().unwrap().setpoint_f - 420.0).abs() < 2.5, "setpoint at start {}", s.curve_run.as_ref().unwrap().setpoint_f);

        // Mid-run: the commanded device target follows the live setpoint.
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let mid = engine.snapshot();
        let run = mid.curve_run.as_ref().expect("still running");
        assert_eq!(run.phase, CurvePhase::Running);
        let expect = 420.0 + 80.0 * (run.elapsed_s / 15.0);
        assert!((run.setpoint_f - expect).abs() < 1.0, "setpoint {} vs expected {expect} at {}", run.setpoint_f, run.elapsed_s);
        assert!((mid.live.heater_cmd_f - run.setpoint_f).abs() <= 12.0, "device target {} vs setpoint {}", mid.live.heater_cmd_f, run.setpoint_f);
        // live.target_f is computed by read_live from the previous tick's setpoint, so it may lag by one poll.
        assert!((mid.live.target_f - run.setpoint_f).abs() <= 1.5, "snapshot target {} should track the curve setpoint {}", mid.live.target_f, run.setpoint_f);

        let (final_s, max_elapsed, setpoints, drivers) = drive_curve_to_end(&engine, 45, true).await;
        assert_eq!(drivers, vec!["live".to_string()], "live driver must hold on the virtual Peak");
        assert!(max_elapsed >= 14.0, "curve clock should run to the duration before stopping, got {max_elapsed}");
        assert!(!setpoints.is_empty());
        for w in setpoints.windows(2) {
            assert!(w[1].0 >= w[0].0 - 1e-9, "elapsed went backwards");
        }
        for (elapsed, sp) in &setpoints {
            let expect = (420.0 + 80.0 * (elapsed / 15.0)).min(500.0);
            assert!((sp - expect).abs() < 2.0, "setpoint {sp} at {elapsed} expected ~{expect}");
        }
        let (last_elapsed, last_sp) = *setpoints.last().unwrap();
        assert!((last_sp - 500.0).abs() < 0.01, "final setpoint should hit the last keyframe, got {last_sp} at {last_elapsed}");

        let res = final_s.last_result.clone().expect("curve session recorded");
        assert_eq!(res.kind, SessionKind::Curve);
        assert_eq!(res.curve_id.as_deref(), Some("peak-ramp"));
        assert_eq!(res.planned_duration_s, 15.0);
        let m = res.score.as_ref().unwrap().measurement.expect("v3 telemetry");
        let elapsed = m.observed_elapsed_s.expect("observed active device timer");
        assert!((14.0..=16.0).contains(&elapsed), "active timer {elapsed}");
        assert_eq!(res.duration_s(), elapsed);
        assert!(m.observed_window_s.is_some_and(|span| (17.0..=20.5).contains(&span)), "trace window {:?}", m.observed_window_s);
        assert!(res.trace.len() > 40, "trace {}", res.trace.len());
        assert_eq!(final_s.profiles[3].name, "Peak Precious");
        assert!((final_s.profiles[3].temp_f - 530.0).abs() < 1.0);
        assert!((final_s.profiles[3].duration_s - 80.0).abs() < 1.5);
        assert_eq!(final_s.active_slot, Some(0));
        assert!(!final_s.live.heating);
        assert!(engine.store_data().curve_vault.is_none(), "vault backup should be cleared after restore");
        let msgs: Vec<String> = final_s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(msgs.iter().any(|m| m.contains("Curve 'Peak Ramp' completed") && m.contains("driver live")), "{msgs:?}");
        assert!(msgs.iter().all(|m| !m.contains("switched to boost fallback")), "{msgs:?}");
    }

    #[test]
    fn proxy_curve_override_is_cumulative_and_rejects_unreachable_target() {
        let base = 430.0;
        // Repeating the same desired target produces the same offset, not a new delta.
        let first = Host::proxy_curve_offset_c(base, 440.0).unwrap();
        assert!((first * 9.0 / 5.0 - 10.0).abs() < 1e-9);
        assert_eq!(Host::proxy_curve_offset_c(base, 440.0).unwrap(), first);
        assert_eq!(Host::proxy_curve_offset_c(base, 430.0).unwrap(), 0.0);
        assert!(Host::proxy_curve_offset_c(base, 450.0).is_err());
        assert!((Host::proxy_curve_offset_c(base, 370.0).unwrap() * 9.0 / 5.0 + 60.0).abs() < 1e-9);
        assert!((Host::proxy_curve_offset_c(base, 395.0).unwrap() * 9.0 / 5.0 + 35.0).abs() < 1e-9);
        assert!(Host::proxy_curve_offset_c(base, 369.0).is_err());
        assert!(Host::proxy_curve_offset_c(base, f64::NAN).is_err());
    }

    #[tokio::test]
    async fn proxy_curve_disconnect_retains_backup_after_other_slot_selected() {
        let store = Arc::new(StdMutex::new(Store::load_in_memory()));
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(store.clone(), snap_tx, mpsc::unbounded_channel().0);
        let dev = PuffcoDevice::open(virtual_link(Family::Proxy, "Disconnect ownership fixture")).await.unwrap();
        dev.select_slot(0).await.unwrap();
        host.dev = Some(dev.clone());
        host.device_info = Some(DeviceInfo { is_demo: true, ..Default::default() });
        let curve = Curve::builtin_presets().into_iter().next().unwrap();
        let mut leaves = vec![];
        for leaf in CURVE_VAULT_LEAVES { leaves.push((leaf.to_string(), dev.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap())); }
        let backup = VaultBackup { owner: Some(curve_vault_owner(&dev, Some(true)).unwrap()), curve_id: curve.id.clone(), slot: CURVE_SLOT, original_slot: 0, expected_scratch: Some(leaves.clone()), leaves, created_at: "disconnect-ownership-test".into() };
        store.lock().unwrap().data.curve_vault = Some(backup.clone());
        host.curve_run = Some(CurveRun {
            info: CurveRunInfo { curve_id: curve.id.clone(), curve_name: curve.name.clone(), phase: CurvePhase::Running,
                elapsed_s: 2., duration_s: 45., remaining_s: 43., setpoint_f: 490., actual_f: 0., peak_f: 0.,
                driver: "fixture".into(), message: "fixture".into(), slot: CURVE_SLOT },
            backup, curve, started_ms: 0, curve_start_ms: Some(0), original_slot: 0, stop_requested: false, stop_issued: false,
            stop_started_ms: 0, idle_reads: 0, live_fail_streak: 0, verify_misses: 0, extended_s: 0., initial_temp_f: 490.,
            peak_f: 0., natural_end: false, aborted: false, proxy_drive: None, proxy_owner_lost: false,
        });
        let run = host.curve_run.as_ref().unwrap();
        assert!(!Host::proxy_curve_owns_slot(&dev, run, Some(true)).await);
        dev.select_slot(CURVE_SLOT).await.unwrap();
        assert!(Host::proxy_curve_owns_slot(&dev, run, Some(true)).await);
        assert!(!Host::proxy_curve_owns_slot(&dev, run, Some(false)).await);
        dev.select_slot(0).await.unwrap();
        host.drop_device(ConnStatus::Disconnected, "fixture".into()).await;
        assert!(store.lock().unwrap().data.curve_vault.is_some());
        assert!(host.activity.iter().any(|item| item.message.contains("no unrelated session was stopped")));
    }

    #[tokio::test]
    async fn proxy_curve_idle_between_poll_and_governor_uses_terminal_observation() {
        // No wall-clock simulation delay: represent the previous successful
        // poll as Active, while the same synthetic Proxy now answers Idle.
        // A real expiry or manual stop can occur in exactly this window.
        for (elapsed_ms, observed_state, same_slot, reheated, completed) in [
            (13_000, 5, true, false, true),
            (5_000, 5, true, false, false),
            (13_000, 5, true, true, true),
            (13_000, 0, true, false, false), // unknown state, not idle proof
            (13_000, 5, false, false, false), // lost slot, not session end
        ] {
            let store = Arc::new(StdMutex::new(Store::load_in_memory()));
            let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
            let mut host = Host::new(store.clone(), snap_tx, mpsc::unbounded_channel().0);
            let link = Arc::new(PollStateOverrideLink {
                inner: virtual_link(Family::Proxy, "Terminal polling race"),
                state_override: AtomicU32::new(u32::MAX),
                state_seq: AtomicU32::new(u32::MAX), stop_requests: AtomicU32::new(0),
            });
            let dev = PuffcoDevice::open(link.clone()).await.unwrap();
            dev.select_slot(if same_slot { CURVE_SLOT } else { 0 }).await.unwrap();
            link.state_override.store(observed_state, Ordering::Relaxed);
            host.dev = Some(dev.clone());
            host.device_info = Some(DeviceInfo { is_demo: true, ..Default::default() });
            let curve = Curve::new("fixture", "Terminal race",
                vec![Keyframe::new(0.0, 430.0, Interp::Linear), Keyframe::new(15.0, 440.0, Interp::Linear)], 15.0);
            let mut leaves = Vec::new();
            for leaf in CURVE_VAULT_LEAVES {
                leaves.push((leaf.to_string(), dev.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap()));
            }
            let backup = VaultBackup {
                owner: Some(curve_vault_owner(&dev, Some(true)).unwrap()), curve_id: curve.id.clone(),
                slot: CURVE_SLOT, original_slot: 0, expected_scratch: Some(leaves.clone()), leaves,
                created_at: "fixture-vault".into(),
            };
            store.lock().unwrap().data.curve_vault = Some(backup.clone());
            let now = now_ms();
            let start = now.saturating_sub(elapsed_ms);
            host.curve_run = Some(CurveRun {
                info: CurveRunInfo {
                    curve_id: curve.id.clone(), curve_name: curve.name.clone(), phase: CurvePhase::Running,
                    elapsed_s: 0., duration_s: 15., remaining_s: 15., setpoint_f: 430., actual_f: 0., peak_f: 0.,
                    driver: "boost".into(), message: "fixture".into(), slot: CURVE_SLOT,
                },
                backup, curve, started_ms: start, curve_start_ms: Some(start), original_slot: 0,
                stop_requested: false, stop_issued: false, stop_started_ms: 0, idle_reads: 0,
                live_fail_streak: 0, verify_misses: 0, extended_s: 0., initial_temp_f: 430.,
                peak_f: 0., natural_end: false, aborted: false, proxy_drive: None, proxy_owner_lost: false,
            });
            host.live.state = OpState::Active;
            host.live.heating = true;
            host.tick_curve(now).await;
            let run = host.curve_run.as_ref().expect("await next poll");
            assert_eq!(link.stop_requests.load(Ordering::Relaxed), 0);
            assert!(store.lock().unwrap().data.curve_vault.is_some());
            assert_eq!(run.natural_end, completed);
            assert_eq!(run.aborted, !completed);
            if !same_slot || observed_state != 5 {
                assert_eq!(run.info.phase, CurvePhase::Stopping);
                assert!(run.stop_requested);
                assert_eq!(run.proxy_owner_lost, !same_slot);
                continue;
            }
            // No further control writes on the terminal witness: restore only
            // after another completed poll, and never if a new hot session is
            // seen. The vault stays intact until verified restore succeeds.
            assert_eq!(run.info.phase, CurvePhase::Restoring);
            assert!(!run.stop_requested);
            host.live.state = if reheated { OpState::Active } else { OpState::Idle };
            host.live.heating = reheated;
            host.tick_curve(now + 500).await;
            assert!(host.curve_run.is_none());
            assert_eq!(link.stop_requests.load(Ordering::Relaxed), 0);
            assert_eq!(store.lock().unwrap().data.curve_vault.is_some(), reheated);
            assert_eq!(dev.read_f("active_slot").await.unwrap(), if reheated { CURVE_SLOT as f64 } else { 0.0 });
            if !reheated {
                let outcome = if completed { "completed" } else { "ended early" };
                assert!(host.activity.iter().any(|item| item.message.contains(outcome)));
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_proxy_boost_driver_handles_low_start_and_full_duration() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.device.as_ref().unwrap().family, Family::Proxy);
        save_slot3(&engine, "Proxy Precious", 510.0, 75.0).await;
        // Starts at 370 F: below the 400 F profile floor but legal for curves (350..590).
        let curve = Curve::new(
            "low-boost",
            "Low Boost",
            vec![Keyframe::new(0.0, 370.0, Interp::Smooth), Keyframe::new(15.0, 384.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::SetCurveDriver { live: false }).await.unwrap();
        assert!(!engine.snapshot().settings.curve_driver_live);
        engine.call(Op::RunCurve { id: "low-boost".into() }).await.unwrap();
        let s = wait_for(&engine, 15, |s| s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running).unwrap_or(false)).await;
        let run = s.curve_run.as_ref().unwrap();
        assert_eq!(run.driver, "boost");
        assert_eq!(s.live.state, OpState::Active);
        assert!((run.setpoint_f - 370.0).abs() < 1.5, "initial setpoint {}", run.setpoint_f);

        let mid = wait_for(&engine, 6, |s| {
            s.curve_run.as_ref().is_some_and(|run| run.elapsed_s >= 5.0)
        }).await;
        let run = mid.curve_run.as_ref().expect("still running");
        assert_eq!(run.phase, CurvePhase::Running);
        assert_eq!(run.driver, "boost");
        let u = run.elapsed_s / 15.0;
        let expect = 370.0 + 14.0 * u * u * (3.0 - 2.0 * u);
        assert!((run.setpoint_f - expect).abs() < 0.5, "smooth setpoint {} vs {expect} at {}", run.setpoint_f, run.elapsed_s);
        assert!(
            (mid.live.heater_cmd_f - run.setpoint_f).abs() <= 12.0,
            "boost target {} should track setpoint {}",
            mid.live.heater_cmd_f,
            run.setpoint_f
        );
        assert!(mid.live.heater_cmd_f > 372.0, "boost must have moved the target off the 370 F start");

        let (final_s, max_elapsed, _, drivers) = drive_curve_to_end(&engine, 45, true).await;
        assert_eq!(drivers, vec!["boost".to_string()]);
        assert!(max_elapsed >= 14.0, "curve clock should reach the duration, got {max_elapsed}");
        let res = final_s.last_result.clone().expect("curve session recorded");
        assert_eq!(res.kind, SessionKind::Curve);
        assert_eq!(res.curve_id.as_deref(), Some("low-boost"));
        let m = res.score.as_ref().unwrap().measurement.expect("v3 telemetry");
        let elapsed = m.observed_elapsed_s.expect("observed active device timer");
        assert!((14.0..=16.0).contains(&elapsed), "active timer {elapsed}");
        assert_eq!(res.duration_s(), elapsed);
        assert!(m.observed_window_s.is_some_and(|span| (17.0..=20.5).contains(&span)), "trace window {:?}", m.observed_window_s);
        assert!(res.trace.len() > 40, "trace {}", res.trace.len());
        assert_eq!(final_s.profiles[3].name, "Proxy Precious");
        assert!((final_s.profiles[3].temp_f - 510.0).abs() < 1.0);
        assert!((final_s.profiles[3].duration_s - 75.0).abs() < 1.5);
        assert_eq!(final_s.active_slot, Some(0));
        assert!(!final_s.live.heating);
        assert!(engine.store_data().curve_vault.is_none(), "vault backup should be cleared after restore");
        let msgs: Vec<String> = final_s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(msgs.iter().any(|m| m.contains("Curve 'Low Boost' completed") && m.contains("driver boost")), "{msgs:?}");
        assert!(msgs.iter().all(|m| !m.contains("switched to boost fallback")), "explicit boost mode must not count as a fallback: {msgs:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_proxy_boost_driver_tracks_descending_ramp() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.device.as_ref().unwrap().family, Family::Proxy);
        save_slot3(&engine, "Proxy Precious", 510.0, 75.0).await;
        // Verify the asymmetric cumulative correction on a descending ramp.
        let curve = Curve::new(
            "descending-boost",
            "Descending Boost",
            vec![Keyframe::new(0.0, 450.0, Interp::Smooth), Keyframe::new(15.0, 410.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::SetCurveDriver { live: false }).await.unwrap();
        assert!(!engine.snapshot().settings.curve_driver_live);
        engine.call(Op::RunCurve { id: "descending-boost".into() }).await.unwrap();
        let s = wait_for(&engine, 15, |s| s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running).unwrap_or(false)).await;
        let run = s.curve_run.as_ref().unwrap();
        assert_eq!(run.driver, "boost");
        assert_eq!(s.live.state, OpState::Active);
        assert!((run.setpoint_f - 450.0).abs() < 1.5, "initial setpoint {}", run.setpoint_f);

        let mid = wait_for(&engine, 6, |s| {
            s.curve_run.as_ref().is_some_and(|run| run.elapsed_s >= 5.0)
        }).await;
        let run = mid.curve_run.as_ref().expect("still running");
        assert_eq!(run.phase, CurvePhase::Running);
        assert_eq!(run.driver, "boost");
        let u = run.elapsed_s / 15.0;
        let expect = 450.0 - 40.0 * u * u * (3.0 - 2.0 * u);
        assert!((run.setpoint_f - expect).abs() < 0.5, "smooth setpoint {} vs {expect} at {}", run.setpoint_f, run.elapsed_s);
        assert!(
            (mid.live.heater_cmd_f - run.setpoint_f).abs() <= 12.0,
            "boost target {} should track setpoint {}",
            mid.live.heater_cmd_f,
            run.setpoint_f
        );
        assert!(mid.live.heater_cmd_f < 445.0, "boost must have moved the target off the 450 F start");

        let (final_s, max_elapsed, _, drivers) = drive_curve_to_end(&engine, 45, true).await;
        assert_eq!(drivers, vec!["boost".to_string()]);
        assert!(max_elapsed >= 14.0, "curve clock should reach the duration, got {max_elapsed}");
        let res = final_s.last_result.clone().expect("curve session recorded");
        assert_eq!(res.kind, SessionKind::Curve);
        assert_eq!(res.curve_id.as_deref(), Some("descending-boost"));
        let m = res.score.as_ref().unwrap().measurement.expect("v3 telemetry");
        let elapsed = m.observed_elapsed_s.expect("observed active device timer");
        assert!((14.0..=16.0).contains(&elapsed), "active timer {elapsed}");
        assert_eq!(res.duration_s(), elapsed);
        assert!(m.observed_window_s.is_some_and(|span| (17.0..=20.5).contains(&span)), "trace window {:?}", m.observed_window_s);
        assert!(res.trace.len() > 40, "trace {}", res.trace.len());
        assert_eq!(final_s.profiles[3].name, "Proxy Precious");
        assert!((final_s.profiles[3].temp_f - 510.0).abs() < 1.0);
        assert!((final_s.profiles[3].duration_s - 75.0).abs() < 1.5);
        assert_eq!(final_s.active_slot, Some(0));
        assert!(!final_s.live.heating);
        assert!(engine.store_data().curve_vault.is_none(), "vault backup should be cleared after restore");
        let msgs: Vec<String> = final_s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(msgs.iter().any(|m| m.contains("Curve 'Descending Boost' completed") && m.contains("driver boost")), "{msgs:?}");
        assert!(msgs.iter().all(|m| !m.contains("switched to boost fallback")), "explicit boost mode must not count as a fallback: {msgs:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_hold_segment_steps_setpoint_at_next_keyframe() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        let curve = Curve::new(
            "hold-step",
            "Hold Step",
            vec![Keyframe::new(0.0, 445.0, Interp::Hold), Keyframe::new(8.0, 480.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::RunCurve { id: "hold-step".into() }).await.unwrap();
        wait_for(&engine, 15, |s| s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running).unwrap_or(false)).await;
        let (final_s, max_elapsed, setpoints, _) = drive_curve_to_end(&engine, 45, true).await;
        assert!(!setpoints.is_empty());
        let mut saw_hold = false;
        let mut saw_step = false;
        for (elapsed, sp) in &setpoints {
            if *elapsed < 7.8 {
                assert!((sp - 445.0).abs() < 1e-6, "hold must stay at 445 before 8 s, got {sp} at {elapsed}");
                saw_hold = true;
            } else if *elapsed >= 8.35 {
                assert!((sp - 480.0).abs() < 1e-6, "after the step the setpoint must be 480, got {sp} at {elapsed}");
                saw_step = true;
            }
        }
        assert!(saw_hold && saw_step, "hold={saw_hold} step={saw_step}");
        assert!(max_elapsed >= 14.0, "curve clock {max_elapsed}");
        let (_, final_sp) = *setpoints.last().unwrap();
        assert!((final_sp - 480.0).abs() < 1e-6, "final setpoint {final_sp}");
        let res = final_s.last_result.clone().expect("curve session recorded");
        assert_eq!(res.kind, SessionKind::Curve);
        assert!(res.trace.len() > 40, "trace {}", res.trace.len());
        assert!(res.trace.iter().any(|p| (p.target_f - 445.0).abs() < 0.01), "trace should contain the 445 F hold target");
        assert!(res.trace.iter().any(|p| (p.target_f - 480.0).abs() < 0.01), "trace should contain the 480 F stepped target");
        assert_eq!(final_s.profiles[3].name, "Cloud Machine");
        assert!((final_s.profiles[3].temp_f - 545.0).abs() < 1.0);
        assert!(engine.store_data().curve_vault.is_none());
        let msgs: Vec<String> = final_s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(msgs.iter().any(|m| m.contains("Curve 'Hold Step' completed")), "{msgs:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_abort_during_preheat_restores_vault() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        save_slot3(&engine, "Preheat Guard", 515.0, 70.0).await;
        let curve = Curve::new(
            "preheat-abort",
            "Preheat Abort",
            vec![Keyframe::new(0.0, 470.0, Interp::Linear), Keyframe::new(15.0, 500.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::RunCurve { id: "preheat-abort".into() }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.curve_run.as_ref().map(|c| c.phase), Some(CurvePhase::Preheat));
        engine.call(Op::StopCurve).await.unwrap();
        let s = wait_for(&engine, 10, |s| s.curve_run.is_none()).await;
        assert_eq!(s.profiles[3].name, "Preheat Guard");
        assert!((s.profiles[3].temp_f - 515.0).abs() < 1.0);
        assert!((s.profiles[3].duration_s - 70.0).abs() < 1.5);
        assert_eq!(s.active_slot, Some(0));
        assert!(!s.live.heating);
        assert!(engine.store_data().curve_vault.is_none(), "vault must be cleared once slot 4 is restored");
        assert!(s.sessions.is_empty(), "aborted before heat-up is not scored: {}", s.sessions.len());
        assert!(s.last_result.is_none());
        let msgs: Vec<String> = s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(msgs.iter().any(|m| m.contains("Curve 'Preheat Abort' aborted by user")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("Curve 'Preheat Abort' started")), "{msgs:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_stop_op_mid_run_aborts_records_and_restores() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        save_slot3(&engine, "Stop Guard", 500.0, 65.0).await;
        let curve = Curve::new(
            "stop-mid",
            "Stop Mid",
            vec![Keyframe::new(0.0, 460.0, Interp::Linear), Keyframe::new(15.0, 520.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::RunCurve { id: "stop-mid".into() }).await.unwrap();
        let s = wait_for(&engine, 15, |s| {
            s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running && c.elapsed_s >= 2.5).unwrap_or(false)
        })
        .await;
        let elapsed_at_stop = s.curve_run.as_ref().unwrap().elapsed_s;
        engine.call(Op::Stop).await.unwrap();
        let s = wait_for(&engine, 12, |s| s.curve_run.is_none()).await;
        assert!(!s.live.heating);
        assert_eq!(s.profiles[3].name, "Stop Guard");
        assert!((s.profiles[3].temp_f - 500.0).abs() < 1.0);
        assert!((s.profiles[3].duration_s - 65.0).abs() < 1.5);
        assert_eq!(s.active_slot, Some(0));
        assert!(engine.store_data().curve_vault.is_none());
        let msgs: Vec<String> = s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(msgs.iter().any(|m| m.contains("Curve 'Stop Mid' aborted by user")), "{msgs:?}");
        assert!(msgs.iter().all(|m| !m.contains("Curve 'Stop Mid' completed")), "{msgs:?}");
        let res = s.last_result.clone().expect("session stopped mid-run is scored");
        assert_eq!(res.kind, SessionKind::Curve);
        assert_eq!(res.curve_id.as_deref(), Some("stop-mid"));
        assert_eq!(res.planned_duration_s, 15.0);
        assert!(res.trace.len() > 8, "trace {}", res.trace.len());
        // Actual active timer excludes preheat; keep the prior trace-span check separate.
        let m = res.score.as_ref().unwrap().measurement.expect("v3 telemetry");
        let elapsed = m.observed_elapsed_s.expect("observed active device timer");
        assert!((elapsed - elapsed_at_stop).abs() <= 1.5, "active timer {elapsed}, stop at {elapsed_at_stop}");
        assert_eq!(res.duration_s(), elapsed);
        assert!(m.observed_window_s.is_some_and(|span| span >= 4.5 && span <= 6.5 + elapsed_at_stop),
            "trace window {:?}, stop at {elapsed_at_stop}", m.observed_window_s);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_emergency_cutoff_aborts_run_and_restores_when_idle() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        save_slot3(&engine, "Cutoff Guard", 490.0, 60.0).await;
        let patch = SettingsPatch { emergency_cutoff: Some(true), emergency_cutoff_f: Some(500.0), ..Default::default() };
        engine.call(Op::UpdateSettings(Box::new(patch))).await.unwrap();
        let curve = Curve::new(
            "cutoff-climb",
            "Cutoff Climb",
            vec![Keyframe::new(0.0, 480.0, Interp::Linear), Keyframe::new(15.0, 570.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::RunCurve { id: "cutoff-climb".into() }).await.unwrap();
        wait_for(&engine, 15, |s| s.curve_run.as_ref().map(|c| c.phase == CurvePhase::Running).unwrap_or(false)).await;
        let (final_s, max_elapsed, _, _) = drive_curve_to_end(&engine, 30, true).await;
        assert!(max_elapsed >= 2.0 && max_elapsed < 12.0, "cutoff should trip mid-run, curve clock reached {max_elapsed}");
        assert!(!final_s.live.heating, "device must be idle after the cutoff");
        assert!(!final_s.live.stale);
        assert!(engine.store_data().curve_vault.is_none(), "vault cleared only after the idle restore succeeded");
        assert_eq!(final_s.profiles[3].name, "Cutoff Guard");
        assert!((final_s.profiles[3].temp_f - 490.0).abs() < 1.0);
        assert!((final_s.profiles[3].duration_s - 60.0).abs() < 1.5);
        assert_eq!(final_s.active_slot, Some(0));
        let msgs: Vec<String> = final_s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(msgs.iter().any(|m| m.contains("EMERGENCY CUTOFF")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("Curve 'Cutoff Climb' ended early - EMERGENCY CUTOFF") && m.contains("driver live")), "{msgs:?}");
        assert!(msgs.iter().all(|m| !m.contains("Curve 'Cutoff Climb' completed")), "{msgs:?}");
        let res = final_s.last_result.clone().expect("cutoff session is scored");
        assert_eq!(res.kind, SessionKind::Curve);
        assert_eq!(res.curve_id.as_deref(), Some("cutoff-climb"));
        assert!(res.duration_s() < 14.0, "aborted session duration {}", res.duration_s());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pending_vault_restores_on_connect_and_updates_cached_profiles() {
        let family = Family::Proxy;
        let enc = |leaf: &str, v: f64| -> Vec<u8> {
            let kind = crate::fields::profile_kind(leaf, family).unwrap();
            crate::codec::encode(kind, family, &Value::F(v)).unwrap()
        };
        let leaves = vec![
            ("name".to_string(), b"Vaulted Slot".to_vec()),
            ("temp".to_string(), enc("temp", 525.0)),
            ("time".to_string(), enc("time", 70.0)),
            ("colr".to_string(), crate::codec::encode_toad_steady(&Rgb::steady(10, 20, 30))),
            ("btmp".to_string(), enc("btmp", 10.0)),
            ("btim".to_string(), enc("btim", 15.0)),
            ("intn".to_string(), enc("intn", 0.5)),
        ];
        let probe = PuffcoDevice::open(virtual_link(family, "recovery scratch fixture")).await.unwrap();
        let mut expected_scratch = Vec::new();
        for leaf in CURVE_VAULT_LEAVES {
            expected_scratch.push((leaf.to_string(), probe.read_scoped_backup_leaf(CURVE_SLOT, leaf).await.unwrap()));
        }
        let original_slot = probe.read_f("active_slot").await.unwrap() as u8;
        let mut store = test_store();
        store.data.curve_vault = Some(crate::store::CurveVaultBackup {
            owner: Some(crate::store::CurveVaultOwner { serial: "PRX-02105-9F3C".into(), family, simulator: true }),
            curve_id: "crashed-curve".into(),
            slot: 3,
            original_slot,
            leaves,
            expected_scratch: Some(expected_scratch),
            created_at: "stamp-pending".into(),
        });
        let engine = Engine::spawn(store);
        engine.call(Op::ConnectSimulator { family }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        // finish_connect restored the vault onto the device and refreshed the cached slot profile.
        assert_eq!(s.profiles[3].name, "Vaulted Slot");
        assert!((s.profiles[3].temp_f - 525.0).abs() < 0.5);
        assert!((s.profiles[3].duration_s - 70.0).abs() < 0.05);
        assert_eq!(s.active_slot, Some(original_slot), "the journaled original slot remains selected after restore");
        assert!(engine.store_data().curve_vault.is_none(), "vault cleared after successful restore");
        let msgs: Vec<String> = s.activity.iter().map(|a| a.message.clone()).collect();
        assert!(
            msgs.iter().any(|m| m.contains("Restored your slot 4 profile from an interrupted curve backup")),
            "{msgs:?}"
        );
        // A new curve run now backs up and restores the recovered profile, not the scratch slot.
        let curve = Curve::new(
            "after-vault",
            "After Vault",
            vec![Keyframe::new(0.0, 430.0, Interp::Linear), Keyframe::new(15.0, 470.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::RunCurve { id: "after-vault".into() }).await.unwrap();
        engine.call(Op::StopCurve).await.unwrap();
        let s = wait_for(&engine, 10, |s| s.curve_run.is_none()).await;
        assert_eq!(s.profiles[3].name, "Vaulted Slot");
        assert!((s.profiles[3].temp_f - 525.0).abs() < 0.5);
        assert_eq!(s.active_slot, Some(original_slot));
        assert!(engine.store_data().curve_vault.is_none());
    }

    #[tokio::test]
    async fn preset_edit_roundtrip_and_factory_reset_preserve_custom() {
        let engine=Engine::spawn(test_store());
        let factory=Curve::builtin_presets().remove(0);
        let mut edited=factory.clone();
        edited.keyframes[0].temp_f-=5.;
        let mut custom=edited.clone();
        custom.builtin=false;
        custom.id="custom-test".into();
        custom.name="My own".into();
        engine.call(Op::SaveCurve{curve:custom.clone()}).await.unwrap();
        engine.call(Op::SaveCurve{curve:edited.clone()}).await.unwrap();
        let data:StoreData=serde_json::from_slice(&serde_json::to_vec(&engine.store_data()).unwrap()).unwrap();
        assert_eq!(data.find_curve(&factory.id),Some(edited.clone()));
        assert_eq!(data.all_curves()[0],edited);
        assert!(engine.call(Op::DeleteCurve{id:factory.id.clone()}).await.is_err());
        engine.call(Op::ResetCurvePresets).await.unwrap();
        let restored=engine.store_data();
        assert_eq!(restored.all_curves()[0],factory);
        assert_eq!(restored.find_curve(&custom.id).unwrap().name,custom.name);
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn curve_run_guards_reject_invalid_commands() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert!(engine.call(Op::RunCurve { id: "does-not-exist".into() }).await.is_err());
        assert!(engine.call(Op::StopCurve).await.is_err(), "no curve run active");
        // Unfixable curves (one keyframe) are rejected before touching the device.
        let bad = Curve::new("bad-run", "Bad Run", vec![Keyframe::new(0.0, 450.0, Interp::Linear)], 15.0);
        assert!(engine.call(Op::SaveCurve { curve: bad }).await.is_err());
        assert!(engine.snapshot().curves.iter().all(|c| c.id != "bad-run"));
        let curve = Curve::new(
            "guard-test",
            "Guard Test",
            vec![Keyframe::new(0.0, 430.0, Interp::Linear), Keyframe::new(15.0, 480.0, Interp::Linear)],
            15.0,
        );
        engine.call(Op::SaveCurve { curve }).await.unwrap();
        engine.call(Op::RunCurve { id: "guard-test".into() }).await.unwrap();
        assert_eq!(engine.snapshot().curve_run.as_ref().map(|c| c.phase), Some(CurvePhase::Preheat));
        let err = engine.call(Op::RunCurve { id: "guard-test".into() }).await.unwrap_err().to_string();
        assert!(err.contains("already in progress"), "{err}");
        let err = engine.call(Op::Start { slot: Some(0) }).await.unwrap_err().to_string();
        assert!(err.contains("curve run is in progress"), "{err}");
        let err = engine.call(Op::DeleteCurve { id: "guard-test".into() }).await.unwrap_err().to_string();
        assert!(err.contains("running"), "{err}");
        engine.call(Op::StopCurve).await.unwrap();
        // A second abort request while the run is already stopping is a harmless no-op.
        let _ = engine.call(Op::StopCurve).await;
        let s = wait_for(&engine, 10, |s| s.curve_run.is_none()).await;
        assert!(engine.store_data().curve_vault.is_none());
        assert_eq!(s.profiles[3].name, "Cloud Machine");
        assert_eq!(s.active_slot, Some(0));
        assert!(engine.call(Op::StopCurve).await.is_err(), "no curve run active after abort");
    }

    fn led_step(effect: LanternKind, color: Rgb, hold_s: f64) -> crate::led_show::LedStep {
        crate::led_show::LedStep { effect, color, palette: None, speed: 1.0, intensity: 1.0, hold_s }
    }

    fn test_show(id: &str, name: &str, steps: Vec<crate::led_show::LedStep>, loop_forever: bool) -> LedShow {
        LedShow { id: id.into(), name: name.into(), description: String::new(), steps, loop_forever, builtin: false, tags: Vec::new(), created_at: String::new() }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn led_params_normalize_persist_and_update_active_frame() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.led.capabilities.family, "peak");
        assert_eq!(s.led.capabilities.brightness_channels, 4);
        assert_eq!(s.led.capabilities.min_brightness, 38);
        assert!(!s.led.capabilities.supports_raw_animation);
        assert_eq!(s.led.capabilities.animations, vec![1, 5, 6, 7, 21]);
        assert!(s.led.palettes.len() >= 10);
        assert!(s.led.scenes.len() >= 18);
        assert!(s.led.shows.len() >= 8);
        assert_eq!(s.led.brightness, s.device.as_ref().unwrap().brightness);

        // Selecting an effect persists kind/color without starting it.
        let red = Rgb { r: 255, g: 40, b: 20, anim: crate::codec::ANIM_STEADY };
        engine.call(Op::LanternSelect { kind: LanternKind::Flicker, color: red }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.led.kind, Some(LanternKind::Flicker));
        assert_eq!(s.led.color, red);
        assert!(!s.lantern.active);
        assert_eq!(engine.store_data().led.kind, LanternKind::Flicker);
        assert_eq!(engine.store_data().led.color, red);

        // Out-of-range params are normalized before persisting.
        engine
            .call(Op::SetLedParams {
                params: LedParams { speed: 99.0, intensity: -3.0, brightness: 0.0, palette: Some("does-not-exist".into()), secondary: None },
            })
            .await
            .unwrap();
        let s = engine.snapshot();
        assert_eq!(s.led.params.speed, 3.0);
        assert_eq!(s.led.params.intensity, 0.0);
        assert!((s.led.params.brightness - 0.2).abs() < 1e-6, "brightness {}", s.led.params.brightness);
        assert!(s.led.params.palette.is_none());
        assert_eq!(engine.store_data().led.params, s.led.params);

        // Start with explicit params: persisted and applied.
        let white = Rgb { r: 255, g: 255, b: 255, anim: crate::codec::ANIM_STEADY };
        let bright = LedParams { speed: 1.0, intensity: 1.0, brightness: 1.0, palette: None, secondary: None };
        engine
            .call(Op::LanternStartWith { kind: LanternKind::Static, color: white, params: bright.clone() })
            .await
            .unwrap();
        let s = wait_for(&engine, 3, |s| s.lantern.active && s.lantern.frame_rgb.is_some()).await;
        assert_eq!(s.lantern.frame_rgb.unwrap().r, 255);
        assert_eq!(engine.store_data().led.params, bright);
        assert_eq!(engine.store_data().led.kind, LanternKind::Static);

        // Dimming while active pushes a new frame immediately.
        let dim = LedParams { brightness: 0.25, ..bright.clone() };
        engine.call(Op::SetLedParams { params: dim.clone() }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.led.params, dim);
        assert_eq!(engine.store_data().led.params, dim);
        assert!(s.lantern.active);
        let after = s.lantern.frame_rgb.expect("frame");
        assert!(after.r > 30 && after.r < 120, "dimmed white should be about 64, got {}", after.r);

        // LanternStart reuses the persisted params.
        engine.call(Op::LanternStop).await.unwrap();
        wait_for(&engine, 3, |s| !s.lantern.active && !s.live.lantern_on).await;
        engine.call(Op::LanternStart { kind: LanternKind::Static, color: white }).await.unwrap();
        let s = wait_for(&engine, 3, |s| s.lantern.active && s.lantern.frame_rgb.is_some()).await;
        assert_eq!(s.lantern.frame_rgb.unwrap().r, after.r);
        engine.call(Op::LanternStop).await.unwrap();
        let s = wait_for(&engine, 3, |s| !s.lantern.active && !s.live.lantern_on).await;
        assert!(!s.live.lantern_on);
    }

    #[test]
    fn schedule_window_pure_cases() {
        let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let base = |enabled, s: &str, e: &str| LedSchedule { enabled, start_hm: s.into(), end_hm: e.into(), ..LedSchedule::default() };
        // Daytime window [start, end).
        let day = base(true, "08:00", "18:00");
        assert!(!schedule_window(&day, t(7, 59)));
        assert!(schedule_window(&day, t(8, 0)));
        assert!(schedule_window(&day, t(12, 30)));
        assert!(schedule_window(&day, t(17, 59)));
        assert!(!schedule_window(&day, t(18, 0)));
        // Overnight window wraps midnight.
        let night = base(true, "22:00", "06:30");
        assert!(schedule_window(&night, t(22, 0)));
        assert!(schedule_window(&night, t(23, 59)));
        assert!(schedule_window(&night, t(0, 0)));
        assert!(schedule_window(&night, t(6, 29)));
        assert!(!schedule_window(&night, t(6, 30)));
        assert!(!schedule_window(&night, t(21, 59)));
        assert!(!schedule_window(&night, t(12, 0)));
        // Disabled never matches.
        assert!(!schedule_window(&base(false, "08:00", "18:00"), t(12, 0)));
        // start == end never matches.
        assert!(!schedule_window(&base(true, "09:00", "09:00"), t(9, 0)));
        assert!(!schedule_window(&base(true, "00:00", "00:00"), t(0, 0)));
        // Near whole-day window.
        let all = base(true, "00:00", "23:59");
        assert!(schedule_window(&all, t(0, 0)));
        assert!(schedule_window(&all, t(23, 58)));
        assert!(!schedule_window(&all, t(23, 59)));
        // Garbage strings never match.
        assert!(!schedule_window(&base(true, "25:00", "06:00"), t(12, 0)));
        // parse_hm range checks.
        assert!(parse_hm("00:00").is_some());
        assert!(parse_hm("23:59").is_some());
        assert!(parse_hm("9:05").is_some());
        assert!(parse_hm("24:00").is_none());
        assert!(parse_hm("12:60").is_none());
        assert!(parse_hm("12:5").is_none());
        assert!(parse_hm("ab:cd").is_none());
        assert!(parse_hm("").is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn led_schedule_ops_validate_and_persist() {
        let engine = Engine::spawn(test_store());
        let bad = LedSchedule { enabled: true, start_hm: "25:00".into(), end_hm: "06:00".into(), ..LedSchedule::default() };
        let err = engine.call(Op::SetLedSchedule { schedule: bad }).await.unwrap_err().to_string();
        assert!(err.contains("HH:MM"), "{err}");
        let bad = LedSchedule { enabled: true, start_hm: "20:00".into(), end_hm: "6:7".into(), ..LedSchedule::default() };
        assert!(engine.call(Op::SetLedSchedule { schedule: bad }).await.is_err());
        assert!(!engine.store_data().led.schedule.enabled, "rejected schedules must not persist");
        let good = LedSchedule {
            enabled: true,
            start_hm: " 9:05 ".into(),
            end_hm: "17:30".into(),
            kind: LanternKind::Campfire,
            color: Rgb { r: 255, g: 120, b: 40, anim: 1 },
            params: LedParams { speed: 9.0, ..LedParams::default() },
        };
        engine.call(Op::SetLedSchedule { schedule: good }).await.unwrap();
        let s = engine.snapshot();
        assert!(s.led.schedule.enabled);
        assert_eq!(s.led.schedule.start_hm, "09:05");
        assert_eq!(s.led.schedule.end_hm, "17:30");
        assert_eq!(s.led.schedule.kind, LanternKind::Campfire);
        assert_eq!(s.led.schedule.params.speed, 3.0);
        assert_eq!(engine.store_data().led.schedule, s.led.schedule);
        // Auto session toggle persists.
        engine.call(Op::SetAutoSessionLed { on: true }).await.unwrap();
        assert!(engine.snapshot().led.auto_session_led);
        assert!(engine.store_data().led.auto_session_led);
        engine.call(Op::SetAutoSessionLed { on: false }).await.unwrap();
        assert!(!engine.store_data().led.auto_session_led);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn led_schedule_starts_when_window_is_open() {
        let engine = Engine::spawn(test_store());
        let now_local = chrono::Local::now().time();
        let start = now_local - chrono::Duration::minutes(2);
        let end = now_local + chrono::Duration::minutes(2);
        let sched = LedSchedule {
            enabled: true,
            start_hm: start.format("%H:%M").to_string(),
            end_hm: end.format("%H:%M").to_string(),
            kind: LanternKind::Campfire,
            color: Rgb { r: 255, g: 110, b: 40, anim: 1 },
            params: LedParams { speed: 0.8, ..LedParams::default() },
        };
        let active_now = schedule_window(&sched, now_local);
        engine.call(Op::SetLedSchedule { schedule: sched }).await.unwrap();
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        if !active_now {
            return;
        }
        let s = wait_for(&engine, 14, |s| s.lantern.active && s.lantern.kind == Some(LanternKind::Campfire)).await;
        assert_eq!(s.led.kind, Some(LanternKind::Campfire));
        assert_eq!(s.led.params.speed, 0.8);
        assert_eq!(engine.store_data().led.kind, LanternKind::Campfire);
        assert_eq!(engine.store_data().led.params.speed, 0.8);
        // Disabling the schedule stops the lantern the schedule started.
        let mut off = engine.snapshot().led.schedule.clone();
        off.enabled = false;
        engine.call(Op::SetLedSchedule { schedule: off }).await.unwrap();
        let s = wait_for(&engine, 3, |s| !s.lantern.active && !s.live.lantern_on).await;
        assert!(!s.live.lantern_on);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn led_show_runs_completes_and_restores_lantern() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        let start_brightness = s.device.as_ref().unwrap().brightness;

        // A manual lantern is active first; running a show must replace it safely.
        engine.call(Op::LanternStart { kind: LanternKind::Aurora, color: Rgb::default() }).await.unwrap();
        wait_for(&engine, 3, |s| s.lantern.active).await;

        let mut s1 = led_step(LanternKind::NightLight, Rgb { r: 255, g: 140, b: 60, anim: 1 }, 0.6);
        s1.palette = None;
        let mut s2 = led_step(LanternKind::Pulse, Rgb { r: 0, g: 200, b: 255, anim: 1 }, 0.6);
        s2.palette = Some("ocean".into());
        s2.speed = 1.2;
        s2.intensity = 0.8;
        let show = test_show("short-demo", "Short Demo", vec![s1.clone(), s2.clone()], false);
        engine.call(Op::SaveLedShow { show }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.led.shows.iter().filter(|x| x.id == "short-demo").count(), 1);
        assert!(s.led.shows.iter().any(|x| x.id == "short-demo" && !x.builtin));

        engine.call(Op::RunLedShow { id: "short-demo".into() }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.led.active_show.as_deref(), Some("short-demo"));
        assert!(s.lantern.active);
        assert!(s.activity.iter().any(|a| a.message.contains("LED show: Short Demo")));

        let s = wait_for(&engine, 8, |s| s.led.active_show.is_none() && !s.lantern.active && !s.live.lantern_on).await;
        assert_eq!(s.led.show_progress, 0.0);
        assert_eq!(s.device.as_ref().unwrap().brightness, start_brightness, "brightness restored after the show");
        assert_eq!(s.led.brightness, start_brightness);
        assert!(s.activity.iter().any(|a| a.message.contains("LED show finished: Short Demo")), "{:?}", s.activity.iter().map(|a| &a.message).collect::<Vec<_>>());

        // A loop-forever built-in show keeps running until StopLedShow.
        let builtin = s.led.shows.iter().find(|x| x.builtin && x.loop_forever).cloned().expect("built-in loop show");
        engine.call(Op::RunLedShow { id: builtin.id.clone() }).await.unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        let s = engine.snapshot();
        assert_eq!(s.led.active_show.as_deref(), Some(builtin.id.as_str()));
        assert!(s.lantern.active);
        engine.call(Op::StopLedShow).await.unwrap();
        let s = wait_for(&engine, 3, |s| !s.lantern.active && s.led.active_show.is_none() && !s.live.lantern_on).await;
        assert_eq!(s.led.show_progress, 0.0);
        assert_eq!(s.device.as_ref().unwrap().brightness, start_brightness);
        let finished = format!("LED show finished: {}", builtin.name);
        assert!(!s.activity.iter().any(|a| a.message.contains(&finished)), "stopped shows are not reported as finished");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn led_show_save_delete_validation_and_builtin_protection() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        assert_eq!(s.led.capabilities.family, "proxy");
        assert_eq!(s.led.capabilities.brightness_channels, 1);
        assert_eq!(s.led.capabilities.min_brightness, 38);
        assert!(!s.led.capabilities.supports_raw_animation);
        assert!(s.led.capabilities.animations.is_empty());
        let builtin = s.led.shows.iter().find(|x| x.builtin).cloned().unwrap();
        let builtin_count = s.led.shows.iter().filter(|x| x.builtin).count();

        let step = led_step(LanternKind::Static, Rgb::default(), 1.0);
        // An empty show is sanitized into a valid one-step show instead of being stored empty.
        let empty = test_show("empty", "Empty", vec![], false);
        engine.call(Op::SaveLedShow { show: empty }).await.unwrap();
        let s = engine.snapshot();
        let saved_empty = s.led.shows.iter().find(|x| x.id == "empty").expect("sanitized show saved");
        assert_eq!(saved_empty.steps.len(), 1);
        assert!(!saved_empty.builtin);
        engine.call(Op::DeleteLedShow { id: "empty".into() }).await.unwrap();
        assert!(engine.store_data().led_shows.is_empty());
        // builtin = true is rejected.
        let mut claimed = test_show("my-fake", "My Fake", vec![step.clone()], false);
        claimed.builtin = true;
        let err = engine.call(Op::SaveLedShow { show: claimed.clone() }).await.unwrap_err().to_string();
        assert!(err.contains("Built-in"), "{err}");
        // An id colliding with a built-in show is rejected.
        claimed.builtin = false;
        claimed.id = builtin.id.clone();
        let err = engine.call(Op::SaveLedShow { show: claimed }).await.unwrap_err().to_string();
        assert!(err.contains("Built-in"), "{err}");
        assert!(engine.store_data().led_shows.is_empty());
        // Deleting a built-in show is refused with the exact message.
        let err = engine.call(Op::DeleteLedShow { id: builtin.id.clone() }).await.unwrap_err().to_string();
        assert!(err.contains("built-in LED shows cannot be deleted"), "{err}");

        // A new show with an empty id gets a unique slug, even when its name matches a built-in.
        let custom = test_show("", &builtin.name, vec![step.clone()], false);
        engine.call(Op::SaveLedShow { show: custom }).await.unwrap();
        let s = engine.snapshot();
        let custom_shows: Vec<_> = s.led.shows.iter().filter(|x| !x.builtin).collect();
        assert_eq!(custom_shows.len(), 1);
        let id = custom_shows[0].id.clone();
        assert_ne!(id, builtin.id);
        assert!(id.starts_with(&builtin.id), "{id}");
        assert_eq!(s.led.shows.iter().filter(|x| x.builtin).count(), builtin_count);
        assert!(!engine.store_data().led_shows[0].created_at.is_empty());

        // Upsert on the same id replaces instead of duplicating.
        let mut edited = custom_shows[0].clone();
        edited.name = "Edited Loop".into();
        edited.loop_forever = true;
        engine.call(Op::SaveLedShow { show: edited }).await.unwrap();
        let s = engine.snapshot();
        assert_eq!(s.led.shows.iter().filter(|x| !x.builtin).count(), 1);
        assert_eq!(s.led.shows.iter().find(|x| x.id == id).unwrap().name, "Edited Loop");

        // Unknown show id.
        let err = engine.call(Op::RunLedShow { id: "no-such-show".into() }).await.unwrap_err().to_string();
        assert!(err.contains("unknown LED show"), "{err}");

        // Deleting the active show stops it first.
        engine.call(Op::RunLedShow { id: id.clone() }).await.unwrap();
        assert_eq!(engine.snapshot().led.active_show.as_deref(), Some(id.as_str()));
        engine.call(Op::DeleteLedShow { id: id.clone() }).await.unwrap();
        let s = wait_for(&engine, 3, |s| !s.lantern.active && s.led.active_show.is_none() && !s.live.lantern_on).await;
        assert!(engine.store_data().led_shows.is_empty());
        assert!(!s.led.shows.iter().any(|x| x.id == id));
        let err = engine.call(Op::DeleteLedShow { id: id.clone() }).await.unwrap_err().to_string();
        assert!(err.contains("not found"), "{err}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn auto_session_glow_during_heating_then_off() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        let glow_color = Rgb { r: 90, g: 180, b: 255, anim: crate::codec::ANIM_STEADY };
        engine.call(Op::LanternSelect { kind: LanternKind::Static, color: glow_color }).await.unwrap();
        engine
            .call(Op::SetLedParams { params: LedParams { speed: 0.5, intensity: 1.0, brightness: 0.9, palette: None, secondary: None } })
            .await
            .unwrap();
        engine.call(Op::SetAutoSessionLed { on: true }).await.unwrap();
        let mut prof = s.profiles[1].clone();
        prof.name = "Glow Test".into();
        prof.temp_f = 500.0;
        prof.duration_s = 10.0;
        engine.call(Op::SaveProfile { profile: prof }).await.unwrap();

        engine.call(Op::Start { slot: Some(1) }).await.unwrap();
        let s = wait_for(&engine, 10, |s| s.lantern.active && s.led.message == "Session glow").await;
        assert_eq!(s.lantern.kind, Some(LanternKind::Breathing));
        assert_eq!(s.lantern.color, glow_color);
        assert!(s.live.heating);
        engine.call(Op::LanternStop).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(engine.snapshot().live.heating);
        assert!(!engine.snapshot().lantern.active);
        engine.call(Op::SetAutoSessionLed { on: true }).await.unwrap();
        wait_for(&engine, 5, |s| s.lantern.active && s.led.message == "Session glow").await;
        assert_eq!(engine.store_data().led.params.speed, 0.5);
        assert_eq!(engine.store_data().led.kind, LanternKind::Static);

        let s = wait_for(&engine, 30, |s| !s.live.heating && !s.lantern.active && !s.live.lantern_on).await;
        assert!(s.led.message.is_empty());
        assert_eq!(s.led.active_show, None);
        assert!(s.activity.iter().any(|a| a.message.contains("'Glow Test' saved")), "{:?}", s.activity.iter().map(|a| &a.message).collect::<Vec<_>>());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stealth_blocks_led_starts() {
        let engine = Engine::spawn(test_store());
        engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
        let s = wait_for(&engine, 8, |s| s.connection.status == ConnStatus::Connected).await;
        let builtin = s.led.shows.iter().find(|x| x.builtin).cloned().unwrap();
        engine.call(Op::SetStealth { on: true }).await.unwrap();
        let s = engine.snapshot();
        assert!(s.led.stealth);
        assert!(s.device.as_ref().unwrap().stealth);

        let err = engine.call(Op::LanternStart { kind: LanternKind::Aurora, color: Rgb::default() }).await.unwrap_err().to_string();
        assert!(err.contains("Stealth"), "{err}");
        let err = engine
            .call(Op::LanternStartWith { kind: LanternKind::Pulse, color: Rgb::default(), params: LedParams::default() })
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Stealth"), "{err}");
        let err = engine.call(Op::RunLedShow { id: builtin.id.clone() }).await.unwrap_err().to_string();
        assert!(err.contains("Stealth"), "{err}");
        let s = engine.snapshot();
        assert!(!s.lantern.active);
        assert!(!s.live.lantern_on);
        assert_eq!(s.led.active_show, None);
        assert_eq!(engine.store_data().led.kind, LanternKind::Static, "rejected starts must not overwrite prefs");
        assert_eq!(engine.store_data().led.params, LedParams::default());

        // Auto session glow also stays off in stealth.
        engine.call(Op::SetAutoSessionLed { on: true }).await.unwrap();
        let mut prof = s.profiles[1].clone();
        prof.name = "Stealth Heat".into();
        prof.temp_f = 480.0;
        prof.duration_s = 8.0;
        engine.call(Op::SaveProfile { profile: prof }).await.unwrap();
        engine.call(Op::Start { slot: Some(1) }).await.unwrap();
        wait_for(&engine, 10, |s| s.live.heating).await;
        tokio::time::sleep(Duration::from_millis(1200)).await;
        let s = engine.snapshot();
        assert!(!s.lantern.active, "session glow must not run in stealth");
        assert!(!s.live.lantern_on);
        engine.call(Op::Stop).await.unwrap();
        wait_for(&engine, 6, |s| !s.live.heating).await;

        engine.call(Op::SetStealth { on: false }).await.unwrap();
        engine.call(Op::LanternStart { kind: LanternKind::Aurora, color: Rgb::default() }).await.unwrap();
        let s = wait_for(&engine, 3, |s| s.lantern.active).await;
        assert_eq!(s.lantern.kind, Some(LanternKind::Aurora));
        engine.call(Op::LanternStop).await.unwrap();
    }
}








#[cfg(test)]
mod history_scope_tests {
    use super::*;

    fn fixture(id: &str) -> SessionRecord {
        let mut r = SessionRecord::new(id, "2026-12-26T10:00:00Z", "2026-12-26T10:00:45Z");
        r.profile_name = "Scoped fixture".into();
        r.planned_duration_s = 45.0;
        r.target_temp_f = 490.0;
        r.trace = vec![TracePoint { t: 0.0, actual_f: 485.0, target_f: 490.0 },
            TracePoint { t: 45.0, actual_f: 490.0, target_f: 490.0 }];
        r.finalize();
        r
    }

    fn engine(records: Vec<SessionRecord>) -> Engine {
        let mut store = Store::load_in_memory();
        store.data.sessions = records;
        Engine::spawn(store)
    }

    #[tokio::test]
    async fn queued_delete_rechecks_exact_record_and_keeps_unrelated_records() {
        let r = fixture("one");
        let e = engine(vec![r.clone(), fixture("two")]);
        let scope = e.history_delete_scope(&r).unwrap();
        // Synthetic same-id content update after confirmation, before queue dispatch.
        e.store.lock().unwrap().data.sessions[0].trace[0].actual_f += 1.0;
        assert!(e.call_history_scoped(scope, Op::DeleteSession { id: "one".into() }).await.is_err());
        assert_eq!(e.store_data().sessions.len(), 2);
        assert!(e.history_delete_scope(&r).is_err(), "stale displayed record cannot be reauthorized");
        let current = e.session_detail("one").unwrap();
        let fresh = e.history_delete_scope(&current).unwrap();
        e.call_history_scoped(fresh, Op::DeleteSession { id: "one".into() }).await.unwrap();
        assert_eq!(e.store_data().sessions.len(), 1);
        assert_eq!(e.snapshot().sessions[0].id, "two");
    }

    #[tokio::test]
    async fn complete_clear_evidence_includes_hidden_records_and_denies_changes() {
        let records = (0..301).map(|i| fixture(&format!("record-{i}"))).collect();
        let e = engine(records);
        assert_eq!(e.snapshot().sessions.len(), 300);
        let full = e.history_clear_evidence().unwrap();
        assert_eq!(full.sessions.len(), 301);
        assert_eq!(full.sessions[300].id, "record-300");
        // A hidden record can change without the 300-summary UI observing it.
        e.store.lock().unwrap().data.sessions[300].profile_name.push_str(" changed");
        assert!(e.call_history_scoped(full.into_scope(), Op::ClearSessions).await.is_err());
        assert_eq!(e.store_data().sessions.len(), 301);
        let full = e.history_clear_evidence().unwrap();
        e.call_history_scoped(full.into_scope(), Op::ClearSessions).await.unwrap();
        assert!(e.snapshot().sessions.is_empty());
        assert!(e.store_data().sessions.is_empty());
    }

    #[tokio::test]
    async fn clear_rejects_added_deleted_reordered_or_duplicate_records() {
        for mode in 0..4 {
            let e = engine(vec![fixture("one"), fixture("two")]);
            let scope = e.history_clear_evidence().unwrap().into_scope();
            {
                let mut store = e.store.lock().unwrap();
                match mode {
                    0 => store.data.sessions.push(fixture("extra")),
                    1 => {store.data.sessions.remove(1);},
                    2 => store.data.sessions.swap(0,1),
                    _ => store.data.sessions.push(fixture("one")),
                }
            }
            let before = e.store_data().sessions;
            assert!(e.call_history_scoped(scope, Op::ClearSessions).await.is_err());
            assert_eq!(e.store_data().sessions, before);
        }
        let e=engine(vec![fixture("one"), fixture("one")]);
        assert!(e.history_clear_evidence().is_err());
        assert!(e.history_delete_scope(&fixture("one")).is_err());
    }

    #[tokio::test]
    async fn wrong_engine_or_operation_or_nonfinite_records_fail_closed() {
        let r = fixture("one");
        let a = engine(vec![r.clone(), fixture("two")]);
        let b = engine(vec![r.clone()]);
        let scope = a.history_delete_scope(&r).unwrap();
        assert!(b.call_history_scoped(scope, Op::DeleteSession { id: "one".into() }).await.is_err());
        let scope = a.history_delete_scope(&r).unwrap();
        assert!(a.call_history_scoped(scope, Op::DeleteSession { id: "two".into() }).await.is_err());
        let scope = a.history_clear_evidence().unwrap().into_scope();
        assert!(a.call_history_scoped(scope, Op::DismissResult).await.is_err());
        let mut corrupt = r.clone();
        corrupt.heater_power = vec![Some(f64::INFINITY)];
        assert!(history_fingerprint(&corrupt).is_err());
        corrupt.heater_power.clear();
        corrupt.score.as_mut().unwrap().metrics.avg_temp_f = f64::NAN;
        assert!(history_fingerprint(&corrupt).is_err());
        assert_eq!(a.store_data().sessions.len(), 2);
        assert_eq!(b.store_data().sessions.len(), 1);
    }

    #[test]
    fn host_denies_pending_start_recording_and_curve_before_mutation() {
        let r = fixture("one");
        let mut store = Store::load_in_memory();
        store.data.sessions.push(r.clone());
        let store = Arc::new(StdMutex::new(store));
        let (snap_tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(store.clone(), snap_tx, mpsc::unbounded_channel().0);
        let scope = || HistoryScope { owner: Arc::downgrade(&store), expectation: HistoryExpectation::Delete(history_fingerprint(&r).unwrap()) };
        let op = || Op::DeleteSession { id: "one".into() };
        host.pending_start = Some(StartHint { slot: 0, profile_name: "fixture".into(), planned_s: 45., curve: None, at_ms: 0 });
        assert!(host.handle_history_scoped(scope(), op()).is_err());
        host.pending_start = None;
        host.rec = Some(Recording { battery_start: None, power: vec![], started_at: "fixture".into(), started_ms: 0, kind: SessionKind::Profile,
            profile_slot: Some(0), profile_name: "fixture".into(), curve_id: None, curve_name: None, planned_s: 45.,
            target_temp_f: 490., trace: vec![], active_s: None, last_sample_ms: 0, label: "fixture".into() });
        assert!(host.handle_history_scoped(scope(), op()).is_err());
        host.rec = None;
        let curve = Curve::builtin_presets().into_iter().next().unwrap();
        host.curve_run = Some(CurveRun {
            info: CurveRunInfo {curve_id: curve.id.clone(), curve_name: curve.name.clone(), phase: CurvePhase::Preheat,
                elapsed_s: 0., duration_s: 45., remaining_s: 45., setpoint_f: 490., actual_f: 0., peak_f: 0.,
                driver: "fixture".into(), message: "fixture".into(), slot: 3 },
            backup: VaultBackup { owner: None, curve_id: curve.id.clone(), slot: 3, original_slot: 0, leaves: vec![], expected_scratch: None, created_at: "fixture".into() },
            curve, started_ms: 0, curve_start_ms: None, original_slot: 0, stop_requested: false, stop_issued: false,
            stop_started_ms: 0, idle_reads: 0, live_fail_streak: 0, verify_misses: 0, extended_s: 0., initial_temp_f: 0.,
            peak_f: 0., natural_end: false, aborted: false,
            proxy_drive: None, proxy_owner_lost: false,
        });
        assert!(host.handle_history_scoped(scope(), op()).is_err());
        host.curve_run = None;
        host.live.heating = true;
        assert!(host.handle_history_scoped(scope(), op()).is_err());
        host.live.heating = false;
        host.live.state = OpState::Preheat;
        assert!(host.handle_history_scoped(scope(), op()).is_err());
        assert_eq!(store.lock().unwrap().data.sessions, vec![r.clone()]);
        host.live.state = OpState::Idle;
        host.handle_history_scoped(scope(), op()).unwrap();
        assert!(store.lock().unwrap().data.sessions.is_empty());
    }

    #[tokio::test]
    async fn unscoped_legacy_delete_and_clear_keep_their_existing_contract() {
        let e = engine(vec![fixture("one"),fixture("two")]);
        e.call(Op::DeleteSession{id:"not-found".into()}).await.unwrap();
        assert_eq!(e.store_data().sessions.len(),2);
        e.call(Op::DeleteSession{id:"one".into()}).await.unwrap();
        assert_eq!(e.store_data().sessions.len(),1);
        e.call(Op::ClearSessions).await.unwrap();
        assert!(e.store_data().sessions.is_empty());
    }
}

#[cfg(test)]
mod curve_scope_tests {
    use super::*;
    const NOW:u64=20_000;
    fn fixture()->(Snapshot,StoreData,Curve){
        let mut s=Snapshot::default();
        s.connection.status=ConnStatus::Connected;s.connection.device_id=Some("scope-fixture-id".into());
        s.device=Some(DeviceInfo{serial:"scope-fixture-serial".into(),family:Family::Peak,chamber:ChamberType::Xl,..Default::default()});
        s.active_slot=Some(0);s.live.temp_display_epoch=Some(1);s.live.updated_ms=NOW;s.live.state=OpState::Idle;
        s.live.temp_f=74.0;s.live.heater_raw_f=Some(80.0);s.live.heater_raw_status=HeaterRawStatus::Measured;s.live.battery_pct=82.0;
        s.profiles=(0..4).map(Profile::default_slot).collect();
        let data=StoreData::default();let curve=data.all_curves()[0].clone();
        s.curves=data.all_curves();(s,data,curve)
    }
    fn scope(s:&Snapshot,curve:&Curve)->CurveRunScope {
        CurveRunScope{owner:std::sync::Weak::new(),device:PhysicalDeviceScope::from_snapshot(s).unwrap(),curve:curve.clone(),
        active:s.profiles[0].clone(),scratch:s.profiles[3].clone(),observed_live_updated_ms:s.live.updated_ms,captured_ms:NOW,
        curve_driver_live:s.settings.curve_driver_live,emergency_cutoff:s.settings.emergency_cutoff,emergency_cutoff_f:s.settings.emergency_cutoff_f}
    }
    fn obs(s:&Snapshot)->ControlObservation<'_>{ControlObservation{active_slot:s.active_slot,profiles:&s.profiles,live:&s.live,settings:&s.settings,
        chamber:s.device.as_ref().unwrap().chamber,recording:s.session.started_at.as_deref().map(|s|(s,None,false)),pending_start:false,
        curve:s.curve_run.is_some(),scanning:s.scan.scanning}}
    #[test]fn matching_scope_and_canonical_data_admit_without_dispatch(){
        let (s,data,curve)=fixture();let scope=scope(&s,&curve);
        assert!(scope.device.matches_snapshot(&s));assert!(canonical_curve(&data,&curve).is_ok());
        assert!(check_curve_scope(&scope,&Op::RunCurve{id:curve.id.clone()},obs(&s),NOW).is_ok());
        assert!(check_curve_scope(&scope,&Op::PowerOff,obs(&s),NOW).is_err());
        assert!(check_curve_scope(&scope,&Op::RunCurve{id:"bad".into()},obs(&s),NOW).is_err());
    }
    #[test]fn stale_curve_or_vault_denied(){
        let (_,mut data,curve)=fixture();let mut changed=curve.clone();changed.description.push_str(" stale");
        assert!(canonical_curve(&data,&changed).is_err());
        data.curves.push(curve.clone());assert!(canonical_curve(&data,&curve).is_err());data.curves.clear();
        data.curve_vault=Some(VaultBackup{owner:None,curve_id:curve.id.clone(),slot:3,original_slot:0,leaves:vec![],expected_scratch:None,created_at:"fixture".into()});
        assert!(canonical_curve(&data,&curve).is_err());
    }
    #[test]fn busy_telemetry_profile_and_settings_denied(){
        let (s,_,curve)=fixture();let scope=scope(&s,&curve);let op=Op::RunCurve{id:curve.id.clone()};
        for change in 0..12 {let mut other=s.clone();match change{
            0=>other.live.heating=true,1=>other.live.stale=true,2=>other.active_slot=Some(1),3=>other.profiles[3].name.push('x'),
            4=>other.profiles[0].name.push('x'),5=>other.scan.scanning=true,6=>other.session.started_at=Some("active".into()),
            7=>other.settings.curve_driver_live=!s.settings.curve_driver_live,8=>other.settings.emergency_cutoff_f=500.0,
            9=>other.live.battery_pct=0.0,10=>other.live.temp_f=600.0,_=>other.live.state=OpState::Unknown};
            assert!(check_curve_scope(&scope,&op,obs(&other),NOW).is_err(),"change {change}");}
        let mut pending=obs(&s);pending.pending_start=true;assert!(check_curve_scope(&scope,&op,pending,NOW).is_err());
        let mut active=obs(&s);active.curve=true;assert!(check_curve_scope(&scope,&op,active,NOW).is_err());
        assert!(check_curve_scope(&scope,&op,obs(&s),NOW+4001).is_err());
    }
    #[test]fn single_use_scope_owner_is_exact_and_weak(){
        let (s,_,curve)=fixture();let mut scope=scope(&s,&curve);
        let owner=Arc::new(StdMutex::new(Store::load_in_memory()));
        let other=Arc::new(StdMutex::new(Store::load_in_memory()));
        scope.owner=Arc::downgrade(&owner);
        assert!(scope.belongs_to(&owner));assert!(!scope.belongs_to(&other));
        drop(owner);assert!(!scope.belongs_to(&other));
    }
    #[test]fn fresh_current_telemetry_allows_human_review_but_review_still_expires(){
        let (s,_,curve)=fixture();let scope=scope(&s,&curve);let op=Op::RunCurve{id:curve.id.clone()};
        let mut current=s.clone();current.live.updated_ms=NOW+14_800;
        assert!(check_curve_scope(&scope,&op,obs(&current),NOW+15_000).is_ok());
        current.live.updated_ms=NOW+30_100;
        assert!(check_curve_scope(&scope,&op,obs(&current),NOW+30_100).is_err());
        let mut invalid=scope;invalid.captured_ms=NOW+5_000;
        assert!(check_curve_scope(&invalid,&op,obs(&current),NOW+15_000).is_err());
    }
    #[test]fn malformed_backup_leaves_denied_and_opaque_bytes_preserved(){
        use crate::profile::ProfileLightingFormat as F;
        let mut profile=Profile::default_slot(3); profile.lighting_format=F::Compact;
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"name",profile.name.as_bytes()).is_ok());
        for raw in [&[][..],b"wrong",&[0xff,0x00]]{assert!(check_curve_backup_leaf(Family::Peak,&profile,"name",raw).is_err());}
        // A zero fallback from a short or NaN intensity field is not proof.
        profile.intensity=0.0;
        for raw in [&[][..],&[0,0,0],&[0,0,0,0,0],&f32::NAN.to_le_bytes()]{assert!(check_curve_backup_leaf(Family::Peak,&profile,"intn",raw).is_err());}
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"intn",&0f32.to_le_bytes()).is_ok());
        assert!(check_curve_backup_leaf(Family::Proxy,&profile,"intn",&0i32.to_le_bytes()).is_ok());
        let raw=crate::codec::encode_rgb(&profile.color); assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&raw).is_ok());
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&raw[..5]).is_err());
        // Known lamp truncation is not accepted even when rendered as opaque.
        profile.lighting_format=F::Opaque;
        let cbor=crate::codec::encode_color_cbor(&profile.color);
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&cbor[..cbor.len()-1]).is_err());
        let mut opaque=cbor.clone();let name_pos=opaque.windows(5).position(|x|x==b"solid").unwrap();
        opaque[name_pos..name_pos+5].copy_from_slice(b"other");
        // A recognized but unfamiliar complete CBOR lamp may still round-trip raw.
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",&opaque).is_ok());
        // Arbitrary non-lamp opaque raw payload remains byte preserving; its
        // actual bounded complete read & writeability are device responsibilities.
        assert!(check_curve_backup_leaf(Family::Peak,&profile,"colr",b"opaque native mood").is_ok());
    }
    #[test]fn stale_identity_and_nonphysical_devices_denied(){
        let (s,_,curve)=fixture();let scope=scope(&s,&curve);
        let mut other=s.clone();other.live.temp_display_epoch=Some(2);assert!(!scope.device.matches_snapshot(&other));
        other=s.clone();other.device.as_mut().unwrap().serial.push('x');assert!(!scope.device.matches_snapshot(&other));
        other=s.clone();other.device.as_mut().unwrap().is_demo=true;assert!(PhysicalDeviceScope::from_snapshot(&other).is_none());
        other=s.clone();other.connection.status=ConnStatus::Disconnected;assert!(PhysicalDeviceScope::from_snapshot(&other).is_none());
        assert!(PhysicalDeviceScope::from_parts(&s.connection,s.device.as_ref(),true,s.live.temp_display_epoch).is_none());
    }
}
#[cfg(test)]
mod carta_snapshot_tests {
    use super::*;

    #[tokio::test]
    async fn monitor_sender_loss_is_a_disconnect_even_before_first_change() {
        let (tx, rx) = watch::channel(CartaMonitorState {
            connected: true,
            telemetry: None,
            received_at: None,
        });
        let (ev, mut events) = mpsc::unbounded_channel();
        drop(tx);
        forward_carta(rx, ev, 42).await;
        let Internal::CartaStatus(42, state) = events.try_recv().unwrap() else { panic!("Expected disconnect") };
        assert!(!state.connected);
        assert!(state.telemetry.is_none() && state.received_at.is_none());
    }

    #[tokio::test]
    async fn scoped_disconnect_cannot_close_a_reconnected_or_different_monitor() {
        let (tx, rx) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), tx, mpsc::unbounded_channel().0);
        let (monitor, mut stopped) = CartaMonitor::fixture();
        host.carta_identity = Some((monitor.name.clone(), None));
        host.carta_state = Some(monitor.subscribe().borrow().clone());
        host.carta_monitor = Some(monitor);
        host.carta_generation = 7;
        host.carta_started_at = Some(Instant::now());
        host.set_connection(ConnStatus::Connected, "waiting");
        host.connection.device_id = Some("current".into());
        host.publish();
        let snap = rx.borrow().clone();
        assert_eq!(snap.carta_generation, 7);
        for (id, generation) in [("old", 7), ("current", 5), ("", 7), ("current", 0)] {
            assert!(host.handle_op(Op::DisconnectCarta { id: id.into(), generation }).await.is_err());
            assert!(matches!(stopped.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        }
        let close = Op::DisconnectCarta { id: snap.connection.device_id.clone().unwrap(), generation: snap.carta_generation };
        host.handle_op(close.clone()).await.unwrap();
        stopped.await.unwrap();
        host.publish();
        assert!(rx.borrow().carta.is_none());
        assert_eq!(rx.borrow().connection.status, ConnStatus::Disconnected);
        assert!(host.handle_op(close).await.is_err());
        host.op_connect_simulator(Family::Peak).await.unwrap();
        assert!(host.handle_op(Op::DisconnectCarta { id: "current".into(), generation: 7 }).await.is_err());
        assert!(host.dev.is_some());
        host.handle_op(Op::Disconnect).await.unwrap();
    }

    #[test]
    fn waiting_expiry_recovery_and_disconnect_keep_the_selected_device_scoped() {
        let (tx, rx) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), tx, mpsc::unbounded_channel().0);
        host.carta_identity = Some(("Fixture".into(), None));
        host.carta_state = Some(CartaMonitorState { connected: true, telemetry: None, received_at: None });
        host.carta_started_at = Some(Instant::now());
        host.set_connection(ConnStatus::Connected, "waiting");
        host.connection.device_id = Some("fixture".into());
        host.publish();
        let waiting = rx.borrow().clone();
        let carta = waiting.carta.as_ref().unwrap();
        assert!(carta.connected && !carta.stale && carta.sample.is_none());
        assert!(waiting.connection.detail.contains("waiting"));

        host.carta_started_at = Some(Instant::now() - Duration::from_secs(4));
        host.publish();
        assert!(rx.borrow().carta.as_ref().is_some_and(|c| c.connected && c.stale && c.sample.is_none()));
        let state = host.carta_state.as_mut().unwrap();
        state.telemetry = Some(crate::carta_protocol::parse_status(&[
            0x99,20,0x40,0x11,0x11,0,0,93,1,73,1,190,82,88,180,60,0,32,239,0x99,
        ]).unwrap());
        state.received_at = Some(Instant::now());
        host.publish();
        let live = rx.borrow().clone();
        assert_eq!(live.connection.device_id.as_deref(), Some("fixture"));
        assert!(live.connection.detail.contains("live"));
        let sample = live.carta.as_ref().unwrap().sample.as_ref().unwrap();
        assert_eq!(sample.current_temp_f, Some(93.0));
        assert_eq!(sample.reported_setting_f, Some(446.0));
        assert_eq!(sample.selection, crate::snapshot::CartaSelection::Standby);
        assert_eq!(sample.battery_percent, Some(82));
        host.carta_state.as_mut().unwrap().received_at = Some(Instant::now() - Duration::from_secs(4));
        host.publish();
        let expired = rx.borrow().clone();
        assert!(expired.carta.as_ref().is_some_and(|c| c.stale && c.sample.is_none()));
        assert!(expired.connection.detail.contains("stale"));
        host.carta_state.as_mut().unwrap().received_at = Some(Instant::now());
        host.publish();
        assert!(rx.borrow().carta.as_ref().is_some_and(|c| !c.stale && c.sample.is_some()));
        host.carta_state.as_mut().unwrap().telemetry = Some(crate::carta_protocol::parse_status(&[
            0x99,20,0x40,0x33,0x03,0,0,25,0,165,0,230,82,88,180,60,1,32,239,0x99,
        ]).unwrap());
        host.carta_state.as_mut().unwrap().received_at = Some(Instant::now());
        host.publish();
        let unknown = rx.borrow().clone();
        let sample = unknown.carta.as_ref().unwrap().sample.as_ref().unwrap();
        assert_eq!(sample.current_temp_f, None);
        assert_eq!(sample.reported_setting_f, None);
        assert_eq!(sample.battery_percent, Some(82));
        assert_eq!(sample.charging, Some(true));
        assert_eq!(sample.selection, crate::snapshot::CartaSelection::Preset);
        for (raw, expected) in [(0, Some(0)), (100, Some(100)), (101, None), (255, None)] {
            let state = host.carta_state.as_mut().unwrap();
            state.telemetry = Some(crate::carta_protocol::parse_status(&[
                0x99,20,0x40,0x11,0x03,0,0,93,1,73,1,190,raw,88,180,60,1,32,239,0x99,
            ]).unwrap());
            state.received_at = Some(Instant::now());
            host.publish();
            let snap = rx.borrow().clone();
            let sample = snap.carta.as_ref().unwrap().sample.as_ref().unwrap();
            assert_eq!(sample.battery_percent, expected);
            assert_eq!(sample.current_temp_f, Some(93.0));
            assert_eq!(sample.charging, Some(true));
            let value = serde_json::to_value(sample).unwrap();
            assert_eq!(value["battery_percent"], serde_json::json!(expected));
        }
        // Unknown unit, charging code and selection must survive publication as
        // unavailable fields without erasing the still-valid battery or freshness.
        let state = host.carta_state.as_mut().unwrap();
        state.telemetry = Some(crate::carta_protocol::parse_status(&[
            0x99,20,0x40,0x33,0xff,0,0,25,0,165,0,230,82,88,180,60,255,32,239,0x99,
        ]).unwrap());
        state.received_at = Some(Instant::now());
        host.publish();
        let snap = rx.borrow().clone();
        let sample = snap.carta.as_ref().unwrap().sample.as_ref().unwrap();
        assert_eq!(sample.current_temp_f, None);
        assert_eq!(sample.reported_setting_f, None);
        assert_eq!(sample.battery_percent, Some(82));
        assert_eq!(sample.charging, None);
        assert_eq!(sample.selection, crate::snapshot::CartaSelection::Unknown);
        assert_eq!(sample.preset, None);
        let json = serde_json::to_value(sample).unwrap();
        assert!(json["reported_setting_f"].is_null() && json["charging"].is_null());
        assert_eq!(serde_json::from_value::<CartaStatusView>(json).unwrap(), *sample);
        host.carta_state.as_mut().unwrap().connected = false;
        host.set_connection(ConnStatus::Error, "CARTA disconnected");
        host.connection.device_id = Some("fixture".into());
        host.publish();
        assert!(rx.borrow().carta.as_ref().is_some_and(|c| !c.connected && c.sample.is_none()));
        assert_eq!(rx.borrow().connection.status, ConnStatus::Error);
        assert_eq!(rx.borrow().connection.device_id.as_deref(), Some("fixture"));
    }

    #[tokio::test]
    async fn terminal_carta_retains_cleanup_owner_until_close_and_cannot_revive() {
        let (tx, rx) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), tx, mpsc::unbounded_channel().0);
        let (release_cleanup, cleanup_released) = oneshot::channel();
        let cleanup = tokio::spawn(async move { cleanup_released.await.unwrap(); });
        let (monitor, mut stopped) = CartaMonitor::fixture_with_cleanup(cleanup);
        let waiting = monitor.subscribe().borrow().clone();
        host.carta_identity = Some((monitor.name.clone(), None));
        host.carta_state = Some(waiting.clone());
        host.carta_monitor = Some(monitor);
        host.carta_generation = 7;
        host.carta_started_at = Some(Instant::now());
        host.set_connection(ConnStatus::Connected, "waiting");
        host.connection.device_id = Some("fixture-id".into());
        host.publish();
        let terminal = CartaMonitorState { connected: false, telemetry: None, received_at: None };
        host.accept_carta_status(6, terminal.clone());
        assert_eq!(rx.borrow().connection.status, ConnStatus::Connected);
        host.accept_carta_status(7, terminal);
        assert!(host.carta_monitor.is_some(), "terminal monitor still owns unfinished cleanup");
        assert!(matches!(stopped.try_recv(), Err(oneshot::error::TryRecvError::Empty)));
        assert_eq!(rx.borrow().connection.status, ConnStatus::Error);
        assert_eq!(rx.borrow().connection.device_id.as_deref(), Some("fixture-id"));
        assert!(rx.borrow().carta.as_ref().is_some_and(|v| !v.connected && v.stale && v.sample.is_none()));
        host.accept_carta_status(7, waiting); // same generation cannot revive terminal status
        assert_eq!(rx.borrow().connection.status, ConnStatus::Error);
        assert!(rx.borrow().carta.as_ref().is_some_and(|v| !v.connected));

        // The real close path must signal the old owner, then await its task
        // before returning to the serialized dispatcher for a new connection.
        {
            let close = host.disconnect_carta();
            tokio::pin!(close);
            tokio::select! {
                biased;
                _ = &mut close => panic!("close returned before the old cleanup task finished"),
                signal = &mut stopped => signal.unwrap(),
            }
            release_cleanup.send(()).unwrap();
            close.await;
        }
        host.publish();
        assert!(host.carta_monitor.is_none() && host.carta_identity.is_none());
        assert_eq!(host.carta_generation, 8);
        assert!(rx.borrow().carta.is_none());
        assert_eq!(rx.borrow().connection.status, ConnStatus::Disconnected);
    }

    #[tokio::test]
    async fn disconnected_carta_keeps_identity_and_can_be_closed() {
        let (tx, rx) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(Arc::new(StdMutex::new(Store::load_in_memory())), tx, mpsc::unbounded_channel().0);
        host.carta_identity = Some(("Fixture".into(), None));
        host.carta_state = Some(CartaMonitorState { connected: false, telemetry: None, received_at: None });
        host.carta_generation = 9;
        host.set_connection(ConnStatus::Connected, "live");
        host.connection.device_id = Some("fixture-id".into());
        let device_id = host.connection.device_id.take();
        host.set_connection(ConnStatus::Error, "CARTA disconnected");
        host.connection.device_id = device_id;
        host.publish();
        let snap = rx.borrow().clone();
        assert_eq!(snap.connection.device_id.as_deref(), Some("fixture-id"));
        assert!(snap.carta.as_ref().is_some_and(|c| !c.connected));
        assert!(host.handle_op(Op::DisconnectCarta { id: "other".into(), generation: 9 }).await.is_err());
        assert!(host.handle_op(Op::DisconnectCarta { id: "fixture-id".into(), generation: 8 }).await.is_err());
        host.handle_op(Op::DisconnectCarta { id: "fixture-id".into(), generation: 9 }).await.unwrap();
        host.publish();
        assert!(rx.borrow().carta.is_none());
        assert_eq!(rx.borrow().connection.status, ConnStatus::Disconnected);
        assert!(rx.borrow().connection.device_id.is_none());
    }

    #[tokio::test]
    async fn timed_start_applies_temporary_duration_override_without_touching_profile_or_target() {
        for family in [Family::Peak, Family::Proxy] {
            let store = Arc::new(StdMutex::new(Store::load_in_memory()));
            let (tx, _) = watch::channel(Arc::new(Snapshot::default()));
            let mut host = Host::new(store, tx, mpsc::unbounded_channel().0);
            let dev = PuffcoDevice::open(virtual_link(family, "Timed duration fixture")).await.unwrap();
            let mut profile = dev.read_profile_verified(0).await.unwrap();
            profile.temp_f = 480.0;
            profile.duration_s = 40.0;
            dev.write_profile(&profile).await.unwrap();
            let profile = dev.read_profile_verified(0).await.unwrap();
            host.profiles[0] = profile.clone();
            host.active_slot = Some(0);
            host.dev = Some(dev.clone());
            host.handle_op(Op::StartTimed { slot: Some(0), duration_s: 120.0 }).await.unwrap();
            let override_s = dev.read_f("time_override").await.unwrap();
            assert!((override_s - (120.0 - profile.duration_s)).abs() < 0.05, "{family:?} time override {override_s}");
            assert!(dev.read_f("temp_override").await.unwrap().abs() < 0.01, "{family:?} temperature override must remain zero");
            assert_eq!(dev.read_profile_verified(0).await.unwrap(), profile, "{family:?} saved profile must stay unchanged");
            let pending = host.pending_start.as_ref().expect("pending start hint");
            assert_eq!(pending.slot, 0);
            assert_eq!(pending.planned_s, 120.0);
            host.handle_op(Op::Stop).await.unwrap();
            host.drop_device(ConnStatus::Disconnected, "fixture done".into()).await;
            assert!(host.timed_plan_s.is_none());
        }
    }

    #[tokio::test]
    async fn timed_start_stops_session_when_time_override_is_rejected() {
        let store = Arc::new(StdMutex::new(Store::load_in_memory()));
        let (tx, _) = watch::channel(Arc::new(Snapshot::default()));
        let mut host = Host::new(store, tx, mpsc::unbounded_channel().0);
        let dev = PuffcoDevice::open(crate::virtual_dev::proxy_link_rejecting_time_override()).await.unwrap();
        host.active_slot = Some(0);
        host.dev = Some(dev.clone());
        let err = host.handle_op(Op::StartTimed { slot: Some(0), duration_s: 120.0 }).await.unwrap_err().to_string();
        assert!(err.contains("session was stopped"), "{err}");
        assert!(host.pending_start.is_none());
        assert!(host.timed_plan_s.is_none());
        assert_eq!(dev.read_state().await.unwrap(), OpState::Idle);
    }
}
