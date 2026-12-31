//! Unlockable cosmetics: themes, glass materials, HUD looks and avatar frames.
//! Locked items stay hidden everywhere; reaching a condition unlocks the item,
//! persists it in the default preference scope, and queues a celebration popup.
mod profile;
pub use profile::{ProfileDraft, avatar_view, profile_actions, profile_view};
use crate::{MUTED, Palette, State, TEXT, experience::Experience, label, overlays};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, col, el, row};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Level(u32),
    Achievements(usize),
    CreativeAchievements(usize),
}

impl Condition {
    fn why(self) -> String {
        match self {
            Condition::Level(n) => format!("Reached level {n}"),
            Condition::Achievements(n) => format!("Earned {n} achievements"),
            Condition::CreativeAchievements(n) => format!("Earned {n} creative badges"),
        }
    }
    fn met(self, level: u32, achievements: usize, creative_achievements: usize) -> bool {
        match self {
            Condition::Level(n) => level >= n,
            Condition::Achievements(n) => achievements >= n,
            Condition::CreativeAchievements(n) => creative_achievements >= n,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Theme(usize),
    Material(usize),
    Look(usize),
    Frame(usize),
}

#[derive(Clone, Debug)]
pub struct Unlock {
    pub id: &'static str,
    pub kind: Kind,
    pub name: &'static str,
    pub detail: &'static str,
    pub condition: Condition,
}

pub const MATERIALS: [(&str, [u8; 4]); 10] = [
    ("Frosted", [14, 25, 35, 45]),
    ("Glacier", [22, 40, 60, 30]),
    ("Smoked", [8, 55, 20, 65]),
    ("Honey", [10, 35, 70, 55]),
    ("Arctic", [26, 15, 85, 40]),
    ("Velvet", [6, 45, 30, 80]),
    ("Prism", [16, 60, 90, 70]),
    ("Onyx", [4, 70, 15, 35]),
    ("Aurora glass", [20, 50, 75, 90]),
    ("Diamond", [26, 80, 100, 100]),
];

pub const FRAMES: [(&str, u32); 6] = [
    ("No frame", 0),
    ("Bronze frame", 0xb0793f),
    ("Silver frame", 0xcbd3e8),
    ("Gold frame", 0xffd36e),
    ("Platinum frame", 0xc9bfff),
    ("Neon frame", 0xff4cb8),
];

pub const AVATAR_COLORS: [u32; 8] = [
    0xd3f57c, 0x79e8e4, 0xff9ecb, 0xffc46b, 0xbca3ff, 0x8ecae6, 0xf2f4fa, 0xff8c42,
];

pub const CATALOGUE: &[Unlock] = &[
    Unlock { id: "theme-16", kind: Kind::Theme(16), name: "Emberline", detail: "Molten copper over ash", condition: Condition::Level(2) },
    Unlock { id: "theme-17", kind: Kind::Theme(17), name: "Verdant", detail: "Moss and morning mist", condition: Condition::Achievements(3) },
    Unlock { id: "theme-18", kind: Kind::Theme(18), name: "Ultraviolet", detail: "Neon violet cyber glow", condition: Condition::CreativeAchievements(1) },
    Unlock { id: "theme-19", kind: Kind::Theme(19), name: "Solar Flare", detail: "Corona gold and plasma", condition: Condition::Level(3) },
    Unlock { id: "theme-20", kind: Kind::Theme(20), name: "Deep Sea", detail: "Abyssal teal depths", condition: Condition::Achievements(6) },
    Unlock { id: "theme-21", kind: Kind::Theme(21), name: "Sakura", detail: "Cherry blossom dawn", condition: Condition::CreativeAchievements(4) },
    Unlock { id: "theme-22", kind: Kind::Theme(22), name: "Carbon", detail: "Graphite monochrome", condition: Condition::Level(5) },
    Unlock { id: "theme-23", kind: Kind::Theme(23), name: "Lagoon", detail: "Tropical shallows", condition: Condition::Achievements(10) },
    Unlock { id: "theme-24", kind: Kind::Theme(24), name: "Monarch", detail: "Royal purple and gold", condition: Condition::CreativeAchievements(8) },
    Unlock { id: "theme-25", kind: Kind::Theme(25), name: "Obsidian Gold", detail: "Black glass, gold vein", condition: Condition::Level(8) },
    Unlock { id: "material-0", kind: Kind::Material(0), name: "Frosted", detail: "Soft blur, gentle tint", condition: Condition::Achievements(2) },
    Unlock { id: "material-1", kind: Kind::Material(1), name: "Glacier", detail: "Cold, bright and sharp", condition: Condition::Level(2) },
    Unlock { id: "material-2", kind: Kind::Material(2), name: "Smoked", detail: "Dark tint, low reflection", condition: Condition::CreativeAchievements(2) },
    Unlock { id: "material-3", kind: Kind::Material(3), name: "Honey", detail: "Warm glow, high reflection", condition: Condition::Achievements(5) },
    Unlock { id: "material-4", kind: Kind::Material(4), name: "Arctic", detail: "Maximum blur, icy highlights", condition: Condition::Level(4) },
    Unlock { id: "material-5", kind: Kind::Material(5), name: "Velvet", detail: "Deep tint, silky refraction", condition: Condition::CreativeAchievements(5) },
    Unlock { id: "material-6", kind: Kind::Material(6), name: "Prism", detail: "Bright, refractive sparkle", condition: Condition::Achievements(8) },
    Unlock { id: "material-7", kind: Kind::Material(7), name: "Onyx", detail: "Near-black glass", condition: Condition::Level(6) },
    Unlock { id: "material-8", kind: Kind::Material(8), name: "Aurora glass", detail: "Northern-lights refraction", condition: Condition::CreativeAchievements(9) },
    Unlock { id: "material-9", kind: Kind::Material(9), name: "Diamond", detail: "Everything at maximum", condition: Condition::Achievements(15) },
    Unlock { id: "look-5", kind: Kind::Look(5), name: "Vaporwave HUD", detail: "Pink/cyan HUD over deep purple glass", condition: Condition::Level(3) },
    Unlock { id: "look-6", kind: Kind::Look(6), name: "Forest HUD", detail: "Mossy HUD glass, calm greens", condition: Condition::Achievements(6) },
    Unlock { id: "look-7", kind: Kind::Look(7), name: "Sunset HUD", detail: "Amber-to-rose HUD glass", condition: Condition::CreativeAchievements(6) },
    Unlock { id: "look-8", kind: Kind::Look(8), name: "Glacier HUD", detail: "Ice-blue HUD, sharp reflections", condition: Condition::Level(6) },
    Unlock { id: "look-9", kind: Kind::Look(9), name: "Royal HUD", detail: "Gold on platinum over violet", condition: Condition::Achievements(12) },
    Unlock { id: "frame-1", kind: Kind::Frame(1), name: "Bronze frame", detail: "A warm bronze avatar ring", condition: Condition::Achievements(1) },
    Unlock { id: "frame-2", kind: Kind::Frame(2), name: "Silver frame", detail: "A cool silver avatar ring", condition: Condition::Achievements(5) },
    Unlock { id: "frame-3", kind: Kind::Frame(3), name: "Gold frame", detail: "A shining gold avatar ring", condition: Condition::Level(4) },
    Unlock { id: "frame-4", kind: Kind::Frame(4), name: "Platinum frame", detail: "A rare platinum avatar ring", condition: Condition::Achievements(12) },
    Unlock { id: "frame-5", kind: Kind::Frame(5), name: "Neon frame", detail: "A hot-pink neon avatar ring", condition: Condition::CreativeAchievements(7) },
];

fn default_scope(x: &Experience) -> &Value {
    &x.prefs["default"]
}

pub fn stored_ids(x: &Experience) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    // Cosmetic ownership is account-wide; migrate any old device-scoped IDs
    // without losing them when the device changes or is absent at startup.
    for (scope, prefs) in x.prefs.as_object().into_iter().flatten() {
        if scope != "default" && !scope.starts_with("device:") { continue; }
        if let Some(arr) = prefs.get("unlocks").and_then(|v| v.as_array()) {
            for v in arr {
                if let Some(id) = v.as_str() {
                    if !ids.iter().any(|e| e == id) {
                        ids.push(id.to_string());
                    }
                }
            }
        }
    }
    ids
}

pub fn is_unlocked(x: &Experience, id: &str) -> bool {
    stored_ids(x).iter().any(|e| e == id)
}

pub fn theme_unlocked(x: &Experience, index: usize) -> bool {
    index < 16 || is_unlocked(x, &format!("theme-{index}"))
}

pub fn profile_string(x: &Experience, field: &str) -> String {
    default_scope(x)
        .get(field)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

pub fn profile_u64(x: &Experience, field: &str, fallback: u64) -> u64 {
    default_scope(x).get(field).and_then(|v| v.as_u64()).unwrap_or(fallback)
}

pub fn set_default(s: &mut State, field: &str, value: Value) {
    if !s.experience.prefs.get("default").is_some_and(|v| v.is_object()) {
        s.experience.prefs["default"] = json!({});
    }
    s.experience.prefs["default"][field] = value;
    s.experience.save(s.live_launch);
}

/// Check conditions against the snapshot; persist and return newly unlocked items.
pub fn evaluate(s: &mut State, snap: &Snapshot) -> Vec<Unlock> {
    let level = snap.level.level;
    let achievements = snap.achievements.iter().filter(|a| a.unlocked).count();
    let creative_achievements = snap.achievements.iter()
        .filter(|a| a.unlocked && crate::bound_pages::progress::creative_badge(&a.id))
        .map(|a| a.id.as_str()).collect::<std::collections::BTreeSet<_>>().len();
    let stored = stored_ids(&s.experience);
    let fresh: Vec<Unlock> = CATALOGUE
        .iter()
        .filter(|u| !stored.iter().any(|id| id == u.id) && u.condition.met(level, achievements, creative_achievements))
        .cloned()
        .collect();
    let default_ids = default_scope(&s.experience)["unlocks"].as_array();
    let needs_migration = stored.iter().any(|id| !default_ids.is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id.as_str()))));
    if !fresh.is_empty() || needs_migration {
        let mut ids = stored;
        for u in &fresh {
            ids.push(u.id.to_string());
        }
        set_default(s, "unlocks", json!(ids));
    }
    fresh
}

pub fn apply(s: &mut State, u: &Unlock) {
    match u.kind {
        Kind::Theme(i) => s.select_theme(i),
        Kind::Material(i) => {
            let v = MATERIALS[i].1;
            let glass = crate::glass_surface_candidate::Glass::DEFAULT
                .with_value(0, v[0])
                .with_value(1, v[1])
                .with_value(2, v[2])
                .with_value(3, v[3]);
            crate::appearance_controls::set_glass(s, glass);
        }
        Kind::Look(i) => s.experience.set("look", json!(i), s.live_launch),
        Kind::Frame(i) => set_default(s, "avatar_frame", json!(i)),
    }
}

pub fn popup_view(p: Palette, s: &State) -> El {
    let Some(u) = s.unlock_queue.first() else { return el(); };
    let multiple = s.unlock_queue.len() > 1;
    let title=if !multiple {"New unlock".to_owned()}else{format!("{} new unlocks",s.unlock_queue.len())};
    let detail=if multiple {"Added to your collection".into()} else {u.condition.why()};
    let mut content=col().key("unlock-popup").w(460.).min_w(0.).gap(14.).padding(20.)
        .child(overlays::sheet_title(&title,&detail));
    for item in &s.unlock_queue {
        content=content.child(row().w_full().gap(12.).center_y()
            .child(profile::reward_symbol(p,item.kind))
            .child(col().grow(1.).min_w(0.).gap(3.)
                .child(label(item.name,15.,650.,TEXT).wrap())
                .child(label(if multiple {item.condition.why()} else {item.detail.into()},13.,400.,MUTED).wrap())));
    }
    content
}

pub fn popup_action(p:Palette,s:&State)->El {
    let Some(u)=s.unlock_queue.first() else{return el();};
    let multiple=s.unlock_queue.len()>1;
    let title=if multiple{"View collection"}else{match u.kind {
        Kind::Theme(_) => "Use theme",
        Kind::Material(_) => "Apply material",
        Kind::Look(_) => "Use HUD look",
        Kind::Frame(_) => "Use frame",
    }};
    overlays::sheet_action(p,"unlock-apply",title,overlays::SheetAction::Primary,true)
        .on_press(move|state:&mut State|{
            if !multiple && let Some(next)=state.unlock_queue.first().cloned(){
                apply(state,&next);
            }
            state.overlay(crate::navigation_model::Overlay::None);
            if multiple{
                state.overlay(crate::navigation_model::Overlay::Profile);
                state.profile_draft.collection=true;
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{achievements::level_for, session::SessionRecord, snapshot::SessionSummary};

    #[test]
    fn evaluate_unlocks_persists_once_and_reveals_only_earned_items() {
        let mut snap = Snapshot::default();
        snap.level = level_for(1000); // level 3
        snap.achievements = dewpoint_core::achievements::views(&Default::default(), &Default::default())
            .into_iter()
            .filter(|a| crate::bound_pages::progress::creative_badge(&a.id))
            .take(2)
            .map(|mut a| { a.unlocked = true; a })
            .collect();
        snap.sessions = (0..10)
            .map(|i| SessionSummary::from(&SessionRecord::new(&format!("s{i}"), "old", "new")))
            .collect();
        let mut state = State::from_preview_snapshot(snap.clone());
        let fresh = evaluate(&mut state, &snap);
        let ids: Vec<&str> = fresh.iter().map(|u| u.id).collect();
        assert!(ids.contains(&"theme-16"), "{ids:?}");
        assert!(ids.contains(&"frame-1"), "{ids:?}");
        assert!(ids.contains(&"material-2"), "{ids:?}");
        assert!(!ids.contains(&"theme-25"), "{ids:?}");
        assert!(is_unlocked(&state.experience, "theme-16"));
        assert!(theme_unlocked(&state.experience, 16));
        assert!(!theme_unlocked(&state.experience, 25));
        assert!(evaluate(&mut state, &snap).is_empty(), "second pass unlocks nothing new");
        assert_eq!(CATALOGUE.len(), 30);
    }

    #[test]
    fn session_count_alone_never_unlocks_new_cosmetics_and_existing_ids_survive() {
        let mut snap = Snapshot::default();
        snap.sessions = (0..80)
            .map(|i| SessionSummary::from(&SessionRecord::new(&format!("s{i}"), "old", "new")))
            .collect();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.experience.key = "default".into();
        // Legacy releases may have stored these before a device switch.
        state.experience.prefs = json!({"device:old":{"unlocks":["theme-18","theme-21","theme-18"]},
            "device:other":{"unlocks":["frame-5"]}});
        assert!(evaluate(&mut state, &snap).is_empty());
        assert!(is_unlocked(&state.experience, "theme-18"));
        assert!(is_unlocked(&state.experience, "theme-21"));
        assert!(is_unlocked(&state.experience, "frame-5"));
        assert!(!is_unlocked(&state.experience, "material-2"));
        assert_eq!(state.experience.prefs["default"]["unlocks"].as_array().unwrap().len(),3);
        // Once migrated, losing those historical device scopes changes nothing.
        state.experience.prefs.as_object_mut().unwrap().remove("device:old");
        state.experience.prefs.as_object_mut().unwrap().remove("device:other");
        assert!(evaluate(&mut state, &snap).is_empty());
        assert!(is_unlocked(&state.experience, "frame-5"));
    }
}
