use crate::error::CoreError;
use crate::fields::{SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F, UI_DURATION_MAX_S, UI_DURATION_MIN_S};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const CURVE_NAME_MAX: usize = 48;
pub const CURVE_DESC_MAX: usize = 200;
pub const MAX_SHARE_CODE_BYTES: usize = 16_384;
pub const KEYFRAME_MAX_T: f64 = 120.0;
pub const MIN_KEYFRAMES: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Interp {
    #[default]
    Linear,
    Smooth,
    Hold,
}

impl Interp {
    pub const ALL: [Interp; 3] = [Interp::Linear, Interp::Smooth, Interp::Hold];

    pub fn label(self) -> &'static str {
        match self {
            Interp::Linear => "Linear",
            Interp::Smooth => "Smooth",
            Interp::Hold => "Hold",
        }
    }

    pub fn code(self) -> char {
        match self {
            Interp::Linear => 'L',
            Interp::Smooth => 'S',
            Interp::Hold => 'H',
        }
    }

    pub fn from_code(c: char) -> Option<Interp> {
        match c {
            'L' | 'l' => Some(Interp::Linear),
            'S' | 's' => Some(Interp::Smooth),
            'H' | 'h' => Some(Interp::Hold),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub t: f64,
    pub temp_f: f64,
    #[serde(default)]
    pub interp: Interp,
}

impl Keyframe {
    pub fn new(t: f64, temp_f: f64, interp: Interp) -> Self {
        Self { t, temp_f, interp }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub keyframes: Vec<Keyframe>,
    pub duration_s: f64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub created_at: String,
}

fn smooth(u: f64) -> f64 {
    u * u * (3.0 - 2.0 * u)
}

impl Curve {
    pub fn new(id: impl Into<String>, name: impl Into<String>, keyframes: Vec<Keyframe>, duration_s: f64) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            keyframes,
            duration_s,
            tags: Vec::new(),
            builtin: false,
            created_at: String::new(),
        }
    }

    pub fn with_description(mut self, d: impl Into<String>) -> Self {
        self.description = d.into();
        self
    }

    pub fn with_tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|s| s.to_string()).collect();
        self
    }

    pub fn builtin(mut self) -> Self {
        self.builtin = true;
        self
    }

    pub fn sorted(&self) -> Vec<Keyframe> {
        let mut k = self.keyframes.clone();
        k.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        k
    }

    /// Sample the curve at `t` seconds (domain 0..=duration_s).
    ///
    /// - Before the first keyframe (including t < 0): the first keyframe's temp_f.
    /// - After the last keyframe: the last keyframe's temp_f.
    /// - Between keyframes a and b, selected by a.interp:
    ///   - Linear: a.temp_f + (b.temp_f - a.temp_f) * u
    ///   - Smooth: smoothstep u*u*(3 - 2u)
    ///   - Hold: a.temp_f for t < b.t, then b.temp_f once t reaches b.t
    /// - At a keyframe time the keyframe's own temp_f is returned.
    /// - NaN or -inf behaves like the start; +inf like the end.
    /// - Keyframes are sampled in sorted time order. Duplicate times (invalid curves only) never
    ///   panic and resolve to the keyframe that ends the covering segment.
    pub fn sample(&self, t: f64) -> f64 {
        let k = self.sorted();
        Self::sample_sorted(&k, t)
    }

    fn sample_sorted(k: &[Keyframe], t: f64) -> f64 {
        if k.is_empty() {
            return 450.0;
        }
        if t.is_nan() || t == f64::NEG_INFINITY {
            return k[0].temp_f;
        }
        if t <= k[0].t {
            return k[0].temp_f;
        }
        let last = k.len() - 1;
        if t >= k[last].t {
            return k[last].temp_f;
        }
        for i in 0..last {
            let a = &k[i];
            let b = &k[i + 1];
            if t >= a.t && t <= b.t {
                let span = b.t - a.t;
                if span <= f64::EPSILON {
                    return b.temp_f;
                }
                let u = ((t - a.t) / span).clamp(0.0, 1.0);
                return match a.interp {
                    Interp::Linear => a.temp_f + (b.temp_f - a.temp_f) * u,
                    Interp::Smooth => a.temp_f + (b.temp_f - a.temp_f) * smooth(u),
                    Interp::Hold => {
                        if u >= 1.0 {
                            b.temp_f
                        } else {
                            a.temp_f
                        }
                    }
                };
            }
        }
        k[last].temp_f
    }

    pub fn min_temp(&self) -> f64 {
        self.sorted().iter().map(|k| k.temp_f).fold(f64::INFINITY, f64::min)
    }

    pub fn max_temp(&self) -> f64 {
        self.sorted().iter().map(|k| k.temp_f).fold(f64::NEG_INFINITY, f64::max)
    }

    /// Strict validation. Nothing is modified: name/description are measured after trimming,
    /// keyframes are checked in sorted time order (unsorted input is acceptable if the set of
    /// times is strictly increasing), and every number must be finite and in range.
    pub fn validate(&self) -> Result<(), CoreError> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > CURVE_NAME_MAX {
            return Err(CoreError::Invalid(format!("curve name must be 1..{CURVE_NAME_MAX} characters")));
        }
        if self.description.trim().chars().count() > CURVE_DESC_MAX {
            return Err(CoreError::Invalid(format!("description must be at most {CURVE_DESC_MAX} characters")));
        }
        if !self.id.is_empty()
            && (self.id.len() > 48 || !self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        {
            return Err(CoreError::Invalid("curve id may only contain a-z, 0-9, '-' and '_' (max 48)".into()));
        }
        if self.keyframes.len() < MIN_KEYFRAMES {
            return Err(CoreError::Invalid(format!("need at least {MIN_KEYFRAMES} keyframes")));
        }
        if self.keyframes.len() > 24 {
            return Err(CoreError::Invalid("too many keyframes (max 24)".into()));
        }
        let k = self.sorted();
        for key in &k {
            if !key.t.is_finite() || !(0.0..=KEYFRAME_MAX_T).contains(&key.t) {
                return Err(CoreError::Invalid(format!("keyframe time must be 0..{KEYFRAME_MAX_T}s")));
            }
        }
        for w in k.windows(2) {
            if !(w[1].t > w[0].t) {
                return Err(CoreError::Invalid("keyframe times must be strictly increasing".into()));
            }
        }
        for key in &k {
            if !key.temp_f.is_finite() || !(SAFE_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(&key.temp_f) {
                return Err(CoreError::Invalid(format!(
                    "keyframe temperature must be {SAFE_TEMP_MIN_F}..{SAFE_TEMP_MAX_F}°F"
                )));
            }
        }
        if !self.duration_s.is_finite() || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&self.duration_s) {
            return Err(CoreError::Invalid(format!(
                "duration must be {UI_DURATION_MIN_S}..{UI_DURATION_MAX_S}s"
            )));
        }
        if let Some(last) = k.last() {
            if self.duration_s + 1e-9 < last.t {
                return Err(CoreError::Invalid("duration must be at least the last keyframe time".into()));
            }
        }
        Ok(())
    }

    /// Normalize then validate: keyframes are sorted, extras past 24 dropped, times/temps/duration
    /// clamped into range (duration is also raised to cover the last keyframe), and name/description
    /// trimmed and truncated on character boundaries. Non-finite values and anything that cannot be
    /// repaired safely (too few keyframes, duplicate keyframe times, bad id, empty name) are errors.
    pub fn validate_and_fix(mut self) -> Result<Self, CoreError> {
        for kf in &self.keyframes {
            if !kf.t.is_finite() || !kf.temp_f.is_finite() {
                return Err(CoreError::Invalid("keyframe values must be finite numbers".into()));
            }
        }
        if !self.duration_s.is_finite() {
            return Err(CoreError::Invalid("duration must be a finite number".into()));
        }
        let mut k = self.sorted();
        k.truncate(24);
        for kf in &mut k {
            kf.t = kf.t.clamp(0.0, KEYFRAME_MAX_T);
            kf.temp_f = kf.temp_f.clamp(SAFE_TEMP_MIN_F, SAFE_TEMP_MAX_F);
        }
        let last_t = k.last().map(|kf| kf.t).unwrap_or(0.0);
        self.keyframes = k;
        self.name = trim_to(&self.name, CURVE_NAME_MAX);
        self.description = trim_to(&self.description, CURVE_DESC_MAX);
        self.duration_s = self
            .duration_s
            .clamp(UI_DURATION_MIN_S, UI_DURATION_MAX_S)
            .max(last_t.min(UI_DURATION_MAX_S));
        self.validate()?;
        Ok(self)
    }

    /// Compact share payload: {v,n,d,k:[[t,temp,"L"],...],s}
    pub fn share_code(&self) -> String {
        let k: Vec<serde_json::Value> = self
            .sorted()
            .iter()
            .map(|kf| {
                serde_json::json!([
                    kf.t,
                    kf.temp_f,
                    kf.interp.code().to_string()
                ])
            })
            .collect();
        let payload = serde_json::json!({
            "v": 1,
            "i": self.id,
            "n": self.name,
            "d": self.description,
            "k": k,
            "s": self.duration_s,
        });
        let bytes = serde_json::to_vec(&payload).unwrap_or_default();
        let tag = Sha256::digest(&bytes);
        let mut all = bytes;
        all.extend_from_slice(&tag[..3]);
        format!("DEW1-{}", URL_SAFE_NO_PAD.encode(all))
    }

    /// Decode a DEW1- share code. The payload must be well formed (version 1, name, keyframes,
    /// duration), pass the 24-bit checksum, and contain finite in-range values. Names and
    /// descriptions that are too long are truncated on character boundaries; out-of-range numbers
    /// are rejected rather than silently clamped.
    pub fn from_share_code(code: &str) -> Result<Curve, CoreError> {
        if code.len() > MAX_SHARE_CODE_BYTES {
            return Err(CoreError::Invalid("share code exceeds the input limit".into()));
        }
        let trimmed = code.trim();
        let body = trimmed
            .strip_prefix("DEW1-")
            .or_else(|| trimmed.strip_prefix("dew1-"))
            .or_else(|| trimmed.strip_prefix("DAB1-"))
            .or_else(|| trimmed.strip_prefix("dab1-"))
            .ok_or_else(|| CoreError::Invalid("share code must start with DEW1-".into()))?;
        // Pasted codes often arrive wrapped across lines; base64url never contains whitespace.
        let cleaned: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        if cleaned.is_empty() {
            return Err(CoreError::Invalid("share code is too short".into()));
        }
        let all = URL_SAFE_NO_PAD
            .decode(&cleaned)
            .map_err(|_| CoreError::Invalid("share code is not valid base64".into()))?;
        if all.len() < 4 {
            return Err(CoreError::Invalid("share code is too short".into()));
        }
        let (bytes, tag) = all.split_at(all.len() - 3);
        let digest = Sha256::digest(bytes);
        if &digest[..3] != tag {
            return Err(CoreError::Invalid("share code checksum mismatch".into()));
        }
        let v: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| CoreError::Invalid("share code payload is corrupt".into()))?;
        let payload = v
            .as_object()
            .ok_or_else(|| CoreError::Invalid("share code payload is corrupt".into()))?;
        match payload.get("v").and_then(|x| x.as_f64()) {
            Some(ver) if ver == 1.0 => {}
            _ => return Err(CoreError::Invalid("share code version is not supported".into())),
        }
        let name = payload
            .get("n")
            .and_then(|x| x.as_str())
            .ok_or_else(|| CoreError::Invalid("share code is missing the curve name".into()))?;
        let description = match payload.get("d") {
            None | Some(serde_json::Value::Null) => "",
            Some(x) => x
                .as_str()
                .ok_or_else(|| CoreError::Invalid("share code description is invalid".into()))?,
        };
        let duration_s = payload
            .get("s")
            .and_then(|x| x.as_f64())
            .ok_or_else(|| CoreError::Invalid("share code is missing the duration".into()))?;
        let items = payload
            .get("k")
            .and_then(|x| x.as_array())
            .ok_or_else(|| CoreError::Invalid("share code is missing the keyframes".into()))?;
        let mut keyframes = Vec::with_capacity(items.len());
        for item in items {
            let arr = item
                .as_array()
                .ok_or_else(|| CoreError::Invalid("share code keyframe is invalid".into()))?;
            if arr.len() < 2 {
                return Err(CoreError::Invalid("share code keyframe is invalid".into()));
            }
            let t = arr[0]
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| CoreError::Invalid("share code keyframe time is invalid".into()))?;
            let temp_f = arr[1]
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| CoreError::Invalid("share code keyframe temperature is invalid".into()))?;
            let interp = match arr.get(2) {
                None | Some(serde_json::Value::Null) => Interp::Linear,
                Some(x) => x
                    .as_str()
                    .and_then(|s| s.chars().next())
                    .and_then(Interp::from_code)
                    .ok_or_else(|| CoreError::Invalid("share code keyframe interpolation is invalid".into()))?,
            };
            keyframes.push(Keyframe::new(t, temp_f, interp));
        }
        let clean_name = trim_to(name, CURVE_NAME_MAX);
        let share_id = payload
            .get("i")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 48 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .map(str::to_string)
            .unwrap_or_else(|| slug(&clean_name));
        let curve = Curve::new(share_id, clean_name, keyframes, duration_s)
            .with_description(trim_to(description, CURVE_DESC_MAX));
        // Strict pass first so out-of-range numbers are rejected instead of clamped by validate_and_fix.
        curve.validate()?;
        curve.validate_and_fix()
    }

    /// Prepare the same unique, local-only custom curve in the import preview
    /// and again under the Store lock before writing. Shared IDs never grant
    /// permission to overwrite a stored curve. The complete snapshot may
    /// contain edited presets; fall back to factory rows only for absent IDs.
    pub fn prepare_import_code(code: &str, existing: &[Curve]) -> Result<Self, CoreError> {
        let mut curve = Self::from_share_code(code)?;
        curve.builtin = false;
        curve.created_at.clear();
        let factory = Self::builtin_presets();
        let reserved = existing.iter().chain(factory.iter().filter(|p| {
            !existing.iter().any(|c| c.id == p.id)
        })).collect::<Vec<_>>();

        // slug() generates a random fallback for names without ASCII letters
        // or digits. Imports need a deterministic preview/commit identity.
        let base = if curve.name.bytes().any(|b| b.is_ascii_alphanumeric()) {
            slug(&curve.name)
        } else {
            "curve".into()
        };
        let id = (1..=1000).find_map(|n| {
            let suffix = if n == 1 { String::new() } else { format!("-{n}") };
            let stem = base[..base.len().min(48 - suffix.len())].trim_end_matches('-');
            let candidate = format!("{stem}{suffix}");
            (!reserved.iter().any(|c| c.id == candidate)).then_some(candidate)
        }).ok_or_else(|| CoreError::Invalid("no unique import curve id is available".into()))?;
        let name = (1..=1000).find_map(|n| {
            let suffix = if n == 1 { String::new() } else { format!(" {n}") };
            let stem = curve.name.trim().chars().take(CURVE_NAME_MAX - suffix.len()).collect::<String>();
            let candidate = format!("{}{suffix}", stem.trim_end());
            (!reserved.iter().any(|c| c.name.eq_ignore_ascii_case(&candidate))).then_some(candidate)
        }).ok_or_else(|| CoreError::Invalid("no unique import curve name is available".into()))?;
        curve.id = id;
        curve.name = name;
        curve.validate()?;
        Ok(curve)
    }

    pub fn builtin_presets() -> Vec<Curve> {
        vec![
            Curve::new(
                "step-down",
                "Step Down",
                vec![
                    Keyframe::new(0.0, 535.0, Interp::Linear),
                    Keyframe::new(18.0, 485.0, Interp::Smooth),
                    Keyframe::new(40.0, 430.0, Interp::Hold),
                    Keyframe::new(60.0, 430.0, Interp::Linear),
                ],
                60.0,
            )
            .with_description("Hot start to flash the terps, a mellow middle, then a long low tail. The classic three-stage dab.")
            .with_tags(&["flavor", "balanced"])
            .builtin(),
            Curve::new(
                "decay",
                "Decay",
                vec![
                    Keyframe::new(0.0, 535.0, Interp::Linear),
                    Keyframe::new(14.0, 525.0, Interp::Smooth),
                    Keyframe::new(30.0, 475.0, Interp::Smooth),
                    Keyframe::new(55.0, 436.0, Interp::Linear),
                ],
                55.0,
            )
            .with_description("A slow, continuous decline that follows the bowl as it depletes. Keeps vapor smooth to the end.")
            .with_tags(&["flavor", "smooth"])
            .builtin(),
            Curve::new(
                "linear",
                "Linear Ramp",
                vec![
                    Keyframe::new(0.0, 535.0, Interp::Linear),
                    Keyframe::new(60.0, 420.0, Interp::Linear),
                ],
                60.0,
            )
            .with_description("Straight line from hot to cool. Predictable and easy to tune.")
            .with_tags(&["simple"])
            .builtin(),
            Curve::new(
                "dwell",
                "Dwell",
                vec![
                    Keyframe::new(0.0, 490.0, Interp::Hold),
                    Keyframe::new(20.0, 490.0, Interp::Smooth),
                    Keyframe::new(35.0, 460.0, Interp::Hold),
                    Keyframe::new(60.0, 460.0, Interp::Linear),
                ],
                60.0,
            )
            .with_description("Two flat plateaus: 20 seconds at 490°F, then a soft drop to a 460°F cruise.")
            .with_tags(&["balanced", "session"])
            .builtin(),
            Curve::new(
                "temp-burst",
                "Temp Burst",
                vec![
                    Keyframe::new(0.0, 480.0, Interp::Smooth),
                    Keyframe::new(8.0, 535.0, Interp::Hold),
                    Keyframe::new(18.0, 535.0, Interp::Smooth),
                    Keyframe::new(30.0, 480.0, Interp::Linear),
                ],
                55.0,
            )
            .with_description("A gentle start that bursts to 535°F for ten seconds to clear the bowl, then settles.")
            .with_tags(&["clouds", "finisher"])
            .builtin(),
            Curve::new(
                "cold-start",
                "Cold Start",
                vec![
                    Keyframe::new(0.0, 430.0, Interp::Smooth),
                    Keyframe::new(12.0, 470.0, Interp::Smooth),
                    Keyframe::new(28.0, 520.0, Interp::Smooth),
                    Keyframe::new(45.0, 555.0, Interp::Smooth),
                    Keyframe::new(65.0, 480.0, Interp::Linear),
                ],
                65.0,
            )
            .with_description("Start low for maximum flavor on the first pull, rise into the clouds, then drop back so the tail never scorches.")
            .with_tags(&["flavor", "clouds", "refined"])
            .builtin(),
            Curve::new(
                "terp-stairs",
                "Terp Staircase",
                vec![
                    Keyframe::new(0.0, 445.0, Interp::Hold),
                    Keyframe::new(12.0, 445.0, Interp::Linear),
                    Keyframe::new(14.0, 480.0, Interp::Hold),
                    Keyframe::new(26.0, 480.0, Interp::Linear),
                    Keyframe::new(28.0, 515.0, Interp::Hold),
                    Keyframe::new(42.0, 515.0, Interp::Linear),
                    Keyframe::new(44.0, 555.0, Interp::Hold),
                    Keyframe::new(60.0, 555.0, Interp::Linear),
                ],
                60.0,
            )
            .with_description("Four stepped temperature floors, each unlocked for 14 seconds. The purest expression of terp layering.")
            .with_tags(&["flavor", "refined", "stepped"])
            .builtin(),
            Curve::new(
                "hot-start-drop",
                "Hot Start Drop",
                vec![
                    Keyframe::new(0.0, 575.0, Interp::Smooth),
                    Keyframe::new(10.0, 500.0, Interp::Smooth),
                    Keyframe::new(30.0, 445.0, Interp::Smooth),
                    Keyframe::new(50.0, 410.0, Interp::Linear),
                ],
                50.0,
            )
            .with_description("A 5-second blast at 575°F to vaporize a heavy load instantly, then a fast fall into flavor country.")
            .with_tags(&["clouds", "heavy"])
            .builtin(),
            Curve::new(
                "wave",
                "Wave Rider",
                vec![
                    Keyframe::new(0.0, 470.0, Interp::Smooth),
                    Keyframe::new(10.0, 530.0, Interp::Smooth),
                    Keyframe::new(20.0, 470.0, Interp::Smooth),
                    Keyframe::new(30.0, 530.0, Interp::Smooth),
                    Keyframe::new(40.0, 470.0, Interp::Smooth),
                    Keyframe::new(50.0, 525.0, Interp::Smooth),
                    Keyframe::new(60.0, 470.0, Interp::Linear),
                ],
                60.0,
            )
            .with_description("Three smooth 60°F swings. A pulsing heat profile that keeps vapor production alive through the whole bowl.")
            .with_tags(&["clouds", "fun"])
            .builtin(),
            Curve::new(
                "low-slow",
                "Low & Slow",
                vec![
                    Keyframe::new(0.0, 420.0, Interp::Smooth),
                    Keyframe::new(20.0, 440.0, Interp::Linear),
                    Keyframe::new(70.0, 455.0, Interp::Hold),
                    Keyframe::new(90.0, 455.0, Interp::Linear),
                ],
                90.0,
            )
            .with_description("A long, gentle 90 second session between 420 and 455°F. Built for live rosin and long sipping.")
            .with_tags(&["flavor", "long", "low-temp"])
            .builtin(),
        ]
    }
}

/// Trim whitespace and keep at most max_chars characters (always on a UTF-8 char boundary).
fn trim_to(s: &str, max_chars: usize) -> String {
    s.trim().chars().take(max_chars).collect()
}

pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true;
    for c in name.chars() {
        let lc = c.to_ascii_lowercase();
        if lc.is_ascii_alphanumeric() {
            out.push(lc);
            last_dash = false;
        } else if !last_dash && out.len() < 44 {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 44 {
            break;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        format!("curve-{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
    } else {
        out
    }
}

/// Format seconds as mm:ss.
pub fn fmt_duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Friendly summary like "535°F -> 485°F -> 430°F" or "535 -> 430°F".
pub fn summarize_temps(curve: &Curve) -> String {
    let k = curve.sorted();
    if k.is_empty() {
        return String::new();
    }
    let temps: Vec<String> = k
        .iter()
        .map(|kf| format!("{}", kf.temp_f.round() as i64))
        .collect();
    format!("{}°F", temps.join(" > "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampling_respects_interp_modes() {
        let c = Curve::new(
            "t",
            "Test",
            vec![
                Keyframe::new(0.0, 400.0, Interp::Linear),
                Keyframe::new(10.0, 500.0, Interp::Smooth),
                Keyframe::new(20.0, 450.0, Interp::Hold),
                Keyframe::new(30.0, 500.0, Interp::Linear),
            ],
            30.0,
        );
        assert!((c.sample(5.0) - 450.0).abs() < 1e-6);
        assert!((c.sample(0.0) - 400.0).abs() < 1e-6);
        // smooth midpoint of 500 -> 450 is 475
        assert!((c.sample(15.0) - 475.0).abs() < 1e-6);
        // smooth eases in: at the quarter point it has moved less than linear would
        assert!((c.sample(12.5) - 492.1875).abs() < 1e-6);
        // hold stays flat
        assert!((c.sample(25.0) - 450.0).abs() < 1e-6);
        assert!((c.sample(20.0) - 450.0).abs() < 1e-6);
        assert!((c.sample(30.0) - 500.0).abs() < 1e-6);
        assert!((c.sample(99.0) - 500.0).abs() < 1e-6);
    }

    #[test]
    fn presets_validate() {
        for c in Curve::builtin_presets() {
            c.validate().unwrap_or_else(|e| panic!("{}: {e}", c.id));
        }
    }

    #[test]
    fn validation_rejects_bad_curves() {
        let mut c = Curve::new("bad", "Bad", vec![Keyframe::new(0.0, 450.0, Interp::Linear)], 60.0);
        assert!(c.validate().is_err());
        c.keyframes.push(Keyframe::new(10.0, 600.0, Interp::Linear));
        assert!(c.validate().is_err());
        c.keyframes[1].temp_f = 500.0;
        assert!(c.validate().is_ok());
        c.keyframes[1].t = 70.0;
        assert!(c.validate().is_err());
        let c2 = Curve::new("id", "", vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(5.0, 460.0, Interp::Linear)], 30.0);
        assert!(c2.validate().is_err());
    }

    #[test]
    fn share_code_round_trip_and_tamper() {
        let c = Curve::builtin_presets().remove(5);
        let code = c.share_code();
        assert!(code.starts_with("DEW1-"));
        let back = Curve::from_share_code(&code).unwrap();
        assert_eq!(back.name, c.name);
        assert_eq!(back.keyframes.len(), c.keyframes.len());
        assert_eq!(back.duration_s, c.duration_s);
        assert_eq!(back.keyframes[0].interp, c.keyframes[0].interp);
        let mut bad = code.clone();
        bad.push('A');
        assert!(Curve::from_share_code(&bad).is_err());
        assert!(Curve::from_share_code("nope").is_err());
    }

    #[test]
    fn summarize_works() {
        let c = Curve::new("x", "X", vec![Keyframe::new(0.0, 535.0, Interp::Linear), Keyframe::new(5.0, 430.0, Interp::Linear)], 30.0);
        assert_eq!(summarize_temps(&c), "535 > 430°F");
        assert_eq!(fmt_duration(65.0), "1:05");
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn encode_payload(json: &serde_json::Value) -> String {
        let bytes = serde_json::to_vec(json).unwrap();
        let tag = Sha256::digest(&bytes);
        let mut all = bytes;
        all.extend_from_slice(&tag[..3]);
        format!("DEW1-{}", URL_SAFE_NO_PAD.encode(all))
    }

    fn base_payload() -> serde_json::Value {
        serde_json::json!({
            "v": 1,
            "n": "Test",
            "d": "desc",
            "k": [[0.0, 450.0, "L"], [10.0, 500.0, "H"]],
            "s": 30.0,
        })
    }

    #[test]
    fn sampling_exact_interp_values() {
        let c = Curve::new(
            "t",
            "Exact",
            vec![
                Keyframe::new(0.0, 400.0, Interp::Linear),
                Keyframe::new(10.0, 500.0, Interp::Smooth),
                Keyframe::new(20.0, 450.0, Interp::Hold),
                Keyframe::new(30.0, 510.0, Interp::Linear),
                Keyframe::new(40.0, 470.0, Interp::Smooth),
            ],
            40.0,
        );
        // Linear: 25%, 50%, 75%.
        assert!(close(c.sample(0.0), 400.0));
        assert!(close(c.sample(2.5), 425.0));
        assert!(close(c.sample(5.0), 450.0));
        assert!(close(c.sample(7.5), 475.0));
        assert!(close(c.sample(10.0), 500.0));
        // Smooth (500 -> 450): u=0.25 -> 0.15625, u=0.5 -> 0.5, u=0.75 -> 0.84375.
        assert!(close(c.sample(12.5), 500.0 - 50.0 * 0.15625));
        assert!(close(c.sample(15.0), 475.0));
        assert!(close(c.sample(17.5), 500.0 - 50.0 * 0.84375));
        assert!(close(c.sample(20.0), 450.0));
        // Hold (450 until t reaches 30, then 510 at exactly 30).
        assert!(close(c.sample(20.0001), 450.0));
        assert!(close(c.sample(25.0), 450.0));
        assert!(close(c.sample(29.999_999), 450.0));
        assert!(close(c.sample(30.0), 510.0));
        // 30.0001 is just inside the final linear segment 510 -> 470 over 10 s.
        assert!(close(c.sample(30.0001), 510.0 - 40.0 * (0.0001 / 10.0)));
        // Final linear segment.
        assert!(close(c.sample(35.0), 490.0));
        assert!(close(c.sample(40.0), 470.0));
        assert!(close(c.sample(55.0), 470.0));
    }

    #[test]
    fn sampling_handles_edges_and_nonfinite_inputs() {
        let c = Curve::new(
            "t",
            "Edges",
            vec![
                Keyframe::new(0.0, 430.0, Interp::Linear),
                Keyframe::new(1.0, 440.0, Interp::Linear),
                Keyframe::new(1.0001, 480.0, Interp::Linear),
                Keyframe::new(11.0001, 480.0, Interp::Hold),
            ],
            30.0,
        );
        // Before first keyframe / negative / -inf / NaN behave like the start.
        assert!(close(c.sample(-5.0), 430.0));
        assert!(close(c.sample(f64::NEG_INFINITY), 430.0));
        assert!(close(c.sample(f64::NAN), 430.0));
        // After last keyframe / +inf behave like the end.
        assert!(close(c.sample(1e9), 480.0));
        assert!(close(c.sample(f64::INFINITY), 480.0));
        // Very close keyframes still interpolate linearly.
        assert!(close(c.sample(0.5), 435.0));
        assert!(close(c.sample(1.0), 440.0));
        assert!(close(c.sample(1.00005), 460.0));
        assert!(close(c.sample(1.0001), 480.0));
        assert!(close(c.sample(11.0), 480.0));
        assert!(close(c.sample(11.0001), 480.0));

        // First keyframe after 0: hold its temp until then; sampling domain starts at 0.
        let late = Curve::new("late", "Late", vec![Keyframe::new(5.0, 470.0, Interp::Linear), Keyframe::new(10.0, 500.0, Interp::Linear)], 20.0);
        assert!(close(late.sample(0.0), 470.0));
        assert!(close(late.sample(4.999), 470.0));
        assert!(close(late.sample(5.0), 470.0));
        assert!(close(late.sample(7.5), 485.0));
        assert!(close(late.sample(15.0), 500.0));

        // Degenerate curves never panic.
        let one = Curve::new("one", "One", vec![Keyframe::new(3.0, 460.0, Interp::Smooth)], 30.0);
        assert!(close(one.sample(-1.0), 460.0));
        assert!(close(one.sample(3.0), 460.0));
        assert!(close(one.sample(10.0), 460.0));
        let empty = Curve::new("empty", "Empty", vec![], 30.0);
        assert!(close(empty.sample(0.0), 450.0));
        // Duplicate times (invalid curve) resolve without panicking.
        let dup = Curve::new(
            "dup",
            "Dup",
            vec![
                Keyframe::new(0.0, 400.0, Interp::Linear),
                Keyframe::new(5.0, 450.0, Interp::Linear),
                Keyframe::new(5.0, 460.0, Interp::Linear),
                Keyframe::new(10.0, 500.0, Interp::Linear),
            ],
            10.0,
        );
        assert!(close(dup.sample(5.0), 450.0));
        assert!(close(dup.sample(4.0), 440.0));
        assert!(dup.sample(7.0).is_finite());
        assert!(!dup.validate().is_ok());
    }

    #[test]
    fn sampling_invariants_across_builtins() {
        for c in Curve::builtin_presets() {
            let k = c.sorted();
            // Keyframes are hit exactly (including Hold boundaries).
            for kf in &k {
                assert!((c.sample(kf.t) - kf.temp_f).abs() < 1e-6, "{} at t={}", c.id, kf.t);
            }
            // Limits around keyframes.
            for w in k.windows(2) {
                let before = c.sample(w[1].t - 1e-7);
                match w[0].interp {
                    Interp::Hold => assert!((before - w[0].temp_f).abs() < 1e-9, "{} hold limit", c.id),
                    _ => assert!((before - w[1].temp_f).abs() < 1e-3, "{} continuous limit", c.id),
                }
                // Within a segment the samples are monotonic towards the next keyframe.
                let steps = 40;
                let mut prev = c.sample(w[0].t);
                let dir = (w[1].temp_f - w[0].temp_f).signum();
                for s in 1..=steps {
                    let t = w[0].t + (w[1].t - w[0].t) * s as f64 / steps as f64;
                    let v = c.sample(t);
                    assert!(v.is_finite() && (350.0..=590.0).contains(&v));
                    if dir > 0.0 {
                        assert!(v >= prev - 1e-9, "{} not monotonic up", c.id);
                    } else if dir < 0.0 {
                        assert!(v <= prev + 1e-9, "{} not monotonic down", c.id);
                    } else {
                        assert!((v - prev).abs() < 1e-9);
                    }
                    prev = v;
                }
            }
            // Dense sweep over 0..duration stays finite and in range; before/after clamps.
            let mut t = 0.0;
            while t <= c.duration_s + 0.5 {
                let v = c.sample(t);
                assert!(v.is_finite() && (350.0..=590.0).contains(&v), "{} out of range at {t}", c.id);
                t += 0.05;
            }
            assert!((c.sample(-1.0) - k[0].temp_f).abs() < 1e-9);
            assert!((c.sample(c.duration_s + 30.0) - k.last().unwrap().temp_f).abs() < 1e-9);
        }
    }

    #[test]
    fn validation_handles_nan_inf_and_bounds() {
        let good = || Curve::new("ok", "Good", vec![Keyframe::new(0.0, 420.0, Interp::Linear), Keyframe::new(10.0, 480.0, Interp::Linear)], 30.0);
        assert!(good().validate().is_ok());

        // Non-finite numbers are never accepted.
        for bad_t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut c = good();
            c.keyframes[1].t = bad_t;
            assert!(c.validate().is_err(), "t={bad_t}");
            let mut c = good();
            c.keyframes[0].t = bad_t;
            assert!(c.validate().is_err(), "first t={bad_t}");
        }
        for bad_temp in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut c = good();
            c.keyframes[0].temp_f = bad_temp;
            assert!(c.validate().is_err(), "temp={bad_temp}");
        }
        for bad_d in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut c = good();
            c.duration_s = bad_d;
            assert!(c.validate().is_err(), "duration={bad_d}");
        }

        // Names: trimmed length 1..=48, unicode counted as chars.
        let mut c = good();
        c.name = "   ".into();
        assert!(c.validate().is_err());
        c.name = "x".repeat(48);
        assert!(c.validate().is_ok());
        c.name = format!("  {}  ", "x".repeat(48));
        assert!(c.validate().is_ok());
        c.name = "x".repeat(49);
        assert!(c.validate().is_err());
        c.name = "🔥".repeat(48);
        assert!(c.validate().is_ok());
        c.name = "🔥".repeat(49);
        assert!(c.validate().is_err());

        // Description <= 200 chars.
        let mut c = good();
        c.description = "d".repeat(200);
        assert!(c.validate().is_ok());
        c.description = "d".repeat(201);
        assert!(c.validate().is_err());
        c.description = "é".repeat(200);
        assert!(c.validate().is_ok());
        c.description = "é".repeat(201);
        assert!(c.validate().is_err());

        // Id alnum/-/_ up to 48, empty allowed.
        let mut c = good();
        c.id = String::new();
        assert!(c.validate().is_ok());
        c.id = "A-z_09".into();
        assert!(c.validate().is_ok());
        c.id = "x".repeat(48);
        assert!(c.validate().is_ok());
        c.id = "x".repeat(49);
        assert!(c.validate().is_err());
        c.id = "has space".into();
        assert!(c.validate().is_err());
        c.id = "emoji🔥".into();
        assert!(c.validate().is_err());

        // Keyframe count 2..=24.
        let mut c = good();
        c.keyframes = vec![Keyframe::new(0.0, 450.0, Interp::Linear)];
        assert!(c.validate().is_err());
        let mut kfs: Vec<Keyframe> = (0..24).map(|i| Keyframe::new(i as f64 * 0.5, 450.0, Interp::Linear)).collect();
        let mut c = good();
        c.keyframes = kfs.clone();
        assert!(c.validate().is_ok());
        kfs.push(Keyframe::new(12.5, 450.0, Interp::Linear));
        c.keyframes = kfs;
        assert!(c.validate().is_err());

        // Keyframe times 0..=120, strictly increasing (unsorted sets are fine).
        let mut c = good();
        c.keyframes = vec![Keyframe::new(10.0, 450.0, Interp::Linear), Keyframe::new(0.0, 420.0, Interp::Linear)];
        assert!(c.validate().is_ok());
        c.keyframes = vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(0.0, 460.0, Interp::Linear)];
        assert!(c.validate().is_err());
        c.keyframes = vec![Keyframe::new(-0.1, 450.0, Interp::Linear), Keyframe::new(10.0, 460.0, Interp::Linear)];
        assert!(c.validate().is_err());
        c.keyframes = vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(120.1, 460.0, Interp::Linear)];
        c.duration_s = 120.0;
        assert!(c.validate().is_err());
        c.keyframes = vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(120.0, 460.0, Interp::Linear)];
        assert!(c.validate().is_ok());
        // Tiny gaps are legal.
        c.keyframes = vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(0.0001, 460.0, Interp::Linear)];
        assert!(c.validate().is_ok());

        // Temp 350..=590 inclusive.
        let mut c = good();
        c.keyframes[0].temp_f = 350.0;
        c.keyframes[1].temp_f = 590.0;
        assert!(c.validate().is_ok());
        c.keyframes[0].temp_f = 349.99;
        assert!(c.validate().is_err());
        c.keyframes[0].temp_f = 450.0;
        c.keyframes[1].temp_f = 590.01;
        assert!(c.validate().is_err());

        // Duration 15..=120 and >= last keyframe.
        let mut c = good();
        c.duration_s = 14.99;
        assert!(c.validate().is_err());
        c.duration_s = 15.0;
        assert!(c.validate().is_ok());
        c.duration_s = 120.0;
        assert!(c.validate().is_ok());
        c.duration_s = 120.01;
        assert!(c.validate().is_err());
        c.duration_s = 30.0;
        c.keyframes[1].t = 30.001;
        assert!(c.validate().is_err());
        c.keyframes[1].t = 30.0;
        assert!(c.validate().is_ok());
    }

    #[test]
    fn validate_and_fix_normalizes_and_rejects() {
        // Unsorted + out of range numeric values are clamped/sorted, text trimmed and truncated.
        let c = Curve::new(
            "fix-me",
            &format!("  {}🔥  ", "é".repeat(47)),
            vec![
                Keyframe::new(130.0, 700.0, Interp::Linear),
                Keyframe::new(-5.0, 300.0, Interp::Smooth),
                Keyframe::new(5.0, 900.0, Interp::Hold),
            ],
            5.0,
        )
        .with_description(&"d".repeat(250));
        let fixed = c.validate_and_fix().unwrap();
        assert_eq!(fixed.keyframes.len(), 3);
        assert!(close(fixed.keyframes[0].t, 0.0));
        assert!(close(fixed.keyframes[1].t, 5.0));
        assert!(close(fixed.keyframes[2].t, 120.0));
        assert!(close(fixed.keyframes[0].temp_f, 350.0));
        assert!(close(fixed.keyframes[1].temp_f, 590.0));
        assert!(close(fixed.keyframes[2].temp_f, 590.0));
        assert_eq!(fixed.name.chars().count(), 48);
        assert!(fixed.name.starts_with('é'));
        assert!(!fixed.name.contains(' '));
        assert_eq!(fixed.description.chars().count(), 200);
        // Duration raised to cover the last keyframe even though it was clamped up from 5.
        assert!(close(fixed.duration_s, 120.0));
        assert!(fixed.validate().is_ok());

        // Duration clamped into 15..=120.
        let c = Curve::new("a", "A", vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(10.0, 460.0, Interp::Linear)], 3.0);
        assert!(close(c.clone().validate_and_fix().unwrap().duration_s, 15.0));
        let c = Curve::new("a", "A", vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(10.0, 460.0, Interp::Linear)], 999.0);
        assert!(close(c.validate_and_fix().unwrap().duration_s, 120.0));
        // Duration is extended to cover a last keyframe past the original duration.
        let c = Curve::new("a", "A", vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(40.0, 460.0, Interp::Linear)], 20.0);
        assert!(close(c.validate_and_fix().unwrap().duration_s, 40.0));

        // 24 keyframes kept (earliest by time), extras dropped.
        let mut kfs: Vec<Keyframe> = (0..26).map(|i| Keyframe::new(i as f64, 450.0, Interp::Linear)).collect();
        kfs.reverse();
        let c = Curve::new("a", "A", kfs, 60.0);
        let fixed = c.validate_and_fix().unwrap();
        assert_eq!(fixed.keyframes.len(), 24);
        assert!(close(fixed.keyframes[0].t, 0.0));
        assert!(close(fixed.keyframes[23].t, 23.0));

        // Non-finite values are rejected, never clamped into something legal.
        let base = || Curve::new("a", "A", vec![Keyframe::new(0.0, 450.0, Interp::Linear), Keyframe::new(10.0, 460.0, Interp::Linear)], 30.0);
        let mut c = base();
        c.keyframes[1].t = f64::NAN;
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.keyframes[1].t = f64::INFINITY;
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.keyframes[0].temp_f = f64::NAN;
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.keyframes[1].temp_f = f64::INFINITY;
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.duration_s = f64::NAN;
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.duration_s = f64::INFINITY;
        assert!(c.validate_and_fix().is_err());

        // Unfixable structure: too few keyframes, duplicate times, empty name, bad id.
        let mut c = base();
        c.keyframes.truncate(1);
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.keyframes[1].t = 0.0;
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.name = "   ".into();
        assert!(c.validate_and_fix().is_err());
        let mut c = base();
        c.id = "bad id!".into();
        assert!(c.validate_and_fix().is_err());
    }

    #[test]
    fn share_code_round_trips_presets_and_unicode() {
        for c in Curve::builtin_presets() {
            let code = c.share_code();
            let back = Curve::from_share_code(&code).unwrap_or_else(|e| panic!("{}: {e}", c.id));
            assert_eq!(back.name, c.name);
            assert_eq!(back.description, c.description);
            assert_eq!(back.duration_s, c.duration_s);
            assert_eq!(back.id, c.id);
            assert_eq!(back.keyframes.len(), c.keyframes.len());
            for (a, b) in c.keyframes.iter().zip(back.keyframes.iter()) {
                assert!((a.t - b.t).abs() < 0.011);
                assert!((a.temp_f - b.temp_f).abs() < 0.051);
                assert_eq!(a.interp, b.interp);
            }
        }

        let c = Curve::new(
            "unicode",
            "Terp 🔥 Ramp ünïcode",
            vec![
                Keyframe::new(0.0, 420.5, Interp::Smooth),
                Keyframe::new(12.34, 515.5, Interp::Hold),
                Keyframe::new(30.0, 480.0, Interp::Linear),
            ],
            45.0,
        )
        .with_description("Décrit avec des accents, des emojis 🍯 et des symboles — ok");
        let code = c.share_code();
        assert!(code.starts_with("DEW1-"));
        assert!(code.is_ascii());
        let back = Curve::from_share_code(&code).unwrap();
        assert_eq!(back.name, c.name);
        assert_eq!(back.description, c.description);
        assert_eq!(back.duration_s, 45.0);
        assert_eq!(back.keyframes[0].temp_f, 420.5);
        assert_eq!(back.keyframes[1].t, 12.34);
        assert_eq!(back.keyframes[1].interp, Interp::Hold);
        assert_eq!(back.keyframes[0].interp, Interp::Smooth);

        // Lowercase prefix and wrapped whitespace are tolerated.
        let lower = format!("dew1-{}", &code[5..]);
        assert_eq!(Curve::from_share_code(&lower).unwrap().name, c.name);
        let wrapped = format!("  DEW1-{}\n  {} \n", &code[5..20], &code[20..]);
        assert_eq!(Curve::from_share_code(&wrapped).unwrap().name, c.name);
        let legacy = format!("DAB1-{}", &code[5..]);
        assert_eq!(Curve::from_share_code(&legacy).unwrap().name, c.name);

        // Long names/descriptions are truncated on character boundaries, not bytes.
        let long_name = "é".repeat(60);
        let long_desc = "🔥".repeat(230);
        let payload = serde_json::json!({
            "v": 1,
            "n": long_name,
            "d": long_desc,
            "k": [[0.0, 450.0, "L"], [10.0, 470.0, "S"]],
            "s": 30.0,
        });
        let back = Curve::from_share_code(&encode_payload(&payload)).unwrap();
        assert_eq!(back.name.chars().count(), CURVE_NAME_MAX);
        assert!(back.name.chars().all(|c| c == 'é'));
        assert_eq!(back.description.chars().count(), CURVE_DESC_MAX);
        assert!(back.description.chars().all(|c| c == '🔥'));
        assert!(back.validate().is_ok());

        // Optional description and interpolation default sensibly.
        let payload = serde_json::json!({
            "v": 1,
            "n": "Minimal",
            "k": [[0.0, 450.0], [10.0, 470.0]],
            "s": 30.0,
        });
        let back = Curve::from_share_code(&encode_payload(&payload)).unwrap();
        assert_eq!(back.description, "");
        assert_eq!(back.keyframes[0].interp, Interp::Linear);

        // Unsorted keyframes in a payload are accepted and sorted by validate_and_fix.
        let payload = serde_json::json!({
            "v": 1,
            "n": "Unsorted",
            "k": [[10.0, 470.0, "L"], [0.0, 450.0, "S"]],
            "s": 30.0,
        });
        let back = Curve::from_share_code(&encode_payload(&payload)).unwrap();
        assert!(close(back.keyframes[0].t, 0.0));
        assert!(close(back.keyframes[1].t, 10.0));
    }

    #[test]
    fn share_code_keeps_adjacent_fractional_keyframes_and_bounds_core_input() {
        let curve = Curve::new("precision", "Precision fixture", vec![
            Keyframe::new(0.0, 450.0125, Interp::Smooth),
            Keyframe::new(10.001, 451.0375, Interp::Hold),
            Keyframe::new(10.002, 452.0625, Interp::Linear),
        ], 20.0);
        curve.validate().unwrap();
        let restored = Curve::from_share_code(&curve.share_code()).unwrap();
        assert_eq!(restored.keyframes, curve.keyframes);
        assert_eq!(restored.duration_s, curve.duration_s);
        let oversized = format!("DEW1-{}", " ".repeat(MAX_SHARE_CODE_BYTES));
        assert!(Curve::from_share_code(&oversized).unwrap_err().to_string().contains("input limit"));
    }

    #[test]
    fn import_identity_is_deterministic_and_bounded_even_with_collisions() {
        // U+6E29 U+5EA6 (no ASCII alphanumeric characters).
        let unicode_name = "\u{6e29}\u{5ea6}";
        let curve = Curve::new("private-id", unicode_name, vec![
            Keyframe::new(0.0, 450.0, Interp::Linear),
            Keyframe::new(10.0, 460.0, Interp::Hold),
        ], 20.0);
        let code = curve.share_code();
        let a = Curve::prepare_import_code(&code, &[]).unwrap();
        let b = Curve::prepare_import_code(&code, &[]).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.id, "curve");
        assert!(!a.builtin && a.created_at.is_empty());
        let c = Curve::prepare_import_code(&code, &[a.clone()]).unwrap();
        assert_eq!(c.id, "curve-2");
        assert_ne!(c.name, a.name);
        let mut long = curve.clone();
        long.name = "a".repeat(CURVE_NAME_MAX);
        let code = long.share_code();
        let a = Curve::prepare_import_code(&code, &[]).unwrap();
        let b = Curve::prepare_import_code(&code, &[a.clone()]).unwrap();
        assert_eq!(b.name.chars().count(), CURVE_NAME_MAX);
        assert!(b.name.ends_with(" 2"));
        assert_ne!(a.id, b.id);
        assert_ne!(a.name, b.name);
        b.validate().unwrap();
    }

    #[test]
    fn share_code_rejects_malformed_and_out_of_range_payloads() {
        // Prefix / base64 / length / checksum.
        assert!(Curve::from_share_code("").is_err());
        assert!(Curve::from_share_code("nope").is_err());
        assert!(Curve::from_share_code("DEW1-").is_err());
        assert!(Curve::from_share_code("DAB2-AAAA").is_err());
        assert!(Curve::from_share_code("DEW1-***not-base64***").is_err());
        assert!(Curve::from_share_code("DEW1-AAAA").is_err()); // too short
        let good = encode_payload(&base_payload());
        let mut tampered = good.clone();
        let last = tampered.pop().unwrap();
        tampered.push(if last == 'A' { 'B' } else { 'A' });
        let err = Curve::from_share_code(&tampered).unwrap_err().to_string();
        assert!(err.contains("checksum") || err.contains("base64"), "{err}");
        // Corrupt JSON behind a valid checksum.
        let bytes = b"not json at all";
        let tag = Sha256::digest(bytes);
        let mut all = bytes.to_vec();
        all.extend_from_slice(&tag[..3]);
        let bad_json = format!("DEW1-{}", URL_SAFE_NO_PAD.encode(all));
        assert!(Curve::from_share_code(&bad_json).unwrap_err().to_string().contains("corrupt"));

        // Missing or wrong fields.
        let cases: Vec<(&str, Box<dyn Fn(&mut serde_json::Value)>)> = vec![
            ("missing v", Box::new(|p| { p.as_object_mut().unwrap().remove("v"); })),
            ("bad version", Box::new(|p| { p["v"] = serde_json::json!(2); })),
            ("string version", Box::new(|p| { p["v"] = serde_json::json!("1"); })),
            ("missing n", Box::new(|p| { p.as_object_mut().unwrap().remove("n"); })),
            ("non-string n", Box::new(|p| { p["n"] = serde_json::json!(5); })),
            ("empty n", Box::new(|p| { p["n"] = serde_json::json!("   "); })),
            ("non-string d", Box::new(|p| { p["d"] = serde_json::json!(12); })),
            ("missing s", Box::new(|p| { p.as_object_mut().unwrap().remove("s"); })),
            ("string s", Box::new(|p| { p["s"] = serde_json::json!("30"); })),
            ("missing k", Box::new(|p| { p.as_object_mut().unwrap().remove("k"); })),
            ("k not array", Box::new(|p| { p["k"] = serde_json::json!("nope"); })),
            ("short keyframe", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0], [10.0]]); })),
            ("non-array keyframe", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0], 5]); })),
            ("null temp", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0], [10.0, null]]); })),
            ("string temp", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0], [10.0, "480"]]); })),
            ("string t", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0], ["10", 480.0]]); })),
            ("bad interp", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0, "L"], [10.0, 480.0, "Z"]]); })),
            ("one keyframe", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0, "L"]]); })),
            ("duplicate times", Box::new(|p| { p["k"] = serde_json::json!([[5.0, 450.0, "L"], [5.0, 480.0, "L"]]); })),
            ("temp too high", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0, "L"], [10.0, 591.0, "L"]]); })),
            ("temp too low", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 349.0, "L"], [10.0, 480.0, "L"]]); })),
            ("negative t", Box::new(|p| { p["k"] = serde_json::json!([[-1.0, 450.0, "L"], [10.0, 480.0, "L"]]); })),
            ("t beyond 120", Box::new(|p| { p["k"] = serde_json::json!([[0.0, 450.0, "L"], [121.0, 480.0, "L"]]); p["s"] = serde_json::json!(120.0); })),
            ("duration too short", Box::new(|p| { p["s"] = serde_json::json!(10.0); })),
            ("duration too long", Box::new(|p| { p["s"] = serde_json::json!(130.0); })),
            ("duration below last key", Box::new(|p| { p["s"] = serde_json::json!(20.0); p["k"] = serde_json::json!([[0.0, 450.0, "L"], [25.0, 480.0, "L"]]); })),
            ("too many keyframes", Box::new(|p| {
                let k: Vec<serde_json::Value> = (0..25).map(|i| serde_json::json!([i as f64 * 0.5, 450.0, "L"])).collect();
                p["k"] = serde_json::Value::Array(k);
            })),
        ];
        for (label, mutate) in cases {
            let mut payload = base_payload();
            mutate(&mut payload);
            let code = encode_payload(&payload);
            assert!(Curve::from_share_code(&code).is_err(), "case should be rejected: {label}");
        }
        // Sanity: the untouched payload decodes.
        assert!(Curve::from_share_code(&encode_payload(&base_payload())).is_ok());
        // Out-of-range values are rejected, never silently clamped.
        let mut payload = base_payload();
        payload["k"] = serde_json::json!([[0.0, 999.0, "L"], [10.0, 480.0, "L"]]);
        assert!(Curve::from_share_code(&encode_payload(&payload)).is_err());
    }

    #[test]
    fn slug_and_formatting_edges() {
        assert_eq!(slug("Hello World!"), "hello-world");
        assert_eq!(slug("  Ünïcode — Curve  "), "n-code-curve");
        assert!(slug("🔥").starts_with("curve-"));
        assert!(slug("🔥").len() <= 14);
        let long = slug(&"abc ".repeat(40));
        assert!(long.len() <= 44 && long.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        assert_eq!(fmt_duration(0.0), "0:00");
        assert_eq!(fmt_duration(-4.0), "0:00");
        assert_eq!(fmt_duration(65.0), "1:05");
        assert_eq!(fmt_duration(125.4), "2:05");
        assert_eq!(fmt_duration(f64::NAN), "0:00");
        let c = Curve::new("x", "X", vec![Keyframe::new(0.0, 535.0, Interp::Linear), Keyframe::new(5.0, 430.0, Interp::Linear)], 30.0);
        assert_eq!(summarize_temps(&c), "535 > 430°F");
        assert_eq!(summarize_temps(&Curve::new("e", "E", vec![], 30.0)), "");
    }
}
