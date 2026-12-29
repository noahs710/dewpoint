use crate::codec::Rgb;
use crate::error::CoreError;
use crate::fields::*;
use crate::lantern::{LanternKind, LedParams};
use serde::{Deserialize, Serialize};

pub const SLOT_COUNT: usize = 4;

/// Compact 8-byte lumaAnim values both Puffco families advertise (matches `PuffcoDevice::led_caps`).
pub const PROFILE_ANIMATIONS: &[u8] = &[1, 5, 6, 7, 21];

/// Flash-profile controls a Puffco family actually supports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfileCaps {
    pub family: Family,
    pub temperature: bool,
    pub duration: bool,
    pub vapor_intensity: bool,
    /// Wire quantization of `intn` (0 = continuous float, Proxy = 1/256 integer steps).
    pub intensity_step: f64,
    /// Peak keeps boost temperature/time in flash profiles; Proxy profiles expose fewer vapor
    /// options and their boost leaves are left untouched on save.
    pub boost: bool,
    /// Native mood depends on the observed family-specific LED3 format.
    pub native_mood: bool,
    pub color: bool,
    /// Compact 8-byte lumaAnim selector is available on Proxy only.
    pub raw_animation: bool,
    pub animations: &'static [u8],
}

impl ProfileCaps {
    pub fn quantize_intensity(self, value: f64) -> f64 {
        // Quantization must not turn an unsupported numeric input into a
        // supported value (e.g. a Proxy 1.001 rounded down to 1.0).
        if self.intensity_step > 0.0 && self.family.supports_profile_intensity(value) {
            let raw = 1.0 / self.intensity_step;
            (value * raw).round() / raw
        } else {
            value
        }
    }
    pub fn animation_supported(self, anim: u8) -> bool {
        self.raw_animation && self.animations.contains(&anim)
    }
}

impl Family {
    pub fn profile_caps(self) -> ProfileCaps {
        let intensity = profile_kind("intn", self);
        let step = match intensity {
            Some(Kind::Intensity { div }) if div > 0.0 => 1.0 / div as f64,
            _ => 0.0,
        };
        match self {
            Family::Peak => ProfileCaps {
                family: Family::Peak,
                temperature: profile_kind("temp", self).is_some(),
                duration: profile_kind("time", self).is_some(),
                vapor_intensity: intensity.is_some(),
                intensity_step: step,
                boost: profile_kind("btmp", self).is_some() && profile_kind("btim", self).is_some(),
                native_mood: true,
                color: profile_kind("colr", self).is_some(),
                raw_animation: false,
                animations: PROFILE_ANIMATIONS,
            },
            Family::Proxy => ProfileCaps {
                family: Family::Proxy,
                temperature: profile_kind("temp", self).is_some(),
                duration: profile_kind("time", self).is_some(),
                vapor_intensity: intensity.is_some(),
                intensity_step: step,
                boost: false,
                native_mood: true,
                color: profile_kind("colr", self).is_some(),
                raw_animation: true,
                animations: PROFILE_ANIMATIONS,
            },
        }
    }
}

pub const SLOT_COLORS: [Rgb; 4] = [
    Rgb { r: 95, g: 227, b: 216, anim: 1 },
    Rgb { r: 200, g: 242, b: 90, anim: 1 },
    Rgb { r: 156, g: 123, b: 255, anim: 1 },
    Rgb { r: 255, g: 111, b: 181, anim: 1 },
];

/// Intent for a profile save. Missing intent preserves old API RGB edits only
/// when the device's complete current lighting register is a known simple color.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProfileLighting {
    #[default]
    Legacy,
    Preserve,
    Color,
    Mood { kind: LanternKind, params: LedParams },
}

/// Observed wire format; never trusted as authorization to overwrite the register.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProfileLightingFormat {
    #[default]
    Unknown,
    Compact,
    CborColor,
    CborMood,
    ToadCborColor,
    ToadCborMood,
    Opaque,
}

impl ProfileLightingFormat {
    pub fn supports_native_mood(self, family: Family) -> bool {
        matches!((family, self),
            (Family::Peak, Self::CborColor | Self::CborMood)
            | (Family::Proxy, Self::ToadCborColor | Self::ToadCborMood))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub slot: u8,
    pub name: String,
    pub temp_f: f64,
    pub duration_s: f64,
    pub color: Rgb,
    #[serde(default)]
    pub lighting: ProfileLighting,
    #[serde(default)]
    pub lighting_format: ProfileLightingFormat,
    pub boost_temp_f: f64,
    pub boost_time_s: f64,
    pub intensity: f64,
}

impl Profile {
    pub fn default_slot(slot: u8) -> Self {
        let (name, t, d) = match slot {
            0 => ("Low & Slow", 480.0, 50.0),
            1 => ("Balanced", 505.0, 45.0),
            2 => ("Flavor Saver", 455.0, 60.0),
            _ => ("Cloud Machine", 545.0, 40.0),
        };
        Profile {
            slot,
            name: name.to_string(),
            temp_f: t,
            duration_s: d,
            color: SLOT_COLORS[slot as usize % SLOT_COUNT],
            lighting: ProfileLighting::Legacy,
            lighting_format: ProfileLightingFormat::Unknown,
            boost_temp_f: 10.0,
            boost_time_s: 15.0,
            intensity: 0.5,
        }
    }

    pub fn supports_native_mood(&self, family: Family, kind: LanternKind, params: &LedParams) -> bool {
        if !self.lighting_format.supports_native_mood(family) { return false; }
        let Some(mood) = crate::lantern::mood(kind, self.color, &params.normalized()) else { return false };
        family == Family::Peak || crate::codec::encode_toad_mood(kind, &mood).is_some()
    }

    pub fn sanitized(mut self) -> Self {
        self.slot = self.slot.min(3);
        self.name = self.name.trim().chars().take(29).collect();
        if self.name.is_empty() {
            self.name = format!("Profile {}", self.slot + 1);
        }
        self.temp_f = self.temp_f.clamp(UI_TEMP_MIN_F, UI_TEMP_MAX_F);
        self.duration_s = self.duration_s.clamp(UI_DURATION_MIN_S, UI_DURATION_MAX_S);
        self.boost_temp_f = self.boost_temp_f.clamp(UI_BOOST_TEMP_MIN_F, UI_BOOST_TEMP_MAX_F);
        self.boost_time_s = self.boost_time_s.clamp(UI_BOOST_TIME_MIN_S, UI_BOOST_TIME_MAX_S);
        // Keep the exact observed or authored intensity until a family-aware
        // admission rule can validate it. Clamping silently downgrades XL
        // saved profiles and turns unsupported values into apparently valid ones.
        if let ProfileLighting::Mood { params, .. } = &mut self.lighting {
            *params = params.normalized();
        }
        self
    }

    pub fn validate(&self) -> Result<(), CoreError> {
        self.validate_fields(true, false)
    }

    /// Selecting a flash slot only changes the selected idle register; it
    /// neither starts a session nor writes profile values. A Proxy's hidden
    /// optional boost leaves need not satisfy the Peak editor's boost bounds
    /// merely to select an otherwise valid slot. A Peak's observed XL level
    /// is accepted for selection independently of the currently attached chamber.
    pub fn validate_selection(&self, family: Family) -> Result<(), CoreError> {
        self.validate_fields(family.profile_caps().boost, family == Family::Peak)
    }

    /// The manufacturer exposes XL only with a 3DXL chamber. Profile selection
    /// alone establishes no chamber eligibility for a heater operation.
    pub fn validate_activation(&self, family: Family, chamber: ChamberType) -> Result<(), CoreError> {
        self.validate_fields(true, family == Family::Peak)?;
        self.validate_authored_temperature()?;
        if self.intensity == PEAK_XL_INTENSITY && chamber != ChamberType::Xl {
            return Err(CoreError::Invalid("Peak XL intensity requires a verified 3DXL chamber".into()));
        }
        Ok(())
    }

    /// Admission before saving flash fields. For an unrelated edit, an exact
    /// XL value already observed on the same slot can be retained without
    /// authoring a new XL value. The caller must obtain previous from a fresh,
    /// authoritative device read, never the request/draft; if chamber eligibility
    /// is absent, device code must leave the unchanged XL leaf untouched.
    pub fn validate_save(
        &self, family: Family, chamber: ChamberType, observed_previous: Option<&Profile>,
    ) -> Result<(), CoreError> {
        self.validate_fields(true, family == Family::Peak)?;
        self.validate_authored_temperature()?;
        if self.intensity == PEAK_XL_INTENSITY && chamber != ChamberType::Xl
            && !observed_previous.is_some_and(|previous| previous.slot == self.slot
                && previous.intensity == PEAK_XL_INTENSITY)
        {
            return Err(CoreError::Invalid("New Peak XL intensity requires a verified 3DXL chamber".into()));
        }
        Ok(())
    }

    /// Device readback may contain a valid stored profile above the app's
    /// control cap. Selecting or displaying that slot is not heat admission;
    /// authoring or activating it must satisfy the stricter app range.
    pub fn validate_authored_temperature(&self) -> Result<(), CoreError> {
        if !(UI_TEMP_MIN_F..=PROFILE_AUTHOR_TEMP_MAX_F).contains(&self.temp_f) {
            return Err(CoreError::Invalid(format!("authored temperature must be {UI_TEMP_MIN_F:.0}..{PROFILE_AUTHOR_TEMP_MAX_F:.0} F")));
        }
        Ok(())
    }

    fn validate_fields(&self, validate_boost: bool, allow_peak_xl: bool) -> Result<(), CoreError> {
        if self.slot > 3 {
            return Err(CoreError::Invalid("slot must be 0..3".into()));
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 29 {
            return Err(CoreError::Invalid("name must be 1..29 characters".into()));
        }
        if !(UI_TEMP_MIN_F..=UI_TEMP_MAX_F).contains(&self.temp_f) {
            return Err(CoreError::Invalid(format!("temperature must be {UI_TEMP_MIN_F:.0}..{UI_TEMP_MAX_F:.0} F")));
        }
        if !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&self.duration_s) {
            return Err(CoreError::Invalid(format!("duration must be {UI_DURATION_MIN_S:.0}..{UI_DURATION_MAX_S:.0} s")));
        }
        if validate_boost && !(UI_BOOST_TEMP_MIN_F..=UI_BOOST_TEMP_MAX_F).contains(&self.boost_temp_f) {
            return Err(CoreError::Invalid("boost temperature must be 1..36 F".into()));
        }
        if validate_boost && !(UI_BOOST_TIME_MIN_S..=UI_BOOST_TIME_MAX_S).contains(&self.boost_time_s) {
            return Err(CoreError::Invalid("boost time must be 1..60 s".into()));
        }
        let intensity_family = if allow_peak_xl { Family::Peak } else { Family::Proxy };
        if !intensity_family.supports_profile_intensity(self.intensity) {
            return Err(CoreError::Invalid(if allow_peak_xl {
                "Peak intensity must be 0..1 or exact XL (1.5)".into()
            } else {
                "intensity must be 0..1".into()
            }));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observed_profile_bounds_do_not_authorize_active_or_authored_heat() {
        let mut p = Profile::default_slot(0);
        for target in [400.0, 590.0] {
            p.temp_f = target;
            assert!(p.validate_selection(Family::Peak).is_ok());
            assert!(p.validate_activation(Family::Peak, ChamberType::Xl).is_ok());
            assert!(p.validate_save(Family::Peak, ChamberType::Xl, None).is_ok());
        }
        for target in [590.001, 644.0] {
            p.temp_f = target;
            assert!(p.validate_selection(Family::Peak).is_ok());
            assert!(p.validate_activation(Family::Peak, ChamberType::Xl).is_err());
            assert!(p.validate_save(Family::Peak, ChamberType::Xl, None).is_err());
        }
        for target in [f64::NAN, f64::INFINITY, 399.999, 0.0] {
            p.temp_f = target;
            assert!(p.validate_authored_temperature().is_err());
        }
    }

    #[test]
    fn sanitize_normalizes_other_fields_without_coercing_invalid_intensity() {
        let mut p = Profile::default_slot(0);
        p.name = "  ".into();
        p.temp_f = 900.0;
        p.duration_s = 2.0;
        p.intensity = 3.0;
        let p = p.sanitized();
        assert_eq!(p.name, "Profile 1");
        assert_eq!(p.temp_f, UI_TEMP_MAX_F);
        assert_eq!(p.duration_s, UI_DURATION_MIN_S);
        assert_eq!(p.intensity, 3.0);
        assert!(p.validate().is_err());
        assert!(p.validate_selection(Family::Peak).is_err());
        assert!(p.validate_selection(Family::Proxy).is_err());
    }

    #[test]
    fn peak_xl_observed_selection_is_distinct_from_heating_and_save() {
        let mut p = Profile::default_slot(2);
        // Exact f32 values observed on Peak devices, promoted to f64.
        p.intensity = f32::from_le_bytes([0, 0, 192, 63]) as f64;
        assert_eq!(p.intensity, PEAK_XL_INTENSITY);
        assert!(p.validate().is_err());
        assert!(p.validate_selection(Family::Peak).is_ok());
        assert!(p.validate_selection(Family::Proxy).is_err());
        for chamber in [ChamberType::None, ChamberType::Classic, ChamberType::ThreeD,
            ChamberType::Toad, ChamberType::Unknown] {
            assert!(p.validate_activation(Family::Peak, chamber).is_err());
            assert!(p.validate_save(Family::Peak, chamber, None).is_err());
            let mut unrelated_edit = p.clone();
            unrelated_edit.name = "Other name".into();
            let unrelated_edit = unrelated_edit.sanitized();
            assert_eq!(unrelated_edit.intensity, PEAK_XL_INTENSITY);
            assert!(unrelated_edit.validate_save(Family::Peak, chamber, Some(&p)).is_ok());
            let mut other_slot = p.clone();
            other_slot.slot = 0;
            assert!(unrelated_edit.validate_save(Family::Peak, chamber, Some(&other_slot)).is_err());
            let mut ordinary_previous = p.clone();
            ordinary_previous.intensity = 1.0;
            assert!(unrelated_edit.validate_save(Family::Peak, chamber, Some(&ordinary_previous)).is_err());
            assert!(unrelated_edit.validate_save(Family::Proxy, chamber, Some(&p)).is_err());
        }
        assert!(p.validate_activation(Family::Peak, ChamberType::Xl).is_ok());
        assert!(p.validate_save(Family::Peak, ChamberType::Xl, None).is_ok());
        assert!(p.validate_save(Family::Proxy, ChamberType::Xl, Some(&p)).is_err());
        // Selection and existing XL preservation still validate other fields.
        let mut invalid = p.clone();
        invalid.temp_f = f64::NAN;
        assert!(invalid.validate_selection(Family::Peak).is_err());
        assert!(invalid.validate_activation(Family::Peak, ChamberType::Xl).is_err());
        assert!(invalid.validate_save(Family::Peak, ChamberType::Xl, Some(&p)).is_err());
    }

    #[test]
    fn unsupported_intensity_never_becomes_a_supported_level_through_normalization() {
        for raw in [1.0001, 1.49999, 1.50001, 2.0, f64::INFINITY, f64::NAN, -0.001] {
            for family in [Family::Peak, Family::Proxy] {
                let mut p = Profile::default_slot(0);
                p.intensity = family.profile_caps().quantize_intensity(raw);
                let p = p.sanitized();
                assert_eq!(p.intensity.to_bits(), raw.to_bits());
                assert!(p.validate_selection(family).is_err());
                assert!(p.validate_activation(family, ChamberType::Xl).is_err());
                assert!(p.validate_save(family, ChamberType::Xl, Some(&p)).is_err());
            }
        }
        for ordinary in [0.0, 0.5, 1.0] {
            let mut p = Profile::default_slot(0);
            p.intensity = ordinary;
            for family in [Family::Peak, Family::Proxy] {
                assert!(p.validate_selection(family).is_ok());
                assert!(p.validate_save(family, ChamberType::Unknown, None).is_ok());
            }
        }
    }

    #[test]
    fn profile_caps_differ_by_family() {
        let peak = Family::Peak.profile_caps();
        assert!(peak.temperature && peak.duration && peak.vapor_intensity && peak.boost);
        assert!(peak.native_mood && peak.color && !peak.raw_animation);
        assert_eq!(peak.intensity_step, 0.0);
        assert_eq!(peak.quantize_intensity(0.337), 0.337);
        let proxy = Family::Proxy.profile_caps();
        assert!(proxy.temperature && proxy.duration && proxy.vapor_intensity);
        assert!(!proxy.boost, "Proxy profiles expose fewer vapor options");
        assert!(proxy.native_mood && proxy.color && proxy.raw_animation);
        assert_eq!(proxy.animations, &[1, 5, 6, 7, 21]);
        assert!((proxy.intensity_step - 1.0 / 256.0).abs() < 1e-9);
        assert_eq!(proxy.quantize_intensity(0.5), 0.5);
        assert_eq!(proxy.quantize_intensity(0.337), 86.0 / 256.0);
        for anim in [1, 5, 6, 7, 21] {
            assert!(proxy.animation_supported(anim));
            assert!(!peak.animation_supported(anim));
        }
        assert!(!proxy.animation_supported(3));
        assert_eq!(FieldLabels::vapor(Family::Peak), "Vapor intensity");
        assert_eq!(FieldLabels::vapor(Family::Proxy), "Vapor control");
    }

    struct FieldLabels;
    impl FieldLabels {
        fn vapor(family: Family) -> &'static str {
            crate::fields::DeviceFamily::from_family(family).vapor_label()
        }
    }

    #[test]
    fn name_truncates_to_device_limit() {
        let mut p = Profile::default_slot(1);
        p.name = "x".repeat(80);
        let p = p.sanitized();
        assert_eq!(p.name.chars().count(), 29);
        assert!(p.validate().is_ok());
    }
}
