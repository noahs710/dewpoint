use serde::{Deserialize, Serialize};

/// Device family the app is currently showing: the connected device, or the last one remembered
/// when nothing is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceFamily {
    #[default]
    Peak,
    Proxy,
    Carta,
}

impl DeviceFamily {
    pub const fn from_family(family: Family) -> Self {
        match family {
            Family::Peak => Self::Peak,
            Family::Proxy => Self::Proxy,
        }
    }
    pub const fn puffco(self) -> Option<Family> {
        match self {
            Self::Peak => Some(Family::Peak),
            Self::Proxy => Some(Family::Proxy),
            Self::Carta => None,
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Peak => "Peak Pro",
            Self::Proxy => "Proxy",
            Self::Carta => "CARTA",
        }
    }
    pub const fn supports_flash_profiles(self) -> bool {
        !matches!(self, Self::Carta)
    }
    /// Label for the vapor control inside a flash profile slot.
    pub const fn vapor_label(self) -> &'static str {
        match self {
            Self::Peak => "Vapor intensity",
            Self::Proxy => "Vapor control",
            Self::Carta => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Family {
    Peak,
    Proxy,
}

impl Family {
    pub fn label(self) -> &'static str {
        match self {
            Family::Peak => "Peak Pro",
            Family::Proxy => "Proxy",
        }
    }
    pub fn series(self) -> u32 {
        match self {
            Family::Peak => 0,
            Family::Proxy => 1,
        }
    }
    pub fn from_series(series: u32) -> Family {
        if series == 1 {
            Family::Proxy
        } else {
            Family::Peak
        }
    }

    /// Numeric values observed in flash profiles. The Peak XL value is an exact
    /// f32 level observed on real Peak Pro firmware; this is not authorization
    /// to heat or author XL without a verified compatible chamber.
    pub fn supports_profile_intensity(self, intensity: f64) -> bool {
        (0.0..=1.0).contains(&intensity)
            || (self == Self::Peak && intensity == PEAK_XL_INTENSITY)
    }
}

/// Exact saved Peak Pro XL intensity on firmware 0.0.39/0.0.40 (f32 1.5).
/// Also confirmed by official Puffco web bundle index-f296f3f31006d636657b0f51640db143,
/// SHA-256 8316721efe15e9bcca290039430d63538bed4e449041f36e61dab23799d95376:
/// module 1396 maps the XL level to 1.5; module 3420 requires a Peak/XL chamber.
/// Puffco specifies the XL mode is available with a 3DXL chamber:
/// https://puffco.zendesk.com/hc/en-us/articles/45235375805083-What-is-XL-Vapor-Mode
pub const PEAK_XL_INTENSITY: f64 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    F32 { div: f32 },
    I32 { div: f32 },
    U32 { div: f32 },
    U16,
    U8,
    I8,
    /// Temperature, returned in °F.
    TempF,
    /// Seconds; div 0 = f32 seconds (Peak), otherwise i32 raw / div (Proxy).
    Seconds { div: f32 },
    /// 0..100 percent.
    Percent,
    /// Temperature delta, returned in °F delta.
    TempDelta { div: f32 },
    /// 0..1 intensity, plus the exact observed Peak XL value (1.5).
    /// Chamber-specific authorization remains with profile/engine admission.
    Intensity { div: f32 },
    Str,
    Mac,
    Bytes,
    Rgb,
}

#[derive(Debug, Clone, Copy)]
pub struct FieldDef {
    pub key: &'static str,
    pub path: &'static str,
    pub kind: Kind,
    pub rw: bool,
}

const fn f(key: &'static str, path: &'static str, kind: Kind, rw: bool) -> FieldDef {
    FieldDef { key, path, kind, rw }
}

static PEAK_FIELDS: &[FieldDef] = &[
    f("user_temp", "/p/app/htr/temp", Kind::TempF, false),
    f("heater_cmd", "/p/app/htr/tcmd", Kind::TempF, false),
    f("heater_raw", "/p/htr/temp", Kind::TempF, false),
    f("heater_power", "/p/htr/pwr", Kind::F32 { div: 0.0 }, false),
    f("state", "/p/app/stat/id", Kind::U8, false),
    f("elapsed", "/p/app/stat/elap", Kind::Seconds { div: 0.0 }, false),
    f("total_time", "/p/app/stat/tott", Kind::Seconds { div: 0.0 }, false),
    f("battery", "/p/bat/soc", Kind::Percent, false),
    f("charge_state", "/p/bat/chg/stat", Kind::U8, false),
    f("charge_source", "/p/bat/chg/src", Kind::U8, false),
    f("charge_eta", "/p/bat/chg/etf", Kind::F32 { div: 0.0 }, false),
    f("batt_volt", "/p/bat/volt", Kind::F32 { div: 0.0 }, false),
    f("batt_curr", "/p/bat/curr", Kind::F32 { div: 0.0 }, false),
    f("batt_temp", "/p/bat/temp", Kind::TempF, false),
    f("batt_cap", "/p/bat/cap", Kind::F32 { div: 0.0 }, false),
    f("active_slot", "/p/app/hcs", Kind::I8, true),
    f("mode_cmd", "/p/app/mc", Kind::U8, true),
    f("temp_override", "/p/app/tmpo", Kind::F32 { div: 0.0 }, true),
    f("time_override", "/p/app/timo", Kind::F32 { div: 0.0 }, true),
    f("chamber_type", "/p/htr/chmt", Kind::U8, false),
    f("session_target", "/p/app/thc/temp", Kind::TempF, true),
    f("dabs_remaining", "/p/app/info/drem", Kind::F32 { div: 0.0 }, false),
    f("dabs_per_day", "/p/app/info/dpd", Kind::F32 { div: 0.0 }, false),
    f("dabs_total", "/p/app/info/dtot", Kind::U32 { div: 0.0 }, false),
    f("odom_cycles", "/p/app/odom/0/nc", Kind::F32 { div: 0.0 }, false),
    f("odom_time", "/p/app/odom/0/tm", Kind::F32 { div: 0.0 }, false),
    f("trip_cycles", "/p/app/odom/1/nc", Kind::F32 { div: 0.0 }, true),
    f("serial", "/p/sys/hw/ser", Kind::Str, false),
    f("fw_api", "/p/sys/fw/api", Kind::U32 { div: 0.0 }, false),
    f("fw_version", "/p/sys/fw/ver", Kind::U32 { div: 0.0 }, false),
    f("fw_git", "/p/sys/fw/gith", Kind::Str, false),
    f("hw_model", "/p/sys/hw/mdcd", Kind::U32 { div: 0.0 }, false),
    f("hw_version", "/p/sys/hw/ver", Kind::U32 { div: 0.0 }, false),
    f("mac", "/p/sys/bt/mac", Kind::Mac, false),
    f("uptime", "/p/sys/uptm", Kind::F32 { div: 0.0 }, false),
    f("device_name", "/u/sys/name", Kind::Str, true),
    f("birthday", "/u/sys/bday", Kind::U32 { div: 0.0 }, true),
    f("stealth", "/u/app/ui/stlm", Kind::U8, true),
    f("brightness", "/u/app/ui/lbrt", Kind::Bytes, true),
    f("ready_slot", "/u/app/rdym/hc", Kind::F32 { div: 0.0 }, true),
    f("lantern_cmd", "/p/app/ltrn/cmd", Kind::U8, true),
    f("lantern_time", "/p/app/ltrn/time", Kind::F32 { div: 0.0 }, true),
    f("lantern_rem", "/p/app/ltrn/remt", Kind::F32 { div: 0.0 }, false),
    f("lantern_color", "/p/app/ltrn/colr", Kind::Rgb, true),
    f("max_soc", "/u/bat/msoc", Kind::F32 { div: 0.0 }, true),
    f("low_batt_warn", "/u/app/lbws", Kind::F32 { div: 0.0 }, true),
    f("device_time", "/p/sys/time", Kind::U32 { div: 0.0 }, false),
];

static PROXY_FIELDS: &[FieldDef] = &[
    f("user_temp", "/p/app/htr/temp", Kind::TempF, false),
    f("heater_cmd", "/p/app/htr/tcmd", Kind::TempF, false),
    // Official Toad (Proxy) registry exposes heaterTempcoTemp, the separate
    // read-only, temperature-coefficient-derived heater telemetry. The Peak
    // heaterTemp path is absent on Toad. It is not the commanded temperature.
    f("heater_raw", "/p/htr/tcrt", Kind::TempF, false),
    f("heater_power", "/p/htr/pwr", Kind::I32 { div: 1000.0 }, false),
    f("state", "/p/app/stat/id", Kind::U8, false),
    f("elapsed", "/p/app/stat/elap", Kind::Seconds { div: 200.0 }, false),
    f("total_time", "/p/app/stat/tott", Kind::Seconds { div: 200.0 }, false),
    f("battery", "/p/bat/soc", Kind::Percent, false),
    f("charge_state", "/p/bat/chg/stat", Kind::U8, false),
    f("charge_source", "/p/bat/chg/src", Kind::U8, false),
    f("charge_eta", "/p/bat/chg/etf", Kind::I32 { div: 0.0 }, false),
    f("batt_volt", "/p/bat/volt", Kind::I32 { div: 1000.0 }, false),
    f("batt_curr", "/p/bat/curr", Kind::I32 { div: 1000.0 }, false),
    f("batt_temp", "/p/bat/temp", Kind::TempF, false),
    f("batt_cap", "/p/bat/cap", Kind::I32 { div: 1000.0 }, false),
    f("active_slot", "/p/app/hcs", Kind::I8, true),
    f("mode_cmd", "/p/app/mc", Kind::U8, true),
    // Official Toad registry uses signed int32, with tenths Celsius and
    // 200 ticks/second respectively. Peak alone uses float32.
    f("temp_override", "/p/app/tmpo", Kind::I32 { div: 10.0 }, true),
    f("time_override", "/p/app/timo", Kind::Seconds { div: 200.0 }, true),
    f("chamber_type", "/p/htr/chmt", Kind::U8, false),
    f("session_target", "/p/app/thc/temp", Kind::TempF, true),
    f("dabs_remaining", "/p/app/info/drem", Kind::U32 { div: 256.0 }, false),
    f("dabs_per_day", "/p/app/info/dpd", Kind::U32 { div: 256.0 }, false),
    f("dabs_total", "/p/app/info/dtot", Kind::U32 { div: 256.0 }, false),
    f("odom_cycles", "/p/app/odom/0/nc", Kind::U32 { div: 0.0 }, false),
    f("odom_time", "/p/app/odom/0/tm", Kind::U32 { div: 0.0 }, false),
    f("trip_cycles", "/p/app/odom/1/nc", Kind::U32 { div: 0.0 }, true),
    f("serial", "/p/sys/hw/ser", Kind::Str, false),
    f("fw_api", "/p/sys/fw/api", Kind::U32 { div: 0.0 }, false),
    f("fw_version", "/p/sys/fw/ver", Kind::U32 { div: 0.0 }, false),
    f("fw_git", "/p/sys/fw/gith", Kind::Str, false),
    f("hw_model", "/p/sys/hw/mdcd", Kind::U32 { div: 0.0 }, false),
    f("hw_version", "/p/sys/hw/ver", Kind::U32 { div: 0.0 }, false),
    f("mac", "/p/sys/bt/mac", Kind::Mac, false),
    f("uptime", "/p/sys/uptm", Kind::U32 { div: 0.0 }, false),
    f("device_name", "/u/sys/name", Kind::Str, true),
    f("birthday", "/u/sys/bday", Kind::U32 { div: 0.0 }, true),
    f("stealth", "/u/app/ui/stlm", Kind::U8, true),
    f("brightness", "/u/app/ui/lbrt", Kind::Bytes, true),
    f("lantern_cmd", "/p/app/ltrn/cmd", Kind::U8, true),
    f("lantern_time", "/p/app/ltrn/time", Kind::Seconds { div: 200.0 }, true),
    f("lantern_rem", "/p/app/ltrn/remt", Kind::Seconds { div: 200.0 }, false),
    f("lantern_color", "/p/app/ltrn/colr", Kind::Rgb, true),
    f("max_soc", "/u/bat/msoc", Kind::I32 { div: 100.0 }, true),
    f("low_batt_warn", "/u/app/lbws", Kind::I32 { div: 100.0 }, true),
    f("device_time", "/p/sys/time", Kind::U32 { div: 0.0 }, false),
];

pub fn field(family: Family, key: &str) -> Option<&'static FieldDef> {
    let table = match family {
        Family::Peak => PEAK_FIELDS,
        Family::Proxy => PROXY_FIELDS,
    };
    table.iter().find(|d| d.key == key)
}

pub fn profile_path(slot: u8, leaf: &str) -> String {
    format!("/u/app/hc/{slot}/{leaf}")
}

pub fn profile_kind(leaf: &str, family: Family) -> Option<Kind> {
    match leaf {
        "name" => Some(Kind::Str),
        "temp" => Some(Kind::TempF),
        "time" => Some(Kind::Seconds { div: proxy_div(200.0, family) }),
        "colr" => Some(Kind::Rgb),
        "btmp" => Some(Kind::TempDelta { div: proxy_div(10.0, family) }),
        "btim" => Some(Kind::Seconds { div: proxy_div(200.0, family) }),
        "intn" => Some(Kind::Intensity { div: proxy_div(256.0, family) }),
        _ => None,
    }
}

fn proxy_div(v: f32, family: Family) -> f32 {
    match family {
        Family::Peak => 0.0,
        Family::Proxy => v,
    }
}

/// Operating states resolved from the per-family state enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpState {
    Off,
    Sleep,
    Idle,
    TempSelect,
    Preheat,
    Active,
    Fade,
    Version,
    BattLevel,
    FactoryTest,
    Bonding,
    Heating,
    CoolDown,
    Unknown,
}

impl OpState {
    pub fn from_raw(family: Family, raw: u8) -> OpState {
        match (family, raw) {
            // Official Peak and Proxy enumerate 0..=2 as initialization,
            // not an idle device. Keep unsupported initialization states
            // unverified so neither idle selection nor Start can admit them.
            (_, 0..=2) => OpState::Unknown,
            (_, 3) => OpState::Off,
            (_, 4) => OpState::Sleep,
            (_, 5) => OpState::Idle,
            (_, 6) => OpState::TempSelect,
            (_, 7) => OpState::Preheat,
            (_, 8) => OpState::Active,
            (Family::Peak, 9) => OpState::Fade,
            (Family::Peak, 10) | (Family::Proxy, 9) => OpState::Version,
            (Family::Peak, 11) | (Family::Proxy, 10) => OpState::BattLevel,
            (Family::Peak, 12) | (Family::Proxy, 11) => OpState::FactoryTest,
            (Family::Peak, 13) | (Family::Proxy, 12) => OpState::Bonding,
            _ => OpState::Unknown,
        }
    }

    pub fn is_heating(self) -> bool {
        matches!(self, OpState::Preheat | OpState::Active | OpState::Fade | OpState::Heating)
    }

    pub fn is_ready(self) -> bool {
        matches!(self, OpState::Active | OpState::Heating)
    }

    pub fn label(self) -> &'static str {
        match self {
            OpState::Off => "Off",
            OpState::Sleep => "Sleeping",
            OpState::Idle => "Idle",
            OpState::TempSelect => "Selecting temp",
            OpState::Preheat => "Preheating",
            OpState::Active => "Heating",
            OpState::Fade => "Fading",
            OpState::Version => "Showing version",
            OpState::BattLevel => "Showing battery",
            OpState::FactoryTest => "Factory test",
            OpState::Bonding => "Pairing mode",
            OpState::Heating => "Heating",
            OpState::CoolDown => "Cooling down",
            OpState::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamberType {
    None,
    Classic,
    Xl,
    ThreeD,
    Toad,
    Unknown,
}

impl ChamberType {
    /// Toad's raw heaterType scale maps 0 to no chamber and 1 to the Proxy
    /// chamber enum (4); other bytes are not valid Toad chamber readings.
    pub fn from_wire(family: Family, raw: u8) -> Self {
        match family {
            Family::Peak => Self::from_raw(raw),
            Family::Proxy => match raw {
                0 => Self::None,
                1 => Self::Toad,
                _ => Self::Unknown,
            },
        }
    }

    pub fn from_raw(raw: u8) -> Self {
        match raw {
            0 => ChamberType::None,
            1 => ChamberType::Classic,
            2 => ChamberType::Xl,
            3 => ChamberType::ThreeD,
            4 => ChamberType::Toad,
            _ => ChamberType::Unknown,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ChamberType::None => "No atomizer",
            ChamberType::Classic => "Classic",
            ChamberType::Xl => "3DXL",
            ChamberType::ThreeD => "3D",
            ChamberType::Toad => "Proxy chamber",
            ChamberType::Unknown => "Unknown",
        }
    }
}

pub const START_MIN_BATTERY_PCT: f64 = 12.0;
pub const UI_TEMP_MIN_F: f64 = 400.0;
pub const UI_TEMP_MAX_F: f64 = 644.0;
pub const UI_DURATION_MIN_S: f64 = 15.0;
pub const UI_DURATION_MAX_S: f64 = 120.0;
pub const UI_BOOST_TEMP_MIN_F: f64 = 1.0;
pub const UI_BOOST_TEMP_MAX_F: f64 = 36.0;
pub const UI_BOOST_TIME_MIN_S: f64 = 1.0;
pub const UI_BOOST_TIME_MAX_S: f64 = 60.0;
pub const UI_BRIGHTNESS_MIN: f64 = 38.25;
pub const UI_BRIGHTNESS_MAX: f64 = 255.0;

pub const SAFE_TEMP_MIN_F: f64 = 350.0;
pub const SAFE_TEMP_MAX_F: f64 = 590.0;
pub const EMERGENCY_TEMP_F: f64 = 600.0;
/// Authored/read-back profile values can differ from the physical safety range.
/// Never use the display range as a heater-command bound.
pub const PROFILE_AUTHOR_TEMP_MAX_F: f64 = SAFE_TEMP_MAX_F;
pub const EMERGENCY_CUTOFF_MIN_F: f64 = 400.0;
pub const EMERGENCY_CUTOFF_MAX_F: f64 = 644.0;

/// The persisted cutoff is an explicit threshold, not a sentinel. A missing
/// old field is handled by Store deserialization; an invalid present value
/// must not be substituted with a higher threshold.
pub fn validated_emergency_cutoff_f(value: f64) -> Option<f64> {
    (EMERGENCY_CUTOFF_MIN_F..=EMERGENCY_CUTOFF_MAX_F).contains(&value).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_thermal_registry_is_distinct_and_chamber_scale_is_family_specific() {
        let peak = field(Family::Peak, "heater_raw").unwrap();
        let proxy = field(Family::Proxy, "heater_raw").unwrap();
        assert_eq!(peak.path, "/p/htr/temp");
        assert_eq!(proxy.path, "/p/htr/tcrt");
        assert_eq!(proxy.kind, Kind::TempF);
        assert_ne!(proxy.path, field(Family::Proxy, "user_temp").unwrap().path);
        assert_ne!(proxy.path, field(Family::Proxy, "heater_cmd").unwrap().path);
        assert_eq!(ChamberType::from_wire(Family::Peak, 1), ChamberType::Classic);
        assert_eq!(ChamberType::from_wire(Family::Proxy, 0), ChamberType::None);
        assert_eq!(ChamberType::from_wire(Family::Proxy, 1), ChamberType::Toad);
        for raw in [2, 3, 4, 255] {
            assert_eq!(ChamberType::from_wire(Family::Proxy, raw), ChamberType::Unknown);
        }
    }

    #[test]
    fn registry_has_core_fields_for_both_families() {
        for fam in [Family::Peak, Family::Proxy] {
            for key in [
                "user_temp", "heater_cmd", "state", "elapsed", "battery", "charge_state", "active_slot",
                "mode_cmd", "temp_override", "time_override", "chamber_type", "device_name", "stealth",
                "brightness", "lantern_color", "lantern_cmd", "odom_cycles", "fw_version",
                "session_target",
            ] {
                let d = field(fam, key).unwrap_or_else(|| panic!("missing {key}"));
                assert!(d.path.starts_with('/'));
            }
        }
        assert!(field(Family::Peak, "device_name").unwrap().rw);
        assert!(!field(Family::Proxy, "mode_cmd").unwrap().rw == false);
        assert!(field(Family::Peak, "ready_slot").is_some());
        assert!(field(Family::Proxy, "ready_slot").is_none());
    }

    #[test]
    fn state_mapping() {
        assert_eq!(OpState::from_raw(Family::Peak, 7), OpState::Preheat);
        assert_eq!(OpState::from_raw(Family::Peak, 9), OpState::Fade);
        assert_eq!(OpState::from_raw(Family::Proxy, 9), OpState::Version);
        assert_eq!(OpState::from_raw(Family::Proxy, 12), OpState::Bonding);
        assert!(OpState::from_raw(Family::Peak, 7).is_heating());
        assert!(!OpState::from_raw(Family::Peak, 5).is_heating());
    }

    #[test]
    fn official_initialization_and_sleep_states_are_never_idle_admitted() {
        for family in [Family::Peak, Family::Proxy] {
            for raw in 0..=2 {
                assert_eq!(OpState::from_raw(family, raw), OpState::Unknown);
            }
            assert_eq!(OpState::from_raw(family, 3), OpState::Off);
            assert_eq!(OpState::from_raw(family, 4), OpState::Sleep);
            assert_eq!(OpState::from_raw(family, 5), OpState::Idle);
            assert_eq!(OpState::from_raw(family, 6), OpState::TempSelect);
            assert_eq!(OpState::from_raw(family, 7), OpState::Preheat);
            assert_eq!(OpState::from_raw(family, 8), OpState::Active);
            let idle_codes: Vec<_> = (0u8..=255)
                .filter(|&raw| matches!(OpState::from_raw(family, raw), OpState::Idle | OpState::TempSelect))
                .collect();
            assert_eq!(idle_codes, vec![5, 6]);
            assert!(!OpState::from_raw(family, 4).is_heating());
            assert!(OpState::from_raw(family, 7).is_heating());
            assert!(OpState::from_raw(family, 8).is_heating());
        }
    }

    #[test]
    fn profile_kinds_differ_by_family() {
        assert_eq!(profile_kind("time", Family::Peak), Some(Kind::Seconds { div: 0.0 }));
        assert_eq!(profile_kind("time", Family::Proxy), Some(Kind::Seconds { div: 200.0 }));
        assert_eq!(profile_kind("temp", Family::Proxy), Some(Kind::TempF));
        assert_eq!(profile_kind("nope", Family::Proxy), None);
    }
}
