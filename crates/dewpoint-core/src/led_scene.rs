use crate::codec::Rgb;
use crate::lantern::{LanternKind, LedParams};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedScene {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: String,
    pub kind: LanternKind,
    pub color: Rgb,
    #[serde(default)]
    pub params: LedParams,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Categories in display order.
pub const CATEGORIES: [&str; 6] = ["Relax", "Focus", "Ambient", "Romance", "Party", "Energy"];

fn rgb(r: u8, g: u8, b: u8) -> Option<Rgb> {
    Some(Rgb::steady(r, g, b))
}

#[allow(clippy::too_many_arguments)]
fn scene_def(
    id: &str,
    name: &str,
    description: &str,
    category: &str,
    kind: LanternKind,
    color: Rgb,
    speed: f32,
    intensity: f32,
    brightness: f32,
    palette: Option<&str>,
    secondary: Option<Rgb>,
    tags: &[&str],
) -> LedScene {
    LedScene {
        id: id.to_string(),
        name: name.to_string(),
        description: description.to_string(),
        category: category.to_string(),
        kind,
        color,
        params: LedParams {
            speed,
            intensity,
            brightness,
            palette: palette.map(str::to_string),
            secondary,
        },
        tags: tags.iter().map(|t| t.to_string()).collect(),
    }
}

/// Handcrafted LED scenes across six categories.
pub fn scenes() -> Vec<LedScene> {
    vec![
        // Relax
        scene_def(
            "candlelight",
            "Candlelight",
            "Soft flickering amber glow like a candle in a dark room.",
            "Relax",
            LanternKind::Flicker,
            Rgb::steady(255, 170, 90),
            0.8,
            0.7,
            0.75,
            Some("ember"),
            None,
            &["warm", "low-light", "cozy"],
        ),
        scene_def(
            "ocean_drift",
            "Ocean Drift",
            "Slow rolling tide of deep blues with a bright cyan crest.",
            "Relax",
            LanternKind::Tide,
            Rgb::steady(20, 140, 200),
            0.7,
            0.6,
            0.8,
            Some("ocean"),
            rgb(0, 200, 255),
            &["calm", "water", "sleep"],
        ),
        scene_def(
            "forest_calm",
            "Forest Calm",
            "Gentle breathing greens that feel like a quiet walk in the woods.",
            "Relax",
            LanternKind::Breathing,
            Rgb::steady(40, 120, 70),
            0.5,
            0.5,
            0.65,
            Some("forest"),
            None,
            &["nature", "calm", "low-light"],
        ),
        scene_def(
            "rainy_window",
            "Rainy Window",
            "A dim blue-green cascade that moves like rain running down glass.",
            "Relax",
            LanternKind::Waterfall,
            Rgb::steady(60, 130, 180),
            0.6,
            0.5,
            0.6,
            Some("ocean"),
            rgb(100, 160, 200),
            &["rain", "calm", "low-light"],
        ),
        // Focus
        scene_def(
            "deep_focus",
            "Deep Focus",
            "Low, slow cool-blue breathing to keep you in the zone.",
            "Focus",
            LanternKind::Breathing,
            Rgb::steady(40, 90, 170),
            0.4,
            0.4,
            0.55,
            None,
            None,
            &["focus", "cool", "low-light"],
        ),
        scene_def(
            "reading_nook",
            "Reading Nook",
            "Steady warm white light, easy on the eyes for long reading sessions.",
            "Focus",
            LanternKind::Static,
            Rgb::steady(255, 214, 160),
            1.0,
            0.5,
            0.6,
            None,
            None,
            &["warm", "static", "low-light"],
        ),
        scene_def(
            "ice_cave",
            "Ice Cave",
            "Pale icy blue breathing, crisp and quiet like frozen air.",
            "Focus",
            LanternKind::Breathing,
            Rgb::steady(150, 210, 255),
            0.35,
            0.45,
            0.55,
            Some("ice"),
            None,
            &["cool", "calm", "focus"],
        ),
        scene_def(
            "mono_focus",
            "Mono Focus",
            "Clean neutral white with no motion to distract you.",
            "Focus",
            LanternKind::Static,
            Rgb::steady(220, 225, 235),
            1.0,
            0.4,
            0.5,
            Some("mono"),
            None,
            &["minimal", "focus", "cool"],
        ),
        // Ambient
        scene_def(
            "aurora_night",
            "Aurora Night",
            "Slow drifting emerald, cyan and violet ribbons across the room.",
            "Ambient",
            LanternKind::Aurora,
            Rgb::steady(0, 220, 160),
            0.4,
            0.7,
            0.75,
            Some("aurora"),
            None,
            &["ambient", "slow", "nature"],
        ),
        scene_def(
            "lavender_haze",
            "Lavender Haze",
            "Dreamy violet aurora drifting at half speed.",
            "Ambient",
            LanternKind::Aurora,
            Rgb::steady(170, 120, 255),
            0.35,
            0.6,
            0.7,
            Some("lavender"),
            None,
            &["ambient", "slow", "dreamy"],
        ),
        scene_def(
            "sunset_chill",
            "Sunset Chill",
            "Warm pulsing orange and pink like the last light of day.",
            "Ambient",
            LanternKind::Pulse,
            Rgb::steady(255, 130, 80),
            0.6,
            0.6,
            0.75,
            Some("sunset"),
            rgb(255, 90, 140),
            &["warm", "ambient", "slow"],
        ),
        scene_def(
            "galaxy",
            "Galaxy",
            "Shooting violet streaks across a deep indigo sky.",
            "Ambient",
            LanternKind::Meteor,
            Rgb::steady(140, 90, 220),
            0.5,
            0.7,
            0.75,
            Some("lavender"),
            rgb(80, 60, 180),
            &["space", "ambient", "dreamy"],
        ),
        // Romance
        scene_def(
            "romance",
            "Romance",
            "Slow breathing rose light for soft evenings together.",
            "Romance",
            LanternKind::Breathing,
            Rgb::steady(255, 80, 130),
            0.4,
            0.55,
            0.65,
            None,
            None,
            &["romance", "slow", "warm"],
        ),
        scene_def(
            "rose_quartz",
            "Rose Quartz",
            "Soft pink glitter shimmering like candlelight on crystal.",
            "Romance",
            LanternKind::Glitter,
            Rgb::steady(255, 120, 160),
            0.5,
            0.5,
            0.65,
            Some("candy"),
            None,
            &["romance", "sparkle", "soft"],
        ),
        scene_def(
            "candlelit_dinner",
            "Candlelit Dinner",
            "Warm embers swelling like a hearth at a quiet dinner table.",
            "Romance",
            LanternKind::Campfire,
            Rgb::steady(255, 120, 60),
            0.7,
            0.6,
            0.65,
            Some("ember"),
            rgb(255, 60, 40),
            &["warm", "dinner", "romance"],
        ),
        scene_def(
            "moonlight_serenade",
            "Moonlight Serenade",
            "Dim lavender breathing, slow as moonlight through a window.",
            "Romance",
            LanternKind::Breathing,
            Rgb::steady(150, 160, 255),
            0.3,
            0.45,
            0.5,
            Some("lavender"),
            None,
            &["romance", "sleep", "dim"],
        ),
        // Party
        scene_def(
            "rave",
            "Rave",
            "Hard fast strobe hits in electric neon for peak party energy.",
            "Party",
            LanternKind::Strobe,
            Rgb::steady(255, 0, 180),
            2.8,
            1.0,
            0.95,
            Some("neon"),
            rgb(0, 255, 220),
            &["party", "fast", "club"],
        ),
        scene_def(
            "party_starter",
            "Party Starter",
            "Classic disco flashes that get everyone on their feet.",
            "Party",
            LanternKind::Disco,
            Rgb::steady(255, 40, 200),
            2.0,
            0.95,
            0.95,
            Some("neon"),
            None,
            &["party", "fast", "dance"],
        ),
        scene_def(
            "fireworks_finale",
            "Fireworks Finale",
            "Burst after burst of bright color like a fireworks show.",
            "Party",
            LanternKind::Fireworks,
            Rgb::steady(255, 80, 200),
            1.8,
            1.0,
            0.95,
            Some("neon"),
            rgb(255, 200, 80),
            &["party", "bright", "celebration"],
        ),
        scene_def(
            "glitter_bomb",
            "Glitter Bomb",
            "Fast sparkling flecks dancing in neon green and pink.",
            "Party",
            LanternKind::Glitter,
            Rgb::steady(90, 255, 160),
            2.2,
            0.9,
            0.9,
            Some("neon"),
            rgb(255, 60, 200),
            &["party", "sparkle", "fast"],
        ),
        // Energy
        scene_def(
            "energize",
            "Energize",
            "Quick lime pulses with an emerald undertone to wake you up.",
            "Energy",
            LanternKind::Pulse,
            Rgb::steady(150, 255, 60),
            2.4,
            0.9,
            0.9,
            None,
            rgb(0, 230, 140),
            &["energy", "fast", "bright"],
        ),
        scene_def(
            "neon_pulse",
            "Neon Pulse",
            "Throbbing hot pink and cyan pulses with a club glow.",
            "Energy",
            LanternKind::Pulse,
            Rgb::steady(255, 0, 180),
            1.8,
            0.85,
            0.9,
            Some("neon"),
            rgb(0, 230, 255),
            &["energy", "neon", "fast"],
        ),
        scene_def(
            "sunrise",
            "Sunrise",
            "Warm orange and peach pulses building like the morning sun.",
            "Energy",
            LanternKind::Pulse,
            Rgb::steady(255, 170, 90),
            1.2,
            0.8,
            0.9,
            Some("sunset"),
            rgb(255, 110, 80),
            &["warm", "morning", "energy"],
        ),
        scene_def(
            "crystal_rush",
            "Crystal Rush",
            "Fast icy streaks shooting through pale blue light.",
            "Energy",
            LanternKind::Meteor,
            Rgb::steady(140, 220, 255),
            2.0,
            0.9,
            0.9,
            Some("ice"),
            rgb(0, 200, 255),
            &["energy", "cool", "fast"],
        ),
    ]
}

pub fn scene(id: &str) -> Option<LedScene> {
    scenes().into_iter().find(|s| s.id == id)
}

/// All categories in stable display order.
pub fn categories() -> Vec<String> {
    CATEGORIES.iter().map(|c| c.to_string()).collect()
}

/// Scenes belonging to a category (case-insensitive); empty for unknown categories.
pub fn scenes_in_category(category: &str) -> Vec<LedScene> {
    scenes()
        .into_iter()
        .filter(|s| s.category.eq_ignore_ascii_case(category))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lantern::palette;
    use std::collections::HashSet;

    #[test]
    fn library_has_at_least_18_scenes() {
        assert!(scenes().len() >= 18, "got {}", scenes().len());
        assert!(scenes().len() <= 24, "got {}", scenes().len());
    }

    #[test]
    fn ids_are_unique_and_valid() {
        let mut seen = HashSet::new();
        for s in scenes() {
            assert!(!s.id.is_empty(), "empty id");
            assert!(
                s.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'),
                "bad id: {}",
                s.id
            );
            assert!(seen.insert(s.id.clone()), "duplicate id: {}", s.id);
        }
    }

    #[test]
    fn names_and_descriptions_are_sane() {
        for s in scenes() {
            assert!(!s.name.is_empty() && s.name.chars().count() <= 40, "name: {:?}", s.name);
            assert!(!s.description.is_empty() && s.description.chars().count() <= 100, "desc: {:?}", s.description);
            assert!(!s.tags.is_empty(), "tags missing on {}", s.id);
            assert!(s.description.is_ascii(), "non-ascii desc on {}", s.id);
            assert!(s.name.is_ascii(), "non-ascii name on {}", s.id);
        }
    }

    #[test]
    fn palettes_resolve() {
        for s in scenes() {
            if let Some(id) = &s.params.palette {
                assert!(palette(id).is_some(), "scene {} uses unknown palette {:?}", s.id, id);
            }
        }
    }

    #[test]
    fn params_stay_in_range() {
        for s in scenes() {
            let p = s.params.normalized();
            assert!((0.25..=3.0).contains(&p.speed), "speed on {}: {}", s.id, p.speed);
            assert!((0.0..=1.0).contains(&p.intensity), "intensity on {}: {}", s.id, p.intensity);
            assert!((0.2..=1.0).contains(&p.brightness), "brightness on {}: {}", s.id, p.brightness);
        }
    }

    #[test]
    fn uses_variety_of_effects() {
        let kinds: HashSet<u8> = scenes().iter().map(|s| s.kind as u8).collect();
        assert!(kinds.len() >= 5, "only {} distinct effects", kinds.len());
    }

    #[test]
    fn every_category_has_at_least_3_scenes() {
        let cats = categories();
        assert_eq!(cats, CATEGORIES.iter().map(|c| c.to_string()).collect::<Vec<_>>());
        for c in &cats {
            let n = scenes_in_category(c).len();
            assert!(n >= 3, "category {} has {} scenes", c, n);
        }
        let library_cats: HashSet<String> = scenes().iter().map(|s| s.category.clone()).collect();
        let listed: HashSet<String> = cats.into_iter().collect();
        assert_eq!(library_cats, listed, "categories() must cover every scene category");
        assert!(scenes_in_category("nope").is_empty());
    }

    #[test]
    fn scene_lookup_works() {
        let c = scene("candlelight").expect("candlelight missing");
        assert_eq!(c.name, "Candlelight");
        assert_eq!(c.category, "Relax");
        assert_eq!(c.kind, LanternKind::Flicker);
        assert_eq!(c.params.palette.as_deref(), Some("ember"));
        assert!(scene("does-not-exist").is_none());
    }

    #[test]
    fn every_kind_is_one_of_the_curated_effects() {
        let valid: HashSet<u8> = LanternKind::ALL.iter().map(|k| *k as u8).collect();
        for s in scenes() {
            assert!(valid.contains(&(s.kind as u8)), "unknown kind on {}", s.id);
        }
    }
}
