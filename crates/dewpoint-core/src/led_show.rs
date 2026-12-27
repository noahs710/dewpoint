use crate::codec::Rgb;
use crate::error::CoreError;
use crate::lantern::{self, LanternKind, LedParams};
use serde::{Deserialize, Serialize};

const MAX_ID: usize = 48;
const MAX_NAME: usize = 48;
const MAX_DESCRIPTION: usize = 240;
const MAX_STEPS: usize = 24;
const MIN_HOLD_S: f64 = 0.3;
const MAX_HOLD_S: f64 = 30.0;
const MAX_TOTAL_S: f64 = 600.0;
const FALLBACK_HOLD_S: f64 = 5.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedStep {
    pub effect: LanternKind,
    pub color: Rgb,
    #[serde(default)]
    pub palette: Option<String>,
    #[serde(default = "one")]
    pub speed: f32,
    #[serde(default = "one")]
    pub intensity: f32,
    pub hold_s: f64,
}

fn one() -> f32 {
    1.0
}

impl LedStep {
    /// Build the effect params for this step, scaled to the given overall brightness.
    pub fn params(&self, brightness: f32) -> LedParams {
        LedParams {
            speed: self.speed,
            intensity: self.intensity,
            brightness,
            palette: self.palette.clone(),
            secondary: None,
        }
        .normalized()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedShow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub steps: Vec<LedStep>,
    #[serde(default)]
    pub loop_forever: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShowCursor {
    pub step_index: usize,
    pub local_ms: u64,
    pub progress: f64,
    pub cycle: u64,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn slug_from_name(name: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if out.len() > MAX_ID {
        out.truncate(MAX_ID);
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "show".to_string()
    } else {
        out
    }
}

/// Slugify a show name into a lowercase id, appending "-2", "-3", ... on collision with existing ids.
pub fn slug_id(name: &str, existing: &[String]) -> String {
    let base = slug_from_name(name);
    if !existing.iter().any(|e| e == &base) {
        return base;
    }
    let mut n = 2u32;
    loop {
        let suffix = format!("-{n}");
        let keep = MAX_ID.saturating_sub(suffix.len());
        let mut stem = base.clone();
        if stem.len() > keep {
            stem.truncate(keep);
        }
        while stem.ends_with('-') {
            stem.pop();
        }
        if stem.is_empty() {
            stem = "show".to_string();
        }
        let candidate = format!("{stem}{suffix}");
        if !existing.iter().any(|e| e == &candidate) {
            return candidate;
        }
        n += 1;
    }
}

impl LedShow {
    pub fn validate(&self) -> Result<(), CoreError> {
        let name = self.name.trim();
        let name_len = name.chars().count();
        if name_len == 0 || name_len > MAX_NAME {
            return Err(CoreError::Invalid("name must be 1..=48 characters".into()));
        }
        if !valid_id(&self.id) {
            return Err(CoreError::Invalid(
                "id must be 1..=48 ASCII letters, digits, '-' or '_'".into(),
            ));
        }
        if self.description.trim().chars().count() > MAX_DESCRIPTION {
            return Err(CoreError::Invalid("description must be at most 240 characters".into()));
        }
        if self.steps.is_empty() || self.steps.len() > MAX_STEPS {
            return Err(CoreError::Invalid("show must have 1..=24 steps".into()));
        }
        let mut total = 0.0;
        for s in &self.steps {
            if !s.hold_s.is_finite() || !(MIN_HOLD_S..=MAX_HOLD_S).contains(&s.hold_s) {
                return Err(CoreError::Invalid("step hold_s must be 0.3..=30 seconds".into()));
            }
            if !(0.25..=3.0).contains(&s.speed) {
                return Err(CoreError::Invalid("step speed must be 0.25..=3.0".into()));
            }
            if !(0.0..=1.0).contains(&s.intensity) {
                return Err(CoreError::Invalid("step intensity must be 0..=1".into()));
            }
            if let Some(p) = &s.palette {
                if lantern::palette(p).is_none() {
                    return Err(CoreError::Invalid("unknown palette".into()));
                }
            }
            total += s.hold_s;
        }
        if !total.is_finite() || total > MAX_TOTAL_S {
            return Err(CoreError::Invalid("show duration must be at most 600 seconds".into()));
        }
        Ok(())
    }

    pub fn sanitized(&self) -> Self {
        let mut out = self.clone();

        let name: String = out.name.trim().chars().take(MAX_NAME).collect();
        let name = name.trim_end().to_string();
        out.name = if name.is_empty() { "Untitled Show".to_string() } else { name };

        if !valid_id(&out.id) {
            out.id = slug_from_name(&out.name);
        }

        out.description = self.description.trim().chars().take(MAX_DESCRIPTION).collect();

        let mut steps: Vec<LedStep> = Vec::new();
        for s in &self.steps {
            if steps.len() >= MAX_STEPS {
                break;
            }
            if !s.hold_s.is_finite() {
                continue;
            }
            let speed = if s.speed.is_finite() { s.speed.clamp(0.25, 3.0) } else { 1.0 };
            let intensity = if s.intensity.is_finite() { s.intensity.clamp(0.0, 1.0) } else { 1.0 };
            let palette = s
                .palette
                .as_ref()
                .filter(|p| lantern::palette(p).is_some())
                .cloned();
            steps.push(LedStep {
                effect: s.effect,
                color: s.color,
                palette,
                speed,
                intensity,
                hold_s: s.hold_s.clamp(MIN_HOLD_S, MAX_HOLD_S),
            });
        }

        let mut kept: Vec<LedStep> = Vec::with_capacity(steps.len());
        let mut total = 0.0;
        for mut s in steps {
            let remaining = MAX_TOTAL_S - total;
            if remaining < MIN_HOLD_S {
                break;
            }
            if s.hold_s > remaining {
                s.hold_s = remaining;
                loop {
                    let sum = total + s.hold_s;
                    if sum <= MAX_TOTAL_S || s.hold_s < MIN_HOLD_S {
                        break;
                    }
                    s.hold_s -= sum - MAX_TOTAL_S;
                }
                if s.hold_s < MIN_HOLD_S {
                    break;
                }
            }
            total += s.hold_s;
            kept.push(s);
        }

        if kept.is_empty() {
            kept.push(LedStep {
                effect: LanternKind::Static,
                color: Rgb::default(),
                palette: None,
                speed: 1.0,
                intensity: 1.0,
                hold_s: FALLBACK_HOLD_S,
            });
        }
        out.steps = kept;
        out
    }

    pub fn duration_s(&self) -> f64 {
        self.steps.iter().map(|s| s.hold_s).sum()
    }

    pub fn step_at(&self, elapsed_s: f64) -> Option<ShowCursor> {
        if self.steps.is_empty() || !elapsed_s.is_finite() {
            return None;
        }
        let total = self.duration_s();
        if !total.is_finite() || total <= 0.0 {
            return None;
        }
        let elapsed = if elapsed_s < 0.0 { 0.0 } else { elapsed_s };
        let (position, cycle) = if self.loop_forever {
            let mut c = (elapsed / total).floor();
            if c < 4.5e15 {
                while (c + 1.0) * total <= elapsed {
                    c += 1.0;
                }
                while c > 0.0 && c * total > elapsed {
                    c -= 1.0;
                }
            }
            let mut pos = elapsed - c * total;
            if !(0.0..total).contains(&pos) {
                pos = 0.0;
            }
            (pos, c.max(0.0) as u64)
        } else {
            if elapsed >= total {
                return None;
            }
            (elapsed, 0)
        };

        let mut acc = 0.0;
        for (i, s) in self.steps.iter().enumerate() {
            let hold = if s.hold_s.is_finite() && s.hold_s > 0.0 { s.hold_s } else { 0.0 };
            let end = acc + hold;
            let is_last = i + 1 == self.steps.len();
            if position < end || is_last {
                let local_s = (position - acc).clamp(0.0, hold);
                let local_ms = (local_s * 1000.0).round() as u64;
                let progress = (position / total).clamp(0.0, 1.0);
                return Some(ShowCursor { step_index: i, local_ms, progress, cycle });
            }
            acc = end;
        }
        None
    }
}

fn step(effect: LanternKind, color: Rgb, hold_s: f64, speed: f32, intensity: f32) -> LedStep {
    LedStep { effect, color, palette: None, speed, intensity, hold_s }
}

fn show(
    id: &str,
    name: &str,
    description: &str,
    tag: &str,
    loop_forever: bool,
    steps: Vec<LedStep>,
) -> LedShow {
    LedShow {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        steps,
        loop_forever,
        builtin: true,
        tags: vec![tag.to_string()],
        created_at: String::new(),
    }
}

/// Curated built-in shows with stable ids and the "builtin" flag set.
pub fn builtin_shows() -> Vec<LedShow> {
    use LanternKind::*;
    vec![
        show(
            "chill-vibe",
            "Chill Vibe",
            "Soft cool tones that breathe slowly. An easy background glow.",
            "chill-vibe",
            true,
            vec![
                step(Breathing, Rgb::steady(90, 140, 255), 8.0, 0.6, 0.8),
                step(Aurora, Rgb::steady(0, 210, 190), 8.0, 0.5, 0.8),
                step(Breathing, Rgb::steady(150, 110, 255), 8.0, 0.6, 0.75),
            ],
        ),
        show(
            "party-mode",
            "Party Mode",
            "Fast color flashes and strobes for a full room.",
            "party-mode",
            true,
            vec![
                step(Disco, Rgb::steady(255, 40, 200), 3.0, 1.4, 1.0),
                step(Strobe, Rgb::steady(255, 255, 255), 2.0, 2.5, 1.0),
                step(Rainbow, Rgb::steady(255, 90, 0), 3.0, 1.5, 1.0),
                step(Fireworks, Rgb::steady(255, 220, 40), 2.0, 2.0, 1.0),
                step(Strobe, Rgb::steady(0, 220, 255), 2.0, 2.2, 1.0),
            ],
        ),
        show(
            "sunrise",
            "Sunrise",
            "A slow warm wake-up from ember to morning gold.",
            "sunrise",
            false,
            vec![
                step(NightLight, Rgb::steady(255, 150, 70), 8.0, 0.5, 0.6),
                step(Campfire, Rgb::steady(255, 110, 40), 8.0, 0.6, 0.8),
                step(Breathing, Rgb::steady(255, 180, 90), 8.0, 0.7, 0.9),
                step(Static, Rgb::steady(255, 225, 150), 8.0, 1.0, 1.0),
            ],
        ),
        show(
            "deep-focus",
            "Deep Focus",
            "Steady deep blues with almost no motion.",
            "deep-focus",
            true,
            vec![
                step(Static, Rgb::steady(20, 40, 120), 10.0, 1.0, 0.7),
                step(Breathing, Rgb::steady(40, 50, 160), 10.0, 0.4, 0.6),
                step(Tide, Rgb::steady(30, 80, 170), 10.0, 0.4, 0.65),
            ],
        ),
        show(
            "ember-glow",
            "Ember Glow",
            "Campfire warmth with a slow ember swell.",
            "ember-glow",
            true,
            vec![
                step(Campfire, Rgb::steady(255, 96, 24), 8.0, 0.7, 0.9),
                step(Flicker, Rgb::steady(255, 150, 40), 6.0, 0.8, 0.85),
                step(Meteor, Rgb::steady(220, 60, 20), 4.0, 0.6, 0.8),
                step(Breathing, Rgb::steady(180, 40, 20), 6.0, 0.5, 0.8),
            ],
        ),
        show(
            "ocean-drift",
            "Ocean Drift",
            "Layered cyan and teal waves that roll like surf.",
            "ocean-drift",
            true,
            vec![
                step(Waterfall, Rgb::steady(0, 190, 230), 8.0, 0.7, 0.9),
                step(Tide, Rgb::steady(0, 150, 170), 8.0, 0.6, 0.9),
                step(Breathing, Rgb::steady(10, 60, 160), 6.0, 0.5, 0.8),
                step(Aurora, Rgb::steady(40, 230, 200), 6.0, 0.6, 0.85),
            ],
        ),
        show(
            "neon-pulse",
            "Neon Pulse",
            "Driving magenta and cyan pulses for late-night energy.",
            "neon-pulse",
            true,
            vec![
                step(Pulse, Rgb::steady(255, 0, 170), 2.5, 1.6, 1.0),
                step(Static, Rgb::steady(0, 230, 255), 1.5, 1.0, 0.9),
                step(Pulse, Rgb::steady(140, 60, 255), 2.5, 1.8, 1.0),
                step(Strobe, Rgb::steady(240, 240, 255), 1.5, 2.0, 1.0),
                step(Rainbow, Rgb::steady(0, 80, 255), 3.0, 1.4, 1.0),
                step(Breathing, Rgb::steady(255, 0, 170), 3.0, 0.9, 0.9),
            ],
        ),
        show(
            "midnight",
            "Midnight",
            "Dim violet night light with drifting specks.",
            "midnight",
            true,
            vec![
                step(NightLight, Rgb::steady(120, 80, 200), 10.0, 0.4, 0.5),
                step(Glitter, Rgb::steady(220, 220, 255), 8.0, 0.5, 0.5),
                step(Aurora, Rgb::steady(70, 50, 160), 6.0, 0.4, 0.55),
                step(Breathing, Rgb::steady(30, 30, 90), 6.0, 0.3, 0.5),
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn rgb(r: u8, g: u8, b: u8) -> Rgb {
        Rgb::steady(r, g, b)
    }

    fn sample() -> LedShow {
        LedShow {
            id: "sample".into(),
            name: "Sample".into(),
            description: "Test show".into(),
            steps: vec![
                step(LanternKind::Static, rgb(255, 0, 0), 2.0, 1.0, 1.0),
                step(LanternKind::Breathing, rgb(0, 255, 0), 3.0, 1.0, 1.0),
                step(LanternKind::Flicker, rgb(0, 0, 255), 1.0, 1.0, 1.0),
            ],
            loop_forever: false,
            builtin: false,
            tags: vec!["test".into()],
            created_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn builtin_shows_are_valid_and_unique() {
        let shows = builtin_shows();
        assert!(shows.len() >= 8);
        let mut ids = HashSet::new();
        for s in &shows {
            let res = s.validate();
            assert!(res.is_ok(), "{} invalid: {:?}", s.id, res);
            assert!(s.builtin, "{} not marked builtin", s.id);
            assert_eq!(s.created_at, "", "{} created_at", s.id);
            assert!((3..=6).contains(&s.steps.len()), "{} has {} steps", s.id, s.steps.len());
            let d = s.duration_s();
            assert!((6.0..=40.0).contains(&d), "{} duration {}", s.id, d);
            assert!(!s.tags.is_empty(), "{} has no tags", s.id);
            assert!(ids.insert(s.id.clone()), "duplicate builtin id {}", s.id);
        }
        for tag in [
            "chill-vibe",
            "party-mode",
            "sunrise",
            "deep-focus",
            "ember-glow",
            "ocean-drift",
            "neon-pulse",
            "midnight",
        ] {
            assert!(
                shows.iter().any(|s| s.tags.iter().any(|t| t == tag)),
                "missing builtin tag {tag}"
            );
        }
        let first_ids: Vec<&str> = shows.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            first_ids,
            vec![
                "chill-vibe",
                "party-mode",
                "sunrise",
                "deep-focus",
                "ember-glow",
                "ocean-drift",
                "neon-pulse",
                "midnight"
            ]
        );
    }

    #[test]
    fn validate_accepts_sample_and_bounds() {
        assert!(sample().validate().is_ok());
        let mut s = sample();
        s.loop_forever = true;
        assert!(s.validate().is_ok());

        let mut s = sample();
        s.name = "n".repeat(48);
        assert!(s.validate().is_ok());

        let mut s = sample();
        s.id = format!("A_b-{}", "9".repeat(44));
        assert_eq!(s.id.len(), 48);
        assert!(s.validate().is_ok());

        let mut s = sample();
        s.description = "d".repeat(240);
        assert!(s.validate().is_ok());

        let mut s = sample();
        s.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 30.0, 3.0, 1.0)];
        s.steps[0].speed = 0.25;
        s.steps[0].intensity = 0.0;
        s.steps[0].hold_s = 0.3;
        assert!(s.validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_name() {
        let mut s = sample();
        s.name = "   ".into();
        assert!(matches!(s.validate(), Err(CoreError::Invalid(_))));
        s.name = String::new();
        assert!(s.validate().is_err());
        s.name = "n".repeat(49);
        assert!(s.validate().is_err());
        s.name = format!("  {}  ", "n".repeat(48));
        assert!(s.validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_id() {
        for bad in ["", "has space", "dot.id", "slash/id", "caf\u{e9}", "tab\tid"] {
            let mut s = sample();
            s.id = bad.into();
            assert!(matches!(s.validate(), Err(CoreError::Invalid(_))), "id {bad:?}");
        }
        let mut s = sample();
        s.id = "a".repeat(49);
        assert!(s.validate().is_err());
        s.id = "OK_id-9".into();
        assert!(s.validate().is_ok());
    }

    #[test]
    fn validate_rejects_long_description() {
        let mut s = sample();
        s.description = "d".repeat(241);
        assert!(matches!(s.validate(), Err(CoreError::Invalid(_))));
    }

    #[test]
    fn validate_rejects_bad_steps() {
        let mut s = sample();
        s.steps.clear();
        assert!(s.validate().is_err(), "empty steps");

        let mut s = sample();
        s.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 1.0, 1.0, 1.0); 25];
        assert!(s.validate().is_err(), "25 steps");

        let mut s = sample();
        s.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 30.0, 1.0, 1.0); 20];
        assert!(s.validate().is_ok(), "20 x 30s = 600s");
        s.steps.push(step(LanternKind::Static, rgb(1, 2, 3), 0.3, 1.0, 1.0));
        assert!(s.validate().is_err(), "over 600s");

        for hold in [0.29, 30.01, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 0.0] {
            let mut s = sample();
            s.steps[0].hold_s = hold;
            assert!(s.validate().is_err(), "hold {hold}");
        }
        for speed in [0.24, 3.01, f32::NAN, f32::INFINITY, -1.0] {
            let mut s = sample();
            s.steps[0].speed = speed;
            assert!(s.validate().is_err(), "speed {speed}");
        }
        for intensity in [-0.01, 1.01, f32::NAN, f32::INFINITY] {
            let mut s = sample();
            s.steps[0].intensity = intensity;
            assert!(s.validate().is_err(), "intensity {intensity}");
        }
    }

    #[test]
    fn validate_palette_rules() {
        let mut s = sample();
        s.steps[0].palette = Some("definitely-not-a-palette".into());
        match s.validate() {
            Err(CoreError::Invalid(msg)) => assert_eq!(msg, "unknown palette"),
            other => panic!("expected Invalid(unknown palette), got {other:?}"),
        }
        let p = lantern::PALETTES.first().expect("lantern palettes missing");
        let mut s = sample();
        s.steps[0].palette = Some(p.id.to_string());
        assert!(s.validate().is_ok(), "known palette {} rejected", p.id);
    }

    #[test]
    fn sanitized_clamps_and_defaults() {
        let show = LedShow {
            id: "Bad ID!".into(),
            name: "  My Cool Show  ".into(),
            description: format!("  {}  ", "d".repeat(300)),
            steps: vec![
                LedStep {
                    effect: LanternKind::Static,
                    color: rgb(1, 2, 3),
                    palette: Some("definitely-not-a-palette".into()),
                    speed: 9.0,
                    intensity: 2.0,
                    hold_s: 0.01,
                },
                LedStep {
                    effect: LanternKind::Static,
                    color: rgb(1, 2, 3),
                    palette: None,
                    speed: 0.0,
                    intensity: -1.0,
                    hold_s: 100.0,
                },
                LedStep {
                    effect: LanternKind::Static,
                    color: rgb(1, 2, 3),
                    palette: None,
                    speed: f32::NAN,
                    intensity: f32::NAN,
                    hold_s: 5.0,
                },
                LedStep {
                    effect: LanternKind::Static,
                    color: rgb(1, 2, 3),
                    palette: None,
                    speed: 1.0,
                    intensity: 1.0,
                    hold_s: f64::NAN,
                },
                LedStep {
                    effect: LanternKind::Static,
                    color: rgb(1, 2, 3),
                    palette: None,
                    speed: 1.0,
                    intensity: 1.0,
                    hold_s: f64::INFINITY,
                },
            ],
            loop_forever: true,
            builtin: true,
            tags: vec!["x".into()],
            created_at: "t".into(),
        };
        let s = show.sanitized();
        assert_eq!(s.name, "My Cool Show");
        assert_eq!(s.id, "my-cool-show");
        assert_eq!(s.description.chars().count(), 240);
        assert!(s.description.starts_with("ddd"));
        assert_eq!(s.steps.len(), 3);
        assert_eq!(s.steps[0].speed, 3.0);
        assert_eq!(s.steps[0].intensity, 1.0);
        assert_eq!(s.steps[0].hold_s, 0.3);
        assert_eq!(s.steps[0].palette, None);
        assert_eq!(s.steps[1].speed, 0.25);
        assert_eq!(s.steps[1].intensity, 0.0);
        assert_eq!(s.steps[1].hold_s, 30.0);
        assert_eq!(s.steps[2].speed, 1.0);
        assert_eq!(s.steps[2].intensity, 1.0);
        assert_eq!(s.steps[2].hold_s, 5.0);
        assert!(s.loop_forever);
        assert!(s.builtin);
        assert_eq!(s.tags, vec!["x".to_string()]);
        assert_eq!(s.created_at, "t");
        assert!(s.validate().is_ok());
    }

    #[test]
    fn sanitized_keeps_valid_palette_and_clears_unknown() {
        let p = lantern::PALETTES.first().expect("lantern palettes missing");
        let mut show = sample();
        show.steps[0].palette = Some(p.id.to_string());
        show.steps[1].palette = Some("nope".into());
        let s = show.sanitized();
        assert_eq!(s.steps[0].palette.as_deref(), Some(p.id));
        assert_eq!(s.steps[1].palette, None);
        assert!(s.validate().is_ok());
    }

    #[test]
    fn sanitized_fallbacks_for_name_id_and_steps() {
        let mut show = sample();
        show.name = "   ".into();
        show.id = "".into();
        show.steps.clear();
        show.builtin = true;
        let s = show.sanitized();
        assert_eq!(s.name, "Untitled Show");
        assert_eq!(s.id, "untitled-show");
        assert_eq!(s.steps.len(), 1);
        assert_eq!(s.steps[0].effect, LanternKind::Static);
        assert_eq!(s.steps[0].speed, 1.0);
        assert_eq!(s.steps[0].intensity, 1.0);
        assert_eq!(s.steps[0].hold_s, FALLBACK_HOLD_S);
        assert!(s.builtin);
        assert!(s.validate().is_ok(), "sanitized empty show falls back to one valid step");

        let mut all_bad = sample();
        all_bad.id = "keep-this_id".into();
        all_bad.name = "  Hello,   World!!!  ".into();
        all_bad.steps = vec![
            step(LanternKind::Disco, rgb(9, 9, 9), f64::NAN, 1.0, 1.0),
            step(LanternKind::Disco, rgb(9, 9, 9), f64::INFINITY, 1.0, 1.0),
        ];
        let s = all_bad.sanitized();
        assert_eq!(s.id, "keep-this_id");
        assert_eq!(s.name, "Hello,   World!!!");
        assert_eq!(s.steps.len(), 1);
        assert_eq!(s.steps[0].effect, LanternKind::Static);
        assert!(s.validate().is_ok());

        let mut punct = sample();
        punct.id = "bad id".into();
        punct.name = "!!!".into();
        let s = punct.sanitized();
        assert_eq!(s.name, "!!!");
        assert_eq!(s.id, "show");
        assert!(s.validate().is_ok());
    }

    #[test]
    fn sanitized_truncates_name_description_and_id() {
        let mut show = sample();
        let long_name = "A".repeat(60);
        show.name = format!("  {long_name}  ");
        show.id = String::new();
        show.description = "d".repeat(300);
        let s = show.sanitized();
        assert_eq!(s.name.chars().count(), 48);
        assert_eq!(s.id, "a".repeat(48));
        assert_eq!(s.description.chars().count(), 240);
        assert!(s.validate().is_ok());

        let mut show = sample();
        show.id = format!("  {}", "x".repeat(40));
        show.name = "  Hello,   World!!!  ".into();
        let s = show.sanitized();
        assert_eq!(s.id, "hello-world");
        assert!(s.validate().is_ok());

        let mut show = sample();
        show.id = "a".repeat(49);
        show.name = "Keep Name".into();
        let s = show.sanitized();
        assert_eq!(s.id, "keep-name");
        assert!(s.validate().is_ok());

        let mut show = sample();
        show.id = "Valid_Id-7".into();
        show.name = "Other Name".into();
        let s = show.sanitized();
        assert_eq!(s.id, "Valid_Id-7");
        assert!(!s.builtin);
    }

    #[test]
    fn sanitized_limits_step_count_and_total_duration() {
        let mut show = sample();
        show.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 1.0, 1.0, 1.0); 30];
        let s = show.sanitized();
        assert_eq!(s.steps.len(), 24);
        assert_eq!(s.duration_s(), 24.0);
        assert!(s.validate().is_ok());

        let mut show = sample();
        show.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 30.0, 1.0, 1.0); 24];
        let s = show.sanitized();
        assert_eq!(s.steps.len(), 20);
        assert!(s.duration_s() <= 600.0);
        assert_eq!(s.duration_s(), 600.0);
        assert!(s.validate().is_ok());

        let mut show = sample();
        show.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 30.0, 1.0, 1.0); 19];
        show.steps.push(step(LanternKind::Static, rgb(1, 2, 3), 29.8, 1.0, 1.0));
        show.steps.push(step(LanternKind::Static, rgb(1, 2, 3), 5.0, 1.0, 1.0));
        let s = show.sanitized();
        assert_eq!(s.steps.len(), 20);
        assert!(s.duration_s() <= 600.0);
        assert!((s.duration_s() - 599.8).abs() < 1e-9);
        assert!(s.validate().is_ok());

        let mut show = sample();
        show.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 30.0, 1.0, 1.0); 19];
        show.steps.push(step(LanternKind::Static, rgb(1, 2, 3), 29.0, 1.0, 1.0));
        show.steps.push(step(LanternKind::Static, rgb(1, 2, 3), 5.0, 1.0, 1.0));
        let s = show.sanitized();
        assert_eq!(s.steps.len(), 21);
        assert_eq!(s.steps.last().unwrap().hold_s, 1.0);
        assert!(s.duration_s() <= 600.0);
        assert!((s.duration_s() - 600.0).abs() < 1e-9);
        assert!(s.validate().is_ok());
    }

    #[test]
    fn slug_id_basic_and_collisions() {
        assert_eq!(slug_id("Chill Vibe", &[]), "chill-vibe");
        assert_eq!(slug_id("  Hello,   World!!!  ", &[]), "hello-world");
        assert_eq!(slug_id("", &[]), "show");
        assert_eq!(slug_id("---", &[]), "show");
        assert_eq!(slug_id("Cafe 2 Go", &[]), "cafe-2-go");
        assert_eq!(
            slug_id("chill-vibe", &["chill-vibe".to_string()]),
            "chill-vibe-2"
        );
        assert_eq!(
            slug_id(
                "chill-vibe",
                &["chill-vibe".to_string(), "chill-vibe-2".to_string()]
            ),
            "chill-vibe-3"
        );
        assert_eq!(
            slug_id(
                "chill-vibe",
                &[
                    "chill-vibe".to_string(),
                    "chill-vibe-2".to_string(),
                    "chill-vibe-3".to_string()
                ]
            ),
            "chill-vibe-4"
        );
        assert_eq!(slug_id("chill-vibe", &["other".to_string()]), "chill-vibe");

        let long = "a".repeat(60);
        let id = slug_id(&long, &["a".repeat(48)]);
        assert_eq!(id.len(), 48);
        assert_eq!(id, format!("{}-2", "a".repeat(46)));

        let dashed = format!("{} b", "a".repeat(47));
        let base = slug_id(&dashed, &[]);
        assert_eq!(base, "a".repeat(47));
        let collided = slug_id(&dashed, &[base.clone()]);
        assert_eq!(collided.len(), 48);
        assert_eq!(collided, format!("{}-2", "a".repeat(46)));

        let existing: Vec<String> = (0..5).map(|i| format!("party-{}", i + 2)).collect();
        let mut existing = existing;
        existing.push("party".into());
        assert_eq!(slug_id("Party", &existing), "party-7");
    }

    #[test]
    fn duration_sums_holds() {
        assert_eq!(sample().duration_s(), 6.0);
        let mut s = sample();
        s.steps.clear();
        assert_eq!(s.duration_s(), 0.0);
        s.steps.push(step(LanternKind::Static, rgb(1, 2, 3), 0.3, 1.0, 1.0));
        s.steps.push(step(LanternKind::Static, rgb(1, 2, 3), 1.7, 1.0, 1.0));
        assert!((s.duration_s() - 2.0).abs() < 1e-12);
    }

    #[test]
    fn step_at_rejects_bad_input() {
        let mut s = sample();
        s.steps.clear();
        assert_eq!(s.step_at(0.0), None);
        let s = sample();
        assert_eq!(s.step_at(f64::NAN), None);
        assert_eq!(s.step_at(f64::INFINITY), None);
        assert_eq!(s.step_at(f64::NEG_INFINITY), None);

        let mut zero = sample();
        zero.loop_forever = true;
        zero.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), 0.0, 1.0, 1.0)];
        assert_eq!(zero.step_at(0.0), None);

        let mut neg = sample();
        neg.loop_forever = true;
        neg.steps = vec![step(LanternKind::Static, rgb(1, 2, 3), -1.0, 1.0, 1.0)];
        assert_eq!(neg.step_at(0.0), None);
    }

    #[test]
    fn step_at_non_loop_boundaries() {
        let s = sample(); // holds 2.0, 3.0, 1.0; total 6.0; non-loop
        let c = s.step_at(0.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (0, 0, 0));
        assert_eq!(c.progress, 0.0);

        let c = s.step_at(1.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (0, 1000, 0));
        assert!((c.progress - 1.0 / 6.0).abs() < 1e-12);

        let c = s.step_at(2.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (1, 0, 0));
        assert!((c.progress - 2.0 / 6.0).abs() < 1e-12);

        let c = s.step_at(3.5).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (1, 1500, 0));
        assert!((c.progress - 3.5 / 6.0).abs() < 1e-12);

        let c = s.step_at(5.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (2, 0, 0));
        assert!((c.progress - 5.0 / 6.0).abs() < 1e-12);

        let c = s.step_at(5.5).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (2, 500, 0));
        assert!((c.progress - 5.5 / 6.0).abs() < 1e-12);

        let c = s.step_at(5.999).unwrap();
        assert_eq!(c.step_index, 2);
        assert_eq!(c.local_ms, 999);
        assert!(c.progress > 0.99 && c.progress < 1.0);

        assert_eq!(s.step_at(6.0), None);
        assert_eq!(s.step_at(6.5), None);
        assert_eq!(s.step_at(600.0), None);

        let neg = s.step_at(-3.0).unwrap();
        assert_eq!((neg.step_index, neg.local_ms, neg.progress, neg.cycle), (0, 0, 0.0, 0));
    }

    #[test]
    fn step_at_loop_wrap_and_multi_cycle() {
        let mut s = sample();
        s.loop_forever = true; // total 6.0

        let c = s.step_at(6.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (0, 0, 1));
        assert_eq!(c.progress, 0.0);

        let c = s.step_at(7.5).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (0, 1500, 1));
        assert!((c.progress - 0.25).abs() < 1e-12);

        let c = s.step_at(8.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (1, 0, 1));
        assert!((c.progress - 2.0 / 6.0).abs() < 1e-12);

        let c = s.step_at(11.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (2, 0, 1));
        assert!((c.progress - 5.0 / 6.0).abs() < 1e-12);

        let c = s.step_at(12.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (0, 0, 2));
        assert_eq!(c.progress, 0.0);

        let c = s.step_at(19.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (0, 1000, 3));
        assert!((c.progress - 1.0 / 6.0).abs() < 1e-12);

        let c = s.step_at(20.5).unwrap();
        assert_eq!(c.step_index, 1);
        assert_eq!(c.local_ms, 500);
        assert_eq!(c.cycle, 3);
        assert!((c.progress - 2.5 / 6.0).abs() < 1e-12);

        let c = s.step_at(-1.0).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.progress, c.cycle), (0, 0, 0.0, 0));

        let big = s.step_at(6.0 * 1000.0 + 0.5).unwrap();
        assert_eq!((big.step_index, big.local_ms, big.cycle), (0, 500, 1000));
        assert!((big.progress - 0.5 / 6.0).abs() < 1e-12);

        let huge = s.step_at(1e300).unwrap();
        assert!(huge.step_index < s.steps.len());
        assert!((0.0..=1.0).contains(&huge.progress));
        assert!(huge.cycle > 0);
        let near = s.step_at(1e18).unwrap();
        assert!(near.step_index < s.steps.len());
        assert!((0.0..=1.0).contains(&near.progress));
    }

    #[test]
    fn step_at_loop_handles_fractional_total_boundaries() {
        let mut s = sample();
        s.loop_forever = true;
        s.steps = vec![
            step(LanternKind::Static, rgb(1, 2, 3), 0.3, 1.0, 1.0),
            step(LanternKind::Static, rgb(4, 5, 6), 0.4, 1.0, 1.0),
        ];
        let total = s.duration_s();
        let c = s.step_at(0.3).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (1, 0, 0));

        let c = s.step_at(3.0 * total).unwrap();
        assert_eq!(c.cycle, 3);
        assert_eq!(c.step_index, 0);
        assert_eq!(c.local_ms, 0);
        assert_eq!(c.progress, 0.0);

        let c = s.step_at(total).unwrap();
        assert_eq!((c.step_index, c.local_ms, c.cycle), (0, 0, 1));

        let c = s.step_at(0.15).unwrap();
        assert_eq!((c.step_index, c.local_ms), (0, 150));
        assert!((c.progress - 0.15 / total).abs() < 1e-12);

        let c = s.step_at(0.5).unwrap();
        assert_eq!(c.step_index, 1);
        assert_eq!(c.local_ms, 200);
        assert!((c.progress - 0.5 / total).abs() < 1e-12);
    }

    #[test]
    fn step_params_mapping() {
        let mut st = step(LanternKind::Aurora, rgb(10, 20, 30), 4.0, 1.5, 0.6);
        let p = st.params(0.8);
        assert_eq!(p.speed, 1.5);
        assert_eq!(p.intensity, 0.6);
        assert_eq!(p.brightness, 0.8);
        assert_eq!(p.palette, None);
        assert_eq!(p.secondary, None);

        let pal = lantern::PALETTES.first().expect("lantern palettes missing");
        st.palette = Some(pal.id.to_string());
        let p = st.params(1.0);
        assert_eq!(p.palette.as_deref(), Some(pal.id));
        assert_eq!(p.brightness, 1.0);

        st.palette = Some("definitely-not-a-palette".into());
        assert_eq!(st.params(1.0).palette, None);

        let mut wild = step(LanternKind::Pulse, rgb(10, 20, 30), 1.0, 9.0, 2.0);
        let p = wild.params(0.0);
        assert_eq!(p.speed, 3.0);
        assert_eq!(p.intensity, 1.0);
        assert_eq!(p.brightness, 0.2);
        assert_eq!(p, p.normalized());
        wild.speed = 0.01;
        wild.intensity = -2.0;
        let p = wild.params(5.0);
        assert_eq!(p.speed, 0.25);
        assert_eq!(p.intensity, 0.0);
        assert_eq!(p.brightness, 1.0);
    }

    #[test]
    fn serde_roundtrip_and_defaults() {
        for show in builtin_shows() {
            let json = serde_json::to_string(&show).unwrap();
            let back: LedShow = serde_json::from_str(&json).unwrap();
            assert_eq!(back, show, "roundtrip {}", show.id);
        }
        let mut custom = sample();
        custom.id = "custom-1".into();
        custom.steps[1].palette = lantern::PALETTES.first().map(|p| p.id.to_string());
        let json = serde_json::to_string(&custom).unwrap();
        let back: LedShow = serde_json::from_str(&json).unwrap();
        assert_eq!(back, custom);

        let minimal = r#"{
            "id": "mini",
            "name": "Mini",
            "steps": [
                {"effect": "strobe", "color": {"r": 1, "g": 2, "b": 3, "anim": 1}, "hold_s": 1.5}
            ]
        }"#;
        let parsed: LedShow = serde_json::from_str(minimal).unwrap();
        assert_eq!(parsed.description, "");
        assert!(!parsed.loop_forever);
        assert!(!parsed.builtin);
        assert!(parsed.tags.is_empty());
        assert_eq!(parsed.created_at, "");
        assert_eq!(parsed.steps.len(), 1);
        assert_eq!(parsed.steps[0].effect, LanternKind::Strobe);
        assert_eq!(parsed.steps[0].palette, None);
        assert_eq!(parsed.steps[0].speed, 1.0);
        assert_eq!(parsed.steps[0].intensity, 1.0);
        assert_eq!(parsed.steps[0].hold_s, 1.5);
        assert!(parsed.validate().is_ok());

        let no_steps = r#"{"id": "x", "name": "X"}"#;
        let parsed: LedShow = serde_json::from_str(no_steps).unwrap();
        assert!(parsed.steps.is_empty());
        assert!(parsed.validate().is_err());
    }
}
