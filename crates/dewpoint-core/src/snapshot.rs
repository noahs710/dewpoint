use crate::achievements::{AchievementView, Counters, LevelInfo};
use crate::ble::ScannedDevice;
use crate::codec::Rgb;
use crate::curve::Curve;
use crate::daily::DailyInfo;
use crate::fields::{ChamberType, DeviceFamily, Family, OpState};
use crate::lantern::{LanternKind, LedParams};
use crate::led_scene::LedScene;
use crate::led_show::LedShow;
use crate::profile::Profile;
use crate::scoring::{LiveScore, MeasuredSessionQuality, SessionKind, TracePoint};
use crate::session::SessionRecord;
use crate::store::{LedSchedule, Settings};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConnStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ConnectionInfo {
    #[serde(default)]
    pub device_id: Option<String>,
    pub status: ConnStatus,
    pub detail: String,
}

/// CARTA 2/Sport interoperability preview: observed read-only BLE status.
/// This type is deliberately separate from Puffco's heater/control telemetry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CartaPreviewInfo {
    pub name: String,
    pub model_hint: Option<String>,
    pub connected: bool,
    pub stale: bool,
    pub sample: Option<CartaStatusView>,
}

/// Read-only selection evidence. Unknown is distinct from a reported manual slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CartaSelection {
    Manual,
    Preset,
    Standby,
    #[default]
    Unknown,
}
impl From<crate::carta_protocol::Selection> for CartaSelection {
    fn from(value: crate::carta_protocol::Selection) -> Self {
        use crate::carta_protocol::Selection;
        match value {
            Selection::Manual => Self::Manual,
            Selection::Preset => Self::Preset,
            Selection::Standby => Self::Standby,
            Selection::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CartaStatusView {
    pub current_temp_f: Option<f32>,
    /// Reported concentrate setting, not a verified active-session target.
    /// Unknown unit is null, not a non-finite sentinel in JSON.
    #[serde(default)]
    pub reported_setting_f: Option<f32>,
    /// Reported percent (0..=100), or unavailable when the device reports an invalid byte.
    /// Valid numbers retain their existing JSON shape; unavailable is represented by null.
    #[serde(default)]
    pub battery_percent: Option<u8>,
    /// Reported charging state; null when the status byte is not a known 0 or 1.
    #[serde(default)]
    pub charging: Option<bool>,
    pub atomizer_present: bool,
    pub remaining_s: u8,
    /// Numeric preset retained for API clients, populated only on an observed preset.
    pub preset: Option<u8>,
    #[serde(default)]
    pub selection: CartaSelection,
    pub age_ms: u64,
}

impl CartaStatusView {
    /// Keep externally constructed or deserialized invalid values out of presentation too.
    pub fn reported_battery_percent(&self) -> Option<u8> {
        self.battery_percent.filter(|v| *v <= 100)
    }
    pub fn battery_display(&self) -> String {
        self.reported_battery_percent().map(|v| format!("{v}%"))
            .unwrap_or_else(|| "Unavailable".into())
    }
    pub fn reported_setting_f(&self) -> Option<f32> {
        self.reported_setting_f.filter(|v| v.is_finite() && *v > 0.0)
    }
    /// Wording for reported selection; missing/unknown never becomes Manual.
    pub fn preset_label(&self) -> String {
        match (self.selection, self.preset) {
            (CartaSelection::Manual, None) => "Manual".into(),
            (CartaSelection::Preset, Some(n @ 1..=5)) => format!("Preset {n}"),
            (CartaSelection::Standby, None) => "Standby".into(),
            _ => "Unknown".into(),
        }
    }
    pub fn charging_label(&self) -> &'static str {
        match self.charging {
            Some(true) => "Charging",
            Some(false) => "Not charging",
            None => "Charge status unavailable",
        }
    }
    /// Battery row heading for the CARTA status panel, independent from charge availability.
    pub fn battery_label(&self) -> &'static str {
        if self.charging == Some(true) { "Charging" } else { "Battery" }
    }
}


#[cfg(test)]
mod carta_status_tests {
    use super::*;
    #[test]
    fn carta_status_roundtrips_known_and_unknown_json_fields() {
        for (setting, charging, selection, preset, label, charge_label) in [
            (Some(446.0), Some(true), CartaSelection::Preset, Some(3), "Preset 3", "Charging"),
            (Some(480.0), Some(false), CartaSelection::Manual, None, "Manual", "Not charging"),
            (None, None, CartaSelection::Standby, None, "Standby", "Charge status unavailable"),
            (None, None, CartaSelection::Unknown, None, "Unknown", "Charge status unavailable"),
        ] {
            let sample = CartaStatusView { current_temp_f: Some(77.0), reported_setting_f: setting,
                battery_percent: Some(82), charging, atomizer_present: true, remaining_s: 0,
                preset, selection, age_ms: 4 };
            let value = serde_json::to_value(&sample).unwrap();
            assert_eq!(value["reported_setting_f"], serde_json::json!(setting));
            assert_eq!(value["charging"], serde_json::json!(charging));
            assert_eq!(value["preset"], serde_json::json!(preset));
            assert_eq!(value["selection"], serde_json::json!(selection));
            assert_eq!(serde_json::from_value::<CartaStatusView>(value).unwrap(), sample);
            assert_eq!(sample.preset_label(), label);
            assert_eq!(sample.charging_label(), charge_label);
        }
        let legacy = serde_json::json!({"current_temp_f": 77.0, "reported_setting_f": 446.0,
            "battery_percent": 82, "charging": false, "atomizer_present": true,
            "remaining_s": 0, "preset": null, "age_ms": 4});
        let mut sample: CartaStatusView = serde_json::from_value(legacy).unwrap();
        assert_eq!(sample.selection, CartaSelection::Unknown);
        assert_eq!(sample.preset_label(), "Unknown");
        sample.selection = CartaSelection::Preset;
        sample.preset = Some(255);
        assert_eq!(sample.preset_label(), "Unknown");
        sample.reported_setting_f = Some(f32::NAN);
        assert_eq!(sample.reported_setting_f(), None);
    }
}

impl Snapshot {
    /// Family of the device currently described by the snapshot (CARTA preview wins).
    pub fn connected_device_family(&self) -> Option<DeviceFamily> {
        if self.carta.is_some() {
            Some(DeviceFamily::Carta)
        } else {
            self.device.as_ref().map(|d| DeviceFamily::from_family(d.family))
        }
    }
    /// Family the UI must speak for: the connected device, or the last connected family.
    pub fn device_family(&self) -> DeviceFamily {
        self.connected_device_family()
            .unwrap_or(self.settings.last_device_family)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub name: String,
    pub serial: String,
    pub mac: String,
    pub family: Family,
    pub model: String,
    pub fw: String,
    pub fw_api: u32,
    pub hardware: u32,
    pub chamber: ChamberType,
    pub is_demo: bool,
    pub birthday: u32,
    pub uptime_s: f64,
    pub dabs_total: u32,
    pub dabs_per_day: f64,
    pub dabs_remaining: u32,
    pub odom_cycles: u32,
    pub odom_time_s: f64,
    pub trip_cycles: u32,
    pub max_soc: u8,
    pub low_batt_warn: u8,
    pub brightness: u8,
    pub stealth: bool,
    pub ready_mode: Option<u8>,
    pub device_name: String,
}

impl Default for DeviceInfo {
    fn default() -> Self {
        Self {
            name: String::new(),
            serial: String::new(),
            mac: String::new(),
            family: Family::Peak,
            model: String::new(),
            fw: String::new(),
            fw_api: 0,
            hardware: 0,
            chamber: ChamberType::Unknown,
            is_demo: false,
            birthday: 0,
            uptime_s: 0.0,
            dabs_total: 0,
            dabs_per_day: 0.0,
            dabs_remaining: 0,
            odom_cycles: 0,
            odom_time_s: 0.0,
            trip_cycles: 0,
            max_soc: 0,
            low_batt_warn: 0,
            brightness: 0,
            stealth: false,
            ready_mode: None,
            device_name: String::new(),
        }
    }
}

/// Host-side response/cycle timing for an accepted temperature read. These
/// observations measure the app's sample delivery, not the sensor's firmware
/// update rate; two reads may return the same underlying sample.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemperatureCadence {
    /// When the temperature response reached the host, before the other reads.
    pub received_unix_ms: u64,
    /// Monotonic interval from the preceding accepted response on this connection.
    pub sample_interval_ms: Option<u64>,
    /// Host time spent awaiting the temperature read (including transport/queue).
    pub temp_request_ms: u64,
    /// Time to collect all live reads/fallbacks, including this request.
    pub read_batch_ms: u64,
    /// Successful poll work through just before publication (excludes repaint,
    /// publication itself and separate outer-loop work). None until completed.
    pub poll_cycle_ms: Option<u64>,
}

/// Fresh secondary heater observation from the last accepted poll. Missing
/// readings are not measured zero Fahrenheit and are never filled from cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HeaterRawStatus {
    #[default]
    Unobserved,
    Measured,
    /// The device explicitly returned its documented unavailable sentinel.
    Unavailable,
    /// Transport, length, decoding or mandatory poll error.
    ReadFailed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveTelemetry {
    pub temp_f: f64,
    /// Effective target: curve setpoint while a curve runs, otherwise the device target.
    pub target_f: f64,
    pub heater_cmd_f: f64,
    /// Fresh measurement only; JSON null means unavailable, not zero.
    #[serde(default)]
    pub heater_raw_f: Option<f64>,
    #[serde(default)]
    pub heater_raw_status: HeaterRawStatus,
    pub heater_power: f64,
    pub state: OpState,
    pub elapsed_s: f64,
    pub total_s: f64,
    /// Planned length of the active session, including any temporary duration override.
    #[serde(default)]
    pub planned_s: f64,
    pub remaining_s: f64,
    pub session_target_f: f64,
    pub battery_pct: f64,
    pub charge_state: u8,
    pub charge_source: u8,
    pub charge_eta_min: f64,
    pub batt_volt: f64,
    pub batt_curr: f64,
    pub batt_temp_c: f64,
    pub batt_cap: f64,
    pub heating: bool,
    pub lantern_on: bool,
    pub lantern_remaining_s: f64,
    pub lantern_color: Rgb,
    pub updated_ms: u64,
    pub stale: bool,
    /// Additive, backwards-compatible live diagnostic; never used for control.
    #[serde(default)]
    pub temp_cadence: Option<TemperatureCadence>,
    /// Display-only stream identity. Never used in thermal/safety calculations.
    #[serde(default)]
    pub temp_display_epoch: Option<u64>,
    #[serde(default)]
    pub temp_display_sequence: Option<u64>,
}

impl Default for LiveTelemetry {
    fn default() -> Self {
        Self {
            temp_f: 0.0,
            target_f: 0.0,
            heater_cmd_f: 0.0,
            heater_raw_f: None,
            heater_raw_status: HeaterRawStatus::Unobserved,
            heater_power: 0.0,
            state: OpState::Unknown,
            elapsed_s: 0.0,
            total_s: 0.0,
            planned_s: 0.0,
            remaining_s: 0.0,
            session_target_f: 0.0,
            battery_pct: 0.0,
            charge_state: 0,
            charge_source: 3,
            charge_eta_min: 0.0,
            batt_volt: 0.0,
            batt_curr: 0.0,
            batt_temp_c: 0.0,
            batt_cap: 0.0,
            heating: false,
            lantern_on: false,
            lantern_remaining_s: 0.0,
            lantern_color: Rgb::default(),
            updated_ms: 0,
            stale: false,
            temp_cadence: None,
            temp_display_epoch: None,
            temp_display_sequence: None,
        }
    }
}

impl LiveTelemetry {
    pub fn charge_label(&self) -> &'static str {
        match self.charge_state {
            0 => "Charging",
            1 => "Charging (top-up)",
            2 => "Full",
            3 => "Charge paused",
            _ => "Not charging",
        }
    }

    pub fn charging(&self) -> bool {
        self.charge_source != 3 && self.charge_state <= 1
    }

    pub fn charge_source_label(&self) -> &'static str {
        match self.charge_source {
            0 => "USB-C",
            1 => "Qi charger",
            2 => "Power Dock",
            _ => "Battery",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct SessionInfo {
    pub active: bool,
    pub started_at: Option<String>,
    pub planned_s: f64,
    pub elapsed_s: f64,
    pub remaining_s: f64,
    pub target_f: f64,
    pub curve_run: bool,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CurvePhase {
    Preheat,
    Running,
    Stopping,
    Restoring,
}

impl CurvePhase {
    pub fn label(self) -> &'static str {
        match self {
            CurvePhase::Preheat => "Preheating",
            CurvePhase::Running => "Running",
            CurvePhase::Stopping => "Stopping",
            CurvePhase::Restoring => "Restoring profiles",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurveRunInfo {
    pub curve_id: String,
    pub curve_name: String,
    pub phase: CurvePhase,
    pub elapsed_s: f64,
    pub duration_s: f64,
    pub remaining_s: f64,
    pub setpoint_f: f64,
    pub actual_f: f64,
    pub peak_f: f64,
    pub driver: String,
    pub message: String,
    pub slot: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LanternInfo {
    pub kind: Option<LanternKind>,
    pub color: Rgb,
    pub active: bool,
    pub frame_rgb: Option<Rgb>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct PaletteInfo {
    pub id: String,
    pub name: String,
    /// Hex colours ("#rrggbb") in palette order.
    pub colors: Vec<String>,
}

/// What the connected device family can do with its LEDs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedCaps {
    pub family: String,
    pub brightness_channels: u8,
    pub min_brightness: u8,
    pub supports_raw_animation: bool,
    pub animations: Vec<u8>,
}

impl Default for LedCaps {
    fn default() -> Self {
        Self {
            family: "peak".into(),
            brightness_channels: 4,
            min_brightness: 38,
            supports_raw_animation: false,
            animations: vec![1, 5, 6, 7, 21],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedInfo {
    pub kind: Option<LanternKind>,
    pub color: Rgb,
    pub params: LedParams,
    pub palettes: Vec<PaletteInfo>,
    pub scenes: Vec<LedScene>,
    pub shows: Vec<LedShow>,
    pub active_show: Option<String>,
    pub show_progress: f64,
    pub auto_session_led: bool,
    pub schedule: LedSchedule,
    pub capabilities: LedCaps,
    pub brightness: u8,
    pub stealth: bool,
    pub message: String,
}

impl Default for LedInfo {
    fn default() -> Self {
        Self {
            kind: None,
            color: Rgb::default(),
            params: LedParams::default(),
            palettes: palettes_info(),
            scenes: crate::led_scene::scenes(),
            shows: crate::led_show::builtin_shows(),
            active_show: None,
            show_progress: 0.0,
            auto_session_led: false,
            schedule: LedSchedule::default(),
            capabilities: LedCaps::default(),
            brightness: 0,
            stealth: false,
            message: String::new(),
        }
    }
}

pub fn palettes_info() -> Vec<PaletteInfo> {
    crate::lantern::PALETTES
        .iter()
        .map(|p| PaletteInfo {
            id: p.id.to_string(),
            name: p.name.to_string(),
            colors: crate::lantern::palette_hexes(p),
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ScanInfo {
    pub scanning: bool,
    /// Automatic acquisition has not yet begun connecting. A user may cancel
    /// that intent; the discovery scan itself can still complete normally.
    #[serde(default)]
    pub auto_connecting: bool,
    pub devices: Vec<ScannedDevice>,
    pub error: Option<String>,
    pub last_scan: Option<String>,
    pub bluetooth_on: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ActivityEntry {
    pub at: String,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ApiInfo {
    pub running: bool,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct StatsView {
    pub total_sessions: u32,
    pub completed_sessions: u32,
    pub total_xp: u32,
    pub best_score: f64,
    pub avg_score: f64,
    pub total_time_s: f64,
    pub streak_days: u32,
    pub active_days: u32,
    pub unlocked_count: u32,
    pub total_achievements: u32,
    pub best_grade: String,
    pub counters: Counters,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    pub started_at: String,
    pub ended_at: String,
    pub device_name: String,
    pub family: Family,
    pub kind: SessionKind,
    pub title: String,
    pub profile_slot: Option<u8>,
    pub curve_id: Option<String>,
    pub planned_duration_s: f64,
    pub duration_s: f64,
    pub target_temp_f: f64,
    pub grade: String,
    pub total: f64,
    pub xp: u32,
    pub tags: Vec<String>,
    pub avg_temp_f: f64,
    pub max_temp_f: f64,
    pub mean_abs_error_f: f64,
    pub extraction_pct: f64,
    pub stability_f: f64,
    pub completion_pct: f64,
    pub trace_len: usize,
    #[serde(default)]
    pub scoring_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<MeasuredSessionQuality>,
}

impl From<&SessionRecord> for SessionSummary {
    fn from(r: &SessionRecord) -> Self {
        let m = r.score.as_ref().map(|s| s.metrics);
        Self {
            id: r.id.clone(),
            started_at: r.started_at.clone(),
            ended_at: r.ended_at.clone(),
            device_name: r.device_name.clone(),
            family: r.family,
            kind: r.kind,
            title: r.display_title(),
            profile_slot: r.profile_slot,
            curve_id: r.curve_id.clone(),
            planned_duration_s: r.planned_duration_s,
            duration_s: r.duration_s(),
            target_temp_f: r.target_temp_f,
            grade: r.grade().to_string(),
            total: r.total(),
            xp: r.xp(),
            tags: r.tags().to_vec(),
            avg_temp_f: m.map(|m| m.avg_temp_f).unwrap_or(0.0),
            max_temp_f: m.map(|m| m.max_temp_f).unwrap_or(0.0),
            mean_abs_error_f: m.map(|m| m.mean_abs_error_f).unwrap_or(0.0),
            extraction_pct: m.map(|m| m.extraction_pct).unwrap_or(0.0),
            stability_f: m.map(|m| m.stability_f).unwrap_or(0.0),
            completion_pct: m.map(|m| m.completion_pct).unwrap_or(0.0),
            trace_len: r.trace.len(),
            scoring_version: r.score.as_ref().map_or(0, |s| s.scoring_version),
            measurement: r.score.as_ref().and_then(|s| s.measurement),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snapshot {
    pub app_version: String,
    pub connection: ConnectionInfo,
    pub device: Option<DeviceInfo>,
    #[serde(default)]
    pub carta: Option<CartaPreviewInfo>,
    #[serde(skip)]
    pub carta_generation: u64,
    pub live: LiveTelemetry,
    pub profiles: Vec<Profile>,
    #[serde(skip)]
    pub reset_target_f: Option<f64>,
    pub active_slot: Option<u8>,
    pub session: SessionInfo,
    pub trace: Vec<TracePoint>,
    pub live_score: Option<LiveScore>,
    pub last_result: Option<SessionRecord>,
    pub celebrations: Vec<AchievementView>,
    pub curve_run: Option<CurveRunInfo>,
    pub curves: Vec<Curve>,
    pub lantern: LanternInfo,
    #[serde(default)]
    pub led: LedInfo,
    pub settings: Settings,
    pub sessions: Vec<SessionSummary>,
    pub achievements: Vec<AchievementView>,
    pub level: LevelInfo,
    pub stats: StatsView,
    pub scan: ScanInfo,
    pub activity: Vec<ActivityEntry>,
    pub api: ApiInfo,
    pub daily: DailyInfo,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            connection: ConnectionInfo::default(),
            device: None,
            carta: None,
            carta_generation: 0,
            live: LiveTelemetry::default(),
            reset_target_f: None,
            profiles: (0..crate::profile::SLOT_COUNT as u8).map(crate::profile::Profile::default_slot).collect(),
            active_slot: None,
            session: SessionInfo::default(),
            trace: Vec::new(),
            live_score: None,
            last_result: None,
            celebrations: Vec::new(),
            curve_run: None,
            curves: Vec::new(),
            lantern: LanternInfo { kind: Some(LanternKind::Static), color: Rgb::default(), active: false, frame_rgb: None, message: String::new() },
            led: LedInfo::default(),
            settings: Settings::default(),
            sessions: Vec::new(),
            achievements: Vec::new(),
            level: crate::achievements::level_for(0),
            stats: StatsView::default(),
            scan: ScanInfo::default(),
            activity: Vec::new(),
            api: ApiInfo { running: false, port: 8137 },
            daily: DailyInfo::default(),
        }
    }
}
