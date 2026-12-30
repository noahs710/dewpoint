//! Unlockable cosmetics: themes, glass materials, HUD looks and avatar frames.
//! Locked items stay hidden everywhere; reaching a condition unlocks the item,
//! persists it in the default preference scope, and queues a celebration popup.
use crate::{
    DIM, MUTED, Palette, State, TEXT, c, ca, label, mono, panel,
    experience::{Experience, chip},
};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, TextStyle, col, el, row};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Condition {
    Level(u32),
    Achievements(usize),
    Sessions(usize),
    Xp(u32),
}

impl Condition {
    fn why(self) -> String {
        match self {
            Condition::Level(n) => format!("Reached level {n}"),
            Condition::Achievements(n) => format!("Earned {n} achievements"),
            Condition::Sessions(n) => format!("Recorded {n} sessions"),
            Condition::Xp(n) => format!("Earned {n} XP in total"),
        }
    }
    fn met(self, level: u32, xp: u32, achievements: usize, sessions: usize) -> bool {
        match self {
            Condition::Level(n) => level >= n,
            Condition::Achievements(n) => achievements >= n,
            Condition::Sessions(n) => sessions >= n,
            Condition::Xp(n) => xp >= n,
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

pub const AVATAR_GLYPHS: [&str; 12] = [
    "\u{2605}", "\u{263E}", "\u{26A1}", "\u{2744}", "\u{265E}", "\u{2665}",
    "\u{2666}", "\u{2600}", "\u{2601}", "\u{2693}", "\u{273F}", "\u{25C6}",
];
pub const AVATAR_COLORS: [u32; 8] = [
    0xd3f57c, 0x79e8e4, 0xff9ecb, 0xffc46b, 0xbca3ff, 0x8ecae6, 0xf2f4fa, 0xff8c42,
];

pub const CATALOGUE: &[Unlock] = &[
    Unlock { id: "theme-16", kind: Kind::Theme(16), name: "Emberline", detail: "Molten copper over ash", condition: Condition::Level(2) },
    Unlock { id: "theme-17", kind: Kind::Theme(17), name: "Verdant", detail: "Moss and morning mist", condition: Condition::Achievements(3) },
    Unlock { id: "theme-18", kind: Kind::Theme(18), name: "Ultraviolet", detail: "Neon violet cyber glow", condition: Condition::Sessions(10) },
    Unlock { id: "theme-19", kind: Kind::Theme(19), name: "Solar Flare", detail: "Corona gold and plasma", condition: Condition::Level(3) },
    Unlock { id: "theme-20", kind: Kind::Theme(20), name: "Deep Sea", detail: "Abyssal teal depths", condition: Condition::Achievements(6) },
    Unlock { id: "theme-21", kind: Kind::Theme(21), name: "Sakura", detail: "Cherry blossom dawn", condition: Condition::Sessions(25) },
    Unlock { id: "theme-22", kind: Kind::Theme(22), name: "Carbon", detail: "Graphite monochrome", condition: Condition::Level(5) },
    Unlock { id: "theme-23", kind: Kind::Theme(23), name: "Lagoon", detail: "Tropical shallows", condition: Condition::Achievements(10) },
    Unlock { id: "theme-24", kind: Kind::Theme(24), name: "Monarch", detail: "Royal purple and gold", condition: Condition::Sessions(50) },
    Unlock { id: "theme-25", kind: Kind::Theme(25), name: "Obsidian Gold", detail: "Black glass, gold vein", condition: Condition::Level(8) },
    Unlock { id: "material-0", kind: Kind::Material(0), name: "Frosted", detail: "Soft blur, gentle tint", condition: Condition::Achievements(2) },
    Unlock { id: "material-1", kind: Kind::Material(1), name: "Glacier", detail: "Cold, bright and sharp", condition: Condition::Level(2) },
    Unlock { id: "material-2", kind: Kind::Material(2), name: "Smoked", detail: "Dark tint, low reflection", condition: Condition::Sessions(10) },
    Unlock { id: "material-3", kind: Kind::Material(3), name: "Honey", detail: "Warm glow, high reflection", condition: Condition::Achievements(5) },
    Unlock { id: "material-4", kind: Kind::Material(4), name: "Arctic", detail: "Maximum blur, icy highlights", condition: Condition::Level(4) },
    Unlock { id: "material-5", kind: Kind::Material(5), name: "Velvet", detail: "Deep tint, silky refraction", condition: Condition::Sessions(25) },
    Unlock { id: "material-6", kind: Kind::Material(6), name: "Prism", detail: "Bright, refractive sparkle", condition: Condition::Achievements(8) },
    Unlock { id: "material-7", kind: Kind::Material(7), name: "Onyx", detail: "Near-black glass", condition: Condition::Level(6) },
    Unlock { id: "material-8", kind: Kind::Material(8), name: "Aurora glass", detail: "Northern-lights refraction", condition: Condition::Sessions(50) },
    Unlock { id: "material-9", kind: Kind::Material(9), name: "Diamond", detail: "Everything at maximum", condition: Condition::Achievements(15) },
    Unlock { id: "look-5", kind: Kind::Look(5), name: "Vaporwave HUD", detail: "Pink/cyan HUD over deep purple glass", condition: Condition::Level(3) },
    Unlock { id: "look-6", kind: Kind::Look(6), name: "Forest HUD", detail: "Mossy HUD glass, calm greens", condition: Condition::Achievements(6) },
    Unlock { id: "look-7", kind: Kind::Look(7), name: "Sunset HUD", detail: "Amber-to-rose HUD glass", condition: Condition::Sessions(30) },
    Unlock { id: "look-8", kind: Kind::Look(8), name: "Glacier HUD", detail: "Ice-blue HUD, sharp reflections", condition: Condition::Level(6) },
    Unlock { id: "look-9", kind: Kind::Look(9), name: "Royal HUD", detail: "Gold on platinum over violet", condition: Condition::Achievements(12) },
    Unlock { id: "frame-1", kind: Kind::Frame(1), name: "Bronze frame", detail: "A warm bronze avatar ring", condition: Condition::Achievements(1) },
    Unlock { id: "frame-2", kind: Kind::Frame(2), name: "Silver frame", detail: "A cool silver avatar ring", condition: Condition::Achievements(5) },
    Unlock { id: "frame-3", kind: Kind::Frame(3), name: "Gold frame", detail: "A shining gold avatar ring", condition: Condition::Level(4) },
    Unlock { id: "frame-4", kind: Kind::Frame(4), name: "Platinum frame", detail: "A rare platinum avatar ring", condition: Condition::Achievements(12) },
    Unlock { id: "frame-5", kind: Kind::Frame(5), name: "Neon frame", detail: "A hot-pink neon avatar ring", condition: Condition::Sessions(40) },
];

fn default_scope(x: &Experience) -> Value {
    x.prefs.get("default").cloned().unwrap_or(Value::Null)
}

pub fn stored_ids(x: &Experience) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for scope in ["default", x.key.as_str()] {
        if let Some(arr) = x.prefs.get(scope).and_then(|v| v.get("unlocks")).and_then(|v| v.as_array()) {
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
    let xp = snap.level.xp_total;
    let achievements = snap.achievements.iter().filter(|a| a.unlocked).count();
    let sessions = snap.sessions.len();
    let stored = stored_ids(&s.experience);
    let fresh: Vec<Unlock> = CATALOGUE
        .iter()
        .filter(|u| !stored.iter().any(|id| id == u.id) && u.condition.met(level, xp, achievements, sessions))
        .cloned()
        .collect();
    if !fresh.is_empty() {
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

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Theme(_) => "THEME",
        Kind::Material(_) => "GLASS MATERIAL",
        Kind::Look(_) => "HUD LOOK",
        Kind::Frame(_) => "AVATAR FRAME",
    }
}

pub fn popup_view(p: Palette, s: &State) -> El {
    let Some(u) = s.unlock_queue.first() else {
        return el();
    };
    let apply_label = match u.kind {
        Kind::Theme(_) => "Use theme",
        Kind::Material(_) => "Apply material",
        Kind::Look(_) => "Use HUD look",
        Kind::Frame(_) => "Use frame",
    };
    col().key("unlock-popup").w_full().min_w(0.).gap(10.).padding(4.)
        .child(row().w_full().center_y().gap(12.)
            .child(el().size(52., 52.).radius(14.).center().fill(ca(p.primary, 0.16))
                .child(label("\u{2726}", 26., 700., p.primary)))
            .child(col().grow(1.).min_w(0.).gap(3.)
                .child(label(format!("NEW UNLOCK · {}", kind_label(u.kind)), 11., 700., p.secondary))
                .child(label(u.name, 21., 700., TEXT).wrap_anywhere())
                .child(label(u.detail, 12.5, 400., MUTED).wrap_anywhere())))
        .child(label(
            format!("{} — nicely earned. Find it in Appearance whenever you want it.", u.condition.why()),
            12.5, 500., TEXT,
        ).w_full().wrap_anywhere())
        .child(row().w_full().gap(8.).flex_wrap()
            .child(chip(p, apply_label).key("unlock-apply").role("button").label(apply_label).focusable(true)
                .on_press(|state: &mut State| {
                    if let Some(next) = state.unlock_queue.first().cloned() {
                        apply(state, &next);
                    }
                    state.overlay(crate::navigation_model::Overlay::None);
                }))
            .child(chip(p, "Collect").key("unlock-collect").role("button").label("Collect").focusable(true)
                .on_press(|state: &mut State| state.overlay(crate::navigation_model::Overlay::None))))
}

pub fn avatar_view(p: Palette, s: &State, size: f32) -> El {
    let x = &s.experience;
    let name = profile_string(x, "profile_name");
    let icon = profile_u64(x, "avatar_icon", 0) as usize;
    let color = AVATAR_COLORS[profile_u64(x, "avatar_color", 0) as usize % AVATAR_COLORS.len()];
    let frame = profile_u64(x, "avatar_frame", 0) as usize;
    let face = name
        .chars()
        .next()
        .map(|ch| ch.to_string())
        .unwrap_or_else(|| AVATAR_GLYPHS[icon % AVATAR_GLYPHS.len()].to_string());
    let mut face_el = el().size(size, size).radius(size / 2.).center().fill(ca(color, 0.22));
    if frame > 0 && frame < FRAMES.len() {
        face_el = face_el.border(2.5, c(FRAMES[frame].1));
    } else {
        face_el = face_el.border(1., ca(p.tint, 0.35));
    }
    face_el.child(label(face, size * 0.42, 700., color))
}

fn picker_row(p: Palette, keys: Vec<El>) -> El {
    let mut out = row().w_full().min_w(0.).gap(6.).flex_wrap();
    for k in keys {
        out = out.child(k);
    }
    let _ = p;
    out
}

pub fn profile_view(p: Palette, s: &State, snap: &Snapshot) -> El {
    let x = &s.experience;
    let name = profile_string(x, "profile_name");
    let display_name = if name.trim().is_empty() { "Dewpoint user".to_string() } else { name.clone() };
    let ach_count = snap.achievements.iter().filter(|a| a.unlocked).count();
    let fraction = if snap.level.xp_needed == 0 {
        1.0
    } else {
        (snap.level.xp_into_level as f32 / snap.level.xp_needed as f32).clamp(0., 1.)
    };
    let mut body = col().key("profile-page").w_full().min_w(0.).gap(14.).padding(4.)
        .child(row().w_full().center_y().gap(14.)
            .child(avatar_view(p, s, 64.))
            .child(col().grow(1.).min_w(0.).gap(3.)
                .child(label(display_name, 22., 700., TEXT).wrap_anywhere())
                .child(label(format!("Level {} · {}", snap.level.level, snap.level.title), 13., 600., MUTED))
                .child(mono(format!("{} XP total", snap.level.xp_total), 12., DIM))))
        .child(col().gap(5.)
            .child(row().justify_between()
                .child(label("Your name", 13., 600., TEXT))
                .child(label(format!("{} XP into level · {} to go", snap.level.xp_into_level, snap.level.xp_needed.saturating_sub(snap.level.xp_into_level)), 11., 500., MUTED)))
            .child(el().key("profile-xp-bar").w_full().h(8.).radius(4.).fill(ca(p.tint, 0.12))
                .border(1., ca(p.tint, 0.16))
                .child(row().w_full().h_full()
                    .child(el().grow(fraction.max(0.001)).h_full().radius(4.).fill(c(p.primary)))
                    .child(el().grow((1. - fraction).max(0.001)).h_full())))
            .child(label("XP is carried over from dab results and achievements. Levels unlock looks, themes and materials.", 11., 400., MUTED).wrap_anywhere()));

    let name_row = row().w_full().min_w(0.).gap(8.).center_y()
        .child(crate::text_fields::single_line(&s.profile_name_edit, TextStyle::new(13., 600.))
            .key("profile-name-input").label("Profile name").max_len(24)
            .w(0.).grow(1.).min_w(0.).h(34.).px(8.).radius(8.)
            .fill(ca(0xffffff, 0.06)).border(1., ca(0xffffff, 0.14))
            .color(c(TEXT))
            .on_edit_opt(|state: &mut State| Some(&mut state.profile_name_edit)))
        .child(chip(p, "Save name").key("profile-name-save").role("button").label("Save name").focusable(true)
            .on_press(|state: &mut State| {
                let next = state.profile_name_edit.text.trim().chars().take(24).collect::<String>();
                set_default(state, "profile_name", json!(next));
            }));
    body = body.child(col().gap(6.)
        .child(label("Pick a name people will see here and on your level badge.", 12.5, 400., MUTED).wrap_anywhere())
        .child(name_row));

    let icon_now = profile_u64(x, "avatar_icon", 0);
    let icons: Vec<El> = AVATAR_GLYPHS
        .iter()
        .enumerate()
        .map(|(i, g)| {
            chip(p, *g)
                .key(format!("avatar-icon-{i}"))
                .role("button")
                .label("Avatar icon")
                .focusable(true)
                .on_press(move |state: &mut State| set_default(state, "avatar_icon", json!(i as u64)))
                .child(label(if icon_now == i as u64 { "●" } else { *g }, 14., 700., TEXT))
        })
        .collect();
    let color_now = profile_u64(x, "avatar_color", 0);
    let colors: Vec<El> = AVATAR_COLORS
        .iter()
        .enumerate()
        .map(|(i, cval)| {
            chip(p, "●")
                .key(format!("avatar-color-{i}"))
                .role("button")
                .label("Avatar color")
                .focusable(true)
                .on_press(move |state: &mut State| set_default(state, "avatar_color", json!(i as u64)))
                .child(el().size(14., 14.).radius(7.).fill(c(*cval)))
                .child(label(if color_now == i as u64 { " ●" } else { "" }, 10., 700., TEXT))
        })
        .collect();
    let frame_now = profile_u64(x, "avatar_frame", 0);
    let mut frames: Vec<El> = vec![chip(p, FRAMES[0].0)
        .key("avatar-frame-0").role("button").label(FRAMES[0].0).focusable(true)
        .on_press(|state: &mut State| set_default(state, "avatar_frame", json!(0u64)))
        .child(label(if frame_now == 0 { "● " } else { "" }, 11., 700., TEXT))];
    for (i, (fname, fcolor)) in FRAMES.iter().enumerate().skip(1) {
        if is_unlocked(x, &format!("frame-{i}")) {
            let active = frame_now == i as u64;
            frames.push(chip(p, *fname)
                .key(format!("avatar-frame-{i}"))
                .role("button")
                .label(*fname)
                .focusable(true)
                .on_press(move |state: &mut State| set_default(state, "avatar_frame", json!(i as u64)))
                .child(el().size(12., 12.).radius(6.).fill(ca(*fcolor, 0.9)).border(1.5, c(*fcolor)))
                .child(label(if active { " ●" } else { "" }, 11., 700., TEXT)));
        }
    }
    body = body
        .child(col().gap(6.)
            .child(label("Avatar icon — shown until you pick a name initial.", 12.5, 400., MUTED).wrap_anywhere())
            .child(picker_row(p, icons)))
        .child(col().gap(6.)
            .child(label("Avatar color", 12.5, 400., MUTED).wrap_anywhere())
            .child(picker_row(p, colors)))
        .child(col().gap(6.)
            .child(label("Avatar frame — frames unlock as you earn achievements and levels.", 12.5, 400., MUTED).wrap_anywhere())
            .child(picker_row(p, frames)));

    match crate::studio::pin(snap, x) {
        Some(text) => {
            body = body.child(panel(p).key("profile-pin").w_full().min_w(0.).padding(12.).gap(4.)
                .child(label("PINNED ACHIEVEMENT", 11., 700., p.secondary))
                .child(label(text, 13., 600., TEXT).wrap_anywhere())
                .child(label("Change it from any badge on the Achievements page.", 11., 400., MUTED).wrap_anywhere()));
        }
        None => {
            body = body.child(label("Pin a favourite achievement on the Achievements page and it will live here.", 12., 400., MUTED).wrap_anywhere());
        }
    }

    let stored = stored_ids(x);
    let unlocked_names = |kind: Kind| -> Vec<String> {
        CATALOGUE
            .iter()
            .filter(|u| matches!((u.kind, kind), (Kind::Theme(_), Kind::Theme(_)) | (Kind::Material(_), Kind::Material(_)) | (Kind::Look(_), Kind::Look(_)) | (Kind::Frame(_), Kind::Frame(_))) && stored.iter().any(|id| id == u.id))
            .map(|u| u.name.to_string())
            .collect()
    };
    let _ = ach_count;
    let mut unlock_lines = col().w_full().min_w(0.).gap(4.);
    for (title, kind) in [("Themes", Kind::Theme(0)), ("Glass materials", Kind::Material(0)), ("HUD looks", Kind::Look(0)), ("Avatar frames", Kind::Frame(0))] {
        let names = unlocked_names(kind);
        unlock_lines = unlock_lines.child(label(
            if names.is_empty() {
                format!("{title}: none yet — keep dabbing and earning badges")
            } else {
                format!("{title}: {}", names.join(", "))
            },
            12.5, 400., TEXT,
        ).w_full().wrap_anywhere());
    }
    body.child(panel(p).key("profile-unlocks").w_full().min_w(0.).padding(12.).gap(6.)
        .child(label(format!("UNLOCKS · {} OF {} EARNED", stored.len(), CATALOGUE.len()), 11., 700., p.secondary))
        .child(unlock_lines)
        .child(label("Locked unlocks stay hidden until you earn them — a popup celebrates each new one.", 11., 400., MUTED).wrap_anywhere()))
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
}