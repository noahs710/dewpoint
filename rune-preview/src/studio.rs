use crate::{
    MUTED, Palette, State, TEXT,
    experience::{Experience, chip, choice},
    label,
};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, Tx, col, row};
use serde_json::json;

/// (name, primary, secondary, base, glass reflection, atmosphere);
/// 255 means "leave unchanged" for reflection/atmosphere. Transparency is independent.
const LOOKS: [(&str, u32, u32, u32, u8, u8); 10] = [
    ("Standard", 0, 0, 0, 255, 255),
    ("Cyberpunk", 0xff4cb8, 0x35f7ff, 0x170c27, 40, 110),
    ("Minimal", 0xf2f4fa, 0xb3bac4, 0x141517, 15, 90),
    ("Hologram", 0x6bfff2, 0xc999ff, 0x062638, 70, 125),
    ("Retro", 0xffc670, 0xf77654, 0x321826, 25, 100),
    ("Vaporwave", 0xff71ce, 0x01cdfe, 0x1a0533, 45, 120),
    ("Forest", 0x7ee787, 0x2f9e6e, 0x0a1f14, 60, 95),
    ("Sunset", 0xffb347, 0xff5e62, 0x2d0a1e, 30, 115),
    ("Glacier", 0xa5f3fc, 0x818cf8, 0x0b1026, 75, 105),
    ("Royal", 0xffd700, 0xc9bfff, 0x1c1033, 85, 110),
];
pub fn rank(n: usize) -> usize {
    [1, 3, 6, 10].into_iter().filter(|v| n >= *v).count()
}
pub fn hud(mut p: Palette, s: &Snapshot, x: Option<&Experience>) -> Palette {
    let i = x.map_or(0, |v| v.setting("look") as usize);
    let allowed = i > 0 && i < LOOKS.len() && (i <= rank(s.achievements.iter().filter(|a| a.unlocked).count())
        || x.is_some_and(|v| crate::unlockables::is_unlocked(v, &format!("look-{i}"))));
    if allowed {
        let (_, fg, alt, bg, refl, atm) = LOOKS[i];
        p.primary = fg;
        p.secondary = alt;
        p.tint = fg;
        p.base = bg;
        p.bottom = bg;
        p.blooms = [alt, fg, alt];
        if refl != 255 {
            // A cosmetic look cannot silently reintroduce density into clear glass.
            p.glass = p.glass.with_value(2, refl);
        }
        if atm != 255 {
            p.atmosphere = atm;
        }
    }
    p
}
pub fn hud_looks(p: Palette, x: &Experience, s: &Snapshot) -> El {
    let level = rank(s.achievements.iter().filter(|a| a.unlocked).count());
    let extra_unlocked = (5..LOOKS.len())
        .filter(|i| crate::unlockables::is_unlocked(x, &format!("look-{i}")))
        .count();
    let out = col().w_full().min_w(0.).gap(10.)
        .child(label(format!("HUD looks · {} of {} unlocked", level + 1 + extra_unlocked, LOOKS.len()), 13., 600., MUTED))
        .child(label("A look changes HUD accent colours and glow while keeping your glass transparency. The HUD opens while you try looks.", 11.5, 400., MUTED).wrap_anywhere());
    let mut looks = row().gap(5.).flex_wrap();
    for (i, (name, _, _, _, _, _)) in LOOKS.iter().enumerate() {
        let is_new = i >= 5;
        if is_new && !crate::unlockables::is_unlocked(x, &format!("look-{i}")) {
            continue;
        }
        looks = looks.child(
            chip(
                p,
                format!(
                    "{}{}",
                    if x.setting("look") == i as u64 {
                        "• "
                    } else {
                        ""
                    },
                    name
                ),
            )
            .disabled(i > level && !is_new)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.hud_edit_preview(tx);
                let allowed = i <= rank(
                    s.bridge
                        .snapshot()
                        .achievements
                        .iter()
                        .filter(|a| a.unlocked)
                        .count(),
                ) || crate::unlockables::is_unlocked(&s.experience, &format!("look-{i}"));
                if allowed {
                    s.experience.set("look", json!(i), s.live_launch)
                }
            }),
        );
    }
    out.child(looks)
}
pub fn presets(p:Palette,x:&Experience)->El {
    let out=col().w_full().min_w(0.).gap(10.)
        .child(choice(p,x,"preset","Preset",&["A","B","C"]))
        .child(row().gap(6.).flex_wrap()
        .child(chip(p,"Save look").key("save-look").on_press(|s:&mut State|{
            let x=&mut s.experience;let slot=format!("saved{}",x.setting("preset"));
            let value=json!({"theme":s.theme,"gradient":x.setting("gradient"),"density":x.setting("density"),"atmosphere":x.setting("atmosphere"),"accent":x.profile()["accent"],"look":x.setting("look"),"ambient":x.setting("ambient"),"type_size":x.setting("type_size")});
            x.set(&slot,value,s.live_launch);
            x.note="Look saved on this computer.".into();
        })).child(chip(p,"Apply look").on_press(|s:&mut State|{
            let slot=format!("saved{}",s.experience.setting("preset"));
            let v=s.experience.profile()[slot].clone();
            if let Some(i)=v["theme"].as_u64().filter(|n|(*n as usize)<crate::THEMES.len()){
                s.select_theme(i as usize);
                let level=rank(s.bridge.snapshot().achievements.iter().filter(|a|a.unlocked).count());
                let x=&mut s.experience;
                for k in ["gradient","accent","ambient","type_size"] {
                    if let Some(value) = v.get(k) { x.prefs[&x.key][k] = value.clone(); }
                }
                x.prefs[&x.key]["atmosphere"]=json!(v["atmosphere"].as_u64().filter(|n|*n<=200).unwrap_or(100));
                if let Some(n)=v["look"].as_u64().filter(|n|*n<=level as u64){x.prefs[&x.key]["look"]=json!(n)}
                x.accent=None;x.save(s.live_launch);
            }else{s.experience.note="Save a look in this slot first.".into()}
        })));
    out
}

pub fn floating_controls(p: Palette, s: &State) -> El {
    let x = &s.experience;
    let cur = (x.setting("mini"), x.setting("adaptive"));
    let mut modes = row().w_full().min_w(0.).flex_wrap().center_y().gap(8.)
        .child(label("HUD window", 13., 600., TEXT));
    for (title, mini, adaptive) in [("Full", 0u64, 0u64), ("Compact", 1, 0), ("Auto-compact", 0, 1)] {
        let active = cur == (mini, adaptive);
        modes = modes.child(chip(p, if active { format!("• {title}") } else { title.to_string() })
            .key(format!("hud-window-{title}"))
            .role("button")
            .label(title)
            .focusable(true)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                state.hud_edit_preview(tx);
                state.experience.set("mini", json!(mini), state.live_launch);
                state.experience.set("adaptive", json!(adaptive), state.live_launch);
            }));
    }
    col().w_full().min_w(0.).gap(4.)
        .child(modes)
        .child(label("Full keeps every widget. Compact is the small player. Auto-compact shrinks only while idle and not heating.", 11.5, 400., MUTED).wrap_anywhere())
}
pub fn colors(mut p: Palette, x: &Experience) -> Palette {
    match x.setting("gradient") {
        1 => p.blooms = [0xaa426f, 0x572676, 0x375199],
        2 => p.blooms = [0x126c90, 0x5089ab, 0x38b8b0],
        3 => p.blooms = [0xcb681a, 0x837b24, 0x397058],
        _ => (),
    }
    if matches!(x.setting("gradient"), 1..=3) {
        p.base = crate::mix(p.base, p.blooms[0], 0.24);
        p.bottom = crate::mix(p.bottom, p.blooms[2], 0.34);
    }
    p.atmosphere = x.setting("atmosphere") as u8;
    p
}
pub fn pin(s: &Snapshot, x: &Experience) -> Option<String> {
    let id = x.profile()["pin"].as_str()?;
    let a = s.achievements.iter().find(|a| a.id == id)?;
    Some(format!(
        "Pinned · {} · {:.0}/{:.0}",
        a.name, a.progress, a.goal
    ))
}
#[test]
fn earned_styles_and_saved_gradient() {
    let mut x = Experience::default();
    let p = crate::THEMES[0];
    x.set("gradient", json!(2), false);
    x.set("density", json!(3), false);
    assert_ne!(colors(p, &x).blooms, p.blooms);
    assert_eq!(colors(p, &x).glass, p.glass);
    assert_eq!([0, 1, 3, 6, 10].map(rank), [0, 1, 2, 3, 4]);
    x.set("look", json!(1), false);
    assert_eq!(hud(p, &Default::default(), Some(&x)).primary, p.primary);
    // Unlocked cosmetic looks may change accents and glow, never the
    // user's clear or custom neutral transparency.
    x.prefs["default"]["unlocks"] = json!(["look-1"]);
    for tint in [0, 15, 60] {
        let source = Palette { glass: p.glass.with_value(1, tint), ..p };
        let themed = hud(source, &Default::default(), Some(&x));
        assert_ne!(themed.primary, source.primary);
        assert_eq!(themed.glass.value(1), tint);
    }
    x.set("humor", json!(1), false);
    x.set("length", json!(1), false);
    assert_eq!(
        x.reply("Battery: 75%.".into()),
        "75%."
    );
    x.set("length", json!(2), false);
    assert_eq!(x.reply("Opened settings.".into()), "Opened settings.");
    x.set("order", json!([2, 0, 3, 1]), false);
    assert_eq!(order(&x), vec![2, 0, 3, 1, 4, 5]);
    x.set("order", json!([0, 0, 1, 2]), false);
    assert_eq!(order(&x), vec![0, 1, 2, 3, 4, 5]);
}
pub fn order(x: &Experience) -> Vec<usize> {
    let count=crate::layout_editor::MODULES.len();
    let mut ids:Vec<_>=x.layout_value("order").as_array().into_iter().flatten()
        .filter_map(|v|v.as_u64().and_then(|n|usize::try_from(n).ok())).collect();
    if ids.len()==4 {ids.extend(4..count);}
    if ids.len()==count && (0..count).all(|i|ids.contains(&i)){ids}else{(0..count).collect()}
}
