use crate::{
    MUTED, Palette, State,
    experience::{Experience, chip, choice},
    label,
};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, Tx, col, row};
use serde_json::json;

const LOOKS: [(&str, u32, u32, u32); 5] = [
    ("Standard", 0, 0, 0),
    ("Cyberpunk", 0xff4cb8, 0x35f7ff, 0x170c27),
    ("Minimal", 0xf2f4fa, 0xb3bac4, 0x141517),
    ("Hologram", 0x6bfff2, 0xc999ff, 0x062638),
    ("Retro", 0xffc670, 0xf77654, 0x321826),
];
pub fn rank(n: usize) -> usize {
    [1, 3, 6, 10].into_iter().filter(|v| n >= *v).count()
}
pub fn hud(mut p: Palette, s: &Snapshot, x: Option<&Experience>) -> Palette {
    let i = x.map_or(0, |v| v.setting("look") as usize);
    if i > 0 && i <= rank(s.achievements.iter().filter(|a| a.unlocked).count()) {
        let (_, fg, alt, bg) = LOOKS[i];
        p.primary = fg;
        p.secondary = alt;
        p.tint = fg;
        p.base = bg;
        p.bottom = bg;
    }
    p
}
pub fn presets(p: Palette, x: &Experience, s: &Snapshot) -> El {
    let level = rank(s.achievements.iter().filter(|a| a.unlocked).count());
    let mut out = col().w_full().gap(6.).child(
        label(
            format!(
                "PRESTIGE {} · HUD collection · unlock at 1, 3, 6 and 10 achievements",
                level
            ),
            11.,
            600.,
            MUTED,
        )
        .wrap(),
    );
    let mut looks = row().gap(4.);
    for (i, (name, _, _, _)) in LOOKS.iter().enumerate() {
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
            .disabled(i > level)
            .on_press(move |s: &mut State| {
                if i <= rank(
                    s.bridge
                        .snapshot()
                        .achievements
                        .iter()
                        .filter(|a| a.unlocked)
                        .count(),
                ) {
                    s.experience.set("look", json!(i), s.live_launch)
                }
            }),
        );
    }
    out=out.child(looks).child(row().gap(6.).child(choice(p,x,"gradient","Gradient",&["Theme","Dusk","Glacier","Citrus"])).child(choice(p,x,"density","Tint",&["Theme","Clear","Soft","Deep"])))
        .child(row().gap(6.).child(choice(p,x,"preset","Preset",&["A","B","C"]))
        .child(chip(p,"Save look").on_press(|s:&mut State|{
            let x=&mut s.experience;let slot=format!("saved{}",x.setting("preset"));
            let value=json!({"theme":s.theme,"gradient":x.setting("gradient"),"density":x.setting("density"),"accent":x.profile()["accent"],"look":x.setting("look")});
            x.set(&slot,value,s.live_launch)
        })).child(chip(p,"Apply look").on_press(|s:&mut State|{
            let slot=format!("saved{}",s.experience.setting("preset"));
            let v=s.experience.profile()[slot].clone();
            if let Some(i)=v["theme"].as_u64().filter(|n|(*n as usize)<crate::THEMES.len()){
                s.select_theme(i as usize);
                let level=rank(s.bridge.snapshot().achievements.iter().filter(|a|a.unlocked).count());
                let x=&mut s.experience;
                for k in ["gradient","density","accent"]{x.prefs[&x.key][k]=v[k].clone()}
                if let Some(n)=v["look"].as_u64().filter(|n|*n<=level as u64){x.prefs[&x.key]["look"]=json!(n)}
                x.accent=None;x.save(s.live_launch);
            }else{s.experience.note="Save a look in this slot first.".into()}
        })));
    out.child(
        row()
            .gap(6.)
            .child(
                chip(
                    p,
                    format!(
                        "Floating HUD · {}",
                        if x.setting("mini") == 1 {
                            "Mini-player"
                        } else {
                            "Default"
                        }
                    ),
                )
                .on_press(|s: &mut State, tx: &mut Tx| {
                    let next = (s.experience.setting("mini") + 1) % 2;
                    s.experience.set("mini", json!(next), s.live_launch);
                    if next == 1 && !s.hud_lifecycle.wants_open() {
                        s.toggle_hud(tx);
                    }
                }),
            )
            .child(
                chip(p, "Toggle floating window")
                    .on_press(|s: &mut State, tx: &mut Tx| s.toggle_hud(tx)),
            ),
    )
}
pub fn colors(mut p: Palette, x: &Experience) -> Palette {
    match x.setting("gradient") {
        1 => p.blooms = [0xaa426f, 0x572676, 0x375199],
        2 => p.blooms = [0x126c90, 0x5089ab, 0x38b8b0],
        3 => p.blooms = [0xcb681a, 0x837b24, 0x397058],
        _ => (),
    }
    if let n @ 1..=3 = x.setting("density") {
        p.glass.0[1] = n as u8 - 1
    }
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
    assert_eq!(colors(p, &x).glass.0[1], 2);
    assert_eq!([0, 1, 3, 6, 10].map(rank), [0, 1, 2, 3, 4]);
    x.set("look", json!(1), false);
    assert_eq!(hud(p, &Default::default(), Some(&x)).primary, p.primary);
    x.set("humor", json!(1), false);
    x.set("length", json!(1), false);
    assert_eq!(
        x.reply("Battery: 75%.".into()),
        "75%. My crystal ball runs on Bluetooth."
    );
    x.set("order", json!([2, 0, 3, 1]), false);
    assert_eq!(order(&x), vec![2, 0, 3, 1]);
    x.set("order", json!([0, 0, 1, 2]), false);
    assert_eq!(order(&x), vec![0, 1, 2, 3]);
}
pub fn order(x: &Experience) -> Vec<usize> {
    x.profile()["order"]
        .as_array()
        .and_then(|a| {
            let ids = a
                .iter()
                .filter_map(|v| v.as_u64().filter(|n| *n < 4).map(|n| n as usize))
                .collect::<Vec<_>>();
            (ids.len() == 4 && (0..4).all(|i| ids.contains(&i))).then_some(ids)
        })
        .unwrap_or_else(|| vec![0, 1, 2, 3])
}
pub fn deck(p: Palette, x: &Experience) -> El {
    let mut node = col().gap(4.).child(label(
        "DASHBOARD · drag a name vertically to reorder",
        11.,
        600.,
        p.primary,
    ));
    for (i, id) in order(x).into_iter().enumerate() {
        let field = [
            "profiles_size",
            "target_size",
            "battery_size",
            "lights_size",
        ][id];
        node = node.child(
            row()
                .gap(6.)
                .center_y()
                .child(
                    label(
                        ["Profiles", "Target", "Battery", "Lights"][id],
                        12.,
                        600.,
                        p.primary,
                    )
                    .w(135.)
                    .h(28.)
                    .key(format!("move-card-{id}"))
                    .on_drag(
                        move |s: &mut State, d: &mut rune::Drag, _: &mut Tx| {
                            if d.phase == rune::Phase::Up && !d.cancelled() {
                                let mut ids = order(&s.experience);
                                let to = (i as i32 + ((d.y - 14.) / 32.).round() as i32).clamp(0, 3)
                                    as usize;
                                if ids[i] == id {
                                    ids.remove(i);
                                    ids.insert(to, id);
                                    s.experience.set("order", json!(ids), s.live_launch)
                                }
                            }
                        },
                    ),
                )
                .child(choice(
                    p,
                    x,
                    field,
                    "Card",
                    &["Normal", "Roomy", "Large", "Hidden"],
                )),
        );
    }
    node
}
