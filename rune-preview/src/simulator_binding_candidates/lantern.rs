use crate::State;
use crate::lantern_view_model::{self as vm, LanternViewModel};
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use dewpoint_core::codec::Rgb;
use dewpoint_core::lantern::LanternKind;
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{El, ScrollSpec, col, el, row};

const COLORS: [u32; 16] = [
    0xc8f26b, 0x6fe7e0, 0xae9bff, 0xff8dc7, 0xffd36e, 0x5fe6a0, 0x6fa0ff, 0xff6b7d, 0xff9646,
    0xff5cb0, 0xfaf7ff, 0x8cffbe, 0x46c8ff, 0xff4646, 0x785aff, 0xffecaa,
];
fn rgb24(c: Rgb) -> u32 {
    (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
}
fn connected(s: &Snapshot) -> bool {
    vm::connected(s)
}
fn effect_accent(kind: LanternKind, p: Palette) -> u32 {
    match kind {
        LanternKind::Static => 0xfaf7ff,
        LanternKind::Breathing => p.primary,
        LanternKind::Flicker => 0xffd36e,
        LanternKind::Campfire => 0xff9646,
        LanternKind::NightLight => 0xffecaa,
        LanternKind::Rainbow => 0xff8dc7,
        LanternKind::Waterfall => p.secondary,
        LanternKind::Disco => 0xff5cb0,
        LanternKind::Aurora => p.iris,
        LanternKind::Pulse => 0x8cffbe,
        LanternKind::Strobe => 0xeeeeff,
        LanternKind::Fireworks => 0xff6b7d,
        LanternKind::Meteor => 0x785aff,
        LanternKind::Tide => 0x46c8ff,
        LanternKind::Glitter => 0xffd36e,
    }
}
fn palette_colors(s: &Snapshot, m: &LanternViewModel) -> Vec<u32> {
    m.params()
        .palette
        .as_deref()
        .and_then(|id| vm::palettes(s).iter().find(|p| p.id == id))
        .map(|p| {
            p.colors
                .iter()
                .filter_map(|hex| {
                    u32::from_str_radix(hex.trim_start_matches('#'), 16)
                        .ok()
                        .filter(|v| *v <= 0xffffff)
                })
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![rgb24(m.color())])
}
fn action(title: &str) -> El {
    el().h(34.0)
        .px(11.0)
        .radius(9.0)
        .center()
        .fill(ca(TEXT, 0.035))
        .border(1.0, ca(TEXT, 0.11))
        .child(label(title, 12.0, 600.0, DIM))
}

#[derive(Clone, Copy)]
enum LightingAction {
    Start,
    Stop,
    Color,
    Params,
    Stealth,
    Brightness,
}
fn simulator_action(
    p: Palette,
    title: &str,
    key: &str,
    which: LightingAction,
    enabled: bool,
) -> El {
    if !enabled {
        return action(title);
    }
    el().key(key.to_string())
        .h(34.0)
        .px(11.0)
        .radius(9.0)
        .center()
        .fill(ca(p.primary, 0.12))
        .border(1.0, ca(p.primary, 0.46))
        .hover(ca(p.primary, 0.22))
        .role("button")
        .label(title)
        .focusable(true)
        .on_press(move |s: &mut State| {
            if !s.can_simulator_device_control() {
                return;
            }
            let snap = s.bridge.snapshot();
            let request = match which {
                LightingAction::Start => s.lantern_model.request_start(&snap),
                LightingAction::Stop => LanternViewModel::request_stop(&snap),
                LightingAction::Color => s.lantern_model.request_select(&snap),
                LightingAction::Params => s.lantern_model.request_params(&snap),
                LightingAction::Stealth => LanternViewModel::request_stealth(
                    &snap,
                    !(snap.led.stealth || snap.device.as_ref().is_some_and(|d| d.stealth)),
                ),
                LightingAction::Brightness => s.lantern_model.request_brightness(&snap),
            };
            match request {
                Ok(op) => s.request_simulator_lighting(op),
                Err(e) => {
                    s.action_note = Some(format!("Simulator lighting action unavailable: {e:?}"))
                }
            }
        })
        .child(label(title, 12.0, 600.0, TEXT))
}
fn show_action(p: Palette, id: &str, stop: bool, enabled: bool) -> El {
    let title = if stop {
        "Stop simulator show"
    } else {
        "Run simulator show"
    };
    if !enabled {
        return action(title);
    }
    let id = id.to_owned();
    el().key(format!(
        "lantern-show-{}-{id}",
        if stop { "stop" } else { "run" }
    ))
    .h(30.0)
    .px(8.0)
    .radius(8.0)
    .center()
    .fill(ca(p.secondary, 0.12))
    .border(1.0, ca(p.secondary, 0.4))
    .role("button")
    .label(title)
    .focusable(true)
    .hover(ca(p.secondary, 0.20))
    .on_press(move |s: &mut State| {
        if !s.can_simulator_device_control() {
            return;
        }
        let snap = s.bridge.snapshot();
        let req = if stop {
            LanternViewModel::request_stop_show(&snap)
        } else {
            LanternViewModel::request_run_show(&snap, &id)
        };
        match req {
            Ok(op) => s.request_simulator_lighting(op),
            Err(e) => s.action_note = Some(format!("Simulator show action unavailable: {e:?}")),
        }
    })
    .child(label(title, 11.0, 600.0, TEXT))
}
fn section(p: Palette, title: &str, status: impl Into<String>) -> El {
    row()
        .center_y()
        .gap(6.0)
        .child(label(title, 14.0, 650.0, TEXT))
        .child(el().grow(1.0))
        .child(pill(status, p.iris))
}

fn strip(colors: &[u32]) -> El {
    let mut bar = row().h(24.0).w_full().gap(3.0);
    for &v in colors {
        bar = bar.child(el().grow(1.0).h_full().radius(5.0).fill(ca(v, 0.83)));
    }
    bar
}

fn slider(name: &str, val: impl Into<String>, fraction: f32, accent: u32) -> El {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    col()
        .gap(6.0)
        .w_full()
        .child(
            row()
                .center_y()
                .child(label(name, 12.0, 500.0, MUTED))
                .child(el().grow(1.0))
                .child(mono(val, 12.0, accent)),
        )
        .child(
            row()
                .w_full()
                .h(6.0)
                .radius(3.0)
                .fill(ca(TEXT, 0.10))
                .child(
                    el().h_full()
                        .grow(fraction)
                        .radius(3.0)
                        .fill(ca(accent, 0.72)),
                )
                .child(el().grow(1.0 - fraction)),
        )
}
#[derive(Clone, Copy)]
enum Param {
    Speed,
    Intensity,
    Brightness,
}
fn bump(value: &mut dewpoint_core::lantern::LedParams, param: Param, direction: f32) {
    match param {
        Param::Speed => value.speed += direction * 0.25,
        Param::Intensity => value.intensity += direction * 0.05,
        Param::Brightness => value.brightness += direction * 0.05,
    }
}
fn local_step(title: &str, param: Param, direction: f32, p: Palette) -> El {
    el().size(24.0, 24.0)
        .radius(7.0)
        .center()
        .fill(ca(p.tint, 0.06))
        .border(1.0, ca(p.tint, 0.18))
        .role("button")
        .label(format!(
            "{} local {title}",
            if direction < 0.0 {
                "Decrease"
            } else {
                "Increase"
            }
        ))
        .focusable(true)
        .hover(ca(p.primary, 0.16))
        .on_press(move |s: &mut State| {
            let snap = s.bridge.snapshot();
            let mut params = s.lantern_model.params().clone();
            bump(&mut params, param, direction);
            let _ = s.lantern_model.set_params(&snap, params);
        })
        .child(label(
            if direction < 0.0 { "-" } else { "+" },
            13.0,
            650.0,
            TEXT,
        ))
}
fn local_slider(
    title: &str,
    value: String,
    fraction: f32,
    accent: u32,
    param: Param,
    p: Palette,
) -> El {
    col()
        .gap(2.0)
        .w_full()
        .child(slider(title, value, fraction, accent))
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(el().grow(1.0))
                .child(local_step(title, param, -1.0, p))
                .child(local_step(title, param, 1.0, p)),
        )
}
fn palette_picker(p: Palette, snapshot: &Snapshot, m: &LanternViewModel) -> El {
    let mut grid = col().gap(5.0).w_full();
    let mut items = vec![(None, "Base color".to_string())];
    items.extend(
        vm::palettes(snapshot)
            .iter()
            .map(|pal| (Some(pal.id.clone()), pal.name.clone())),
    );
    for pair in items.chunks(2) {
        let mut line = row().gap(5.0).w_full();
        for (id, name) in pair {
            let selected = id.as_deref() == m.params().palette.as_deref();
            let id = id.clone();
            line = line.child(
                el().grow(1.0)
                    .h(28.0)
                    .px(5.0)
                    .radius(7.0)
                    .center()
                    .fill(ca(p.primary, if selected { 0.17 } else { 0.03 }))
                    .border(1.0, ca(p.primary, if selected { 0.68 } else { 0.11 }))
                    .role("button")
                    .label(format!("Preview palette {name}"))
                    .checked(selected)
                    .focusable(true)
                    .hover(ca(p.primary, 0.19))
                    .on_press(move |s: &mut State| {
                        let snapshot = s.bridge.snapshot();
                        let mut params = s.lantern_model.params().clone();
                        params.palette = id.clone();
                        let _ = s.lantern_model.set_params(&snapshot, params);
                    })
                    .child(label(name.as_str(), 11.0, 500.0, TEXT)),
            );
        }
        grid = grid.child(line);
    }
    grid
}
fn orb(color: u32, accent: u32) -> El {
    el().w(180.0)
        .h(180.0)
        .center()
        .radius(90.0)
        .fill(ca(color, 0.05))
        .border(1.0, ca(color, 0.15))
        .child(
            el().size(144.0, 144.0)
                .radius(72.0)
                .center()
                .fill(ca(color, 0.08))
                .border(1.0, ca(color, 0.25))
                .child(
                    el().size(105.0, 105.0)
                        .radius(53.0)
                        .center()
                        .fill(ca(accent, 0.32))
                        .child(el().size(75.0, 75.0).radius(38.0).gradient(
                            crate::c(crate::mix(color, 0xffffff, 0.35)),
                            crate::c(crate::mix(color, 0x000000, 0.35)),
                        )),
                ),
        )
}
fn hero(p: Palette, s: &Snapshot, m: &LanternViewModel, simulator_enabled: bool) -> El {
    let active = vm::active_output(s);
    let stealth = s.led.stealth || s.device.as_ref().is_some_and(|d| d.stealth);
    let verified_demo =
        simulator_enabled && connected(s) && s.device.as_ref().is_some_and(|d| d.is_demo);
    let kind = active.as_ref().and_then(|a| a.kind);
    let (title, description, source, color) = if let Some(a) = active {
        (
            kind.map(|k| k.name()).unwrap_or("Active effect"),
            kind.map(|k| k.description())
                .unwrap_or("Current effect not identified"),
            "OBSERVED ACTIVE",
            rgb24(a.frame_rgb.unwrap_or(a.color)),
        )
    } else {
        let k = m.selected_kind();
        (
            k.name(),
            k.description(),
            "LOCAL PREVIEW",
            rgb24(m.preview(0).rgb),
        )
    };
    let device_state = if connected(s) {
        if s.led.stealth || s.device.as_ref().is_some_and(|d| d.stealth) {
            "Connected / stealth"
        } else {
            "Connected snapshot"
        }
    } else {
        "No Puffco connected"
    };
    let mut info = col()
        .grow(1.0)
        .gap(9.0)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(pill("LIGHTING STUDIO", p.secondary))
                .child(pill(
                    if verified_demo&&active.is_some(){"SIMULATOR ACTIVE"}else{source},
                    if active.is_some() { p.primary } else { p.iris },
                )),
        )
        .child(label(title, 27.0, 700.0, TEXT))
        .child(label(description, 13.0, 400.0, MUTED))
        .child(strip(&if active.is_some() {
            vec![color]
        } else {
            palette_colors(s, m)
        }))
        .child(
            row()
                .gap(7.0)
                .child(simulator_action(p,"Start effect","lantern-simulator-start",LightingAction::Start,verified_demo&&!stealth))
                .child(simulator_action(p,"Stop","lantern-simulator-stop",LightingAction::Stop,verified_demo&&(active.is_some()||s.live.lantern_on)))
                .child(simulator_action(p,if stealth{"Disable stealth"}else{"Enable stealth"},"lantern-simulator-stealth",LightingAction::Stealth,verified_demo)),
        )
        .child(label(device_state, 12.0, 500.0, DIM))
        .child(label(
            if verified_demo {"Temporary simulator only; confirmed state comes from simulator readback."}else{"Preview effects, palette and tuning locally. Physical command buttons remain disabled."},
            11.0,
            400.0,
            DIM,
        ));
    if let Some(a) = active {
        if let Some(id) = a.show_id {
            info = info.child(label(
                format!(
                    "Active show: {}",
                    vm::shows(s)
                        .iter()
                        .find(|show| show.id == id)
                        .map(|show| show.name.as_str())
                        .unwrap_or(id)
                ),
                12.0,
                500.0,
                TEXT,
            ));
            if let Some(progress) = a.show_progress {
                info = info.child(slider(
                    "Show progress",
                    format!("{:.0}%", progress * 100.0),
                    progress as f32,
                    p.secondary,
                ));
            }
        }
        if m.selection_dirty() || m.params_dirty() {
            info = info
                .child(label(
                    format!(
                        "Local draft: {} (not active output)",
                        m.selected_kind().name()
                    ),
                    12.0,
                    500.0,
                    p.iris,
                ))
                .child(strip(&palette_colors(s, m)));
        }
        if !a.message.is_empty() {
            info = info.child(label(a.message, 11.0, 400.0, MUTED));
        }
    }
    panel(p).padding(18.0).gap(12.0).w_full().child(
        row()
            .center_y()
            .gap(18.0)
            .child(orb(
                color,
                effect_accent(kind.unwrap_or(m.selected_kind()), p),
            ))
            .child(info),
    )
}
fn effects(p: Palette, m: &LanternViewModel) -> El {
    let mut grid = col().gap(8.0).w_full();
    for chunk in vm::effects().chunks(3) {
        let mut line = row().w_full().gap(7.0);
        for &kind in chunk {
            let name = kind.name();
            let accent = effect_accent(kind, p);
            let selected = kind == m.selected_kind();
            line = line.child(
                row()
                    .grow(1.0)
                    .h(46.0)
                    .gap(7.0)
                    .px(8.0)
                    .center_y()
                    .radius(9.0)
                    .fill(ca(accent, if selected { 0.22 } else { 0.06 }))
                    .border(1.0, ca(accent, if selected { 0.64 } else { 0.15 }))
                    .key(format!("lantern-effect-{}", kind.id()))
                    .role("button")
                    .label(format!("Preview {}", kind.name()))
                    .checked(selected)
                    .focusable(true)
                    .hover(ca(accent, 0.23))
                    .on_press(move |s: &mut State| {
                        let _ = s.lantern_model.set_effect(kind.id());
                    })
                    .child(tile("*", accent, 23.0))
                    .child(label(name, 11.0, 500.0, TEXT)),
            );
        }
        grid = grid.child(line);
    }
    panel(p)
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(
            p,
            "Effect library",
            format!("{} EFFECTS", vm::effects().len()),
        ))
        .child(
            row()
                .gap(4.0)
                .child(pill("All", p.primary))
                .child(pill("Ambient", DIM))
                .child(pill("Color flow", DIM))
                .child(pill("Dynamic", DIM)),
        )
        .child(grid)
}
fn color_card(p: Palette, m: &LanternViewModel, simulator_enabled: bool) -> El {
    let mut grid = col().gap(8.0).w_full();
    for chunk in COLORS.chunks(8) {
        let mut line = row().gap(7.0).w_full();
        for &v in chunk {
            line = line.child(
                el().grow(1.0)
                    .h(25.0)
                    .radius(9.0)
                    .fill(ca(v, 0.85))
                    .border(
                        if v == rgb24(m.color()) { 2.0 } else { 1.0 },
                        ca(TEXT, if v == rgb24(m.color()) { 0.95 } else { 0.25 }),
                    )
                    .role("button")
                    .label(format!("Local preview color #{v:06X}"))
                    .focusable(true)
                    .hover(ca(v, 0.98))
                    .on_press(move |s: &mut State| {
                        s.lantern_model.set_color(Rgb::steady(
                            (v >> 16) as u8,
                            (v >> 8) as u8,
                            v as u8,
                        ));
                    }),
            );
        }
        grid = grid.child(line);
    }
    panel(p)
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(p, "Color studio", "SWATCHES"))
        .child(strip(&[
            0xff4646, 0xffd36e, 0x8cffbe, 0x46c8ff, 0x785aff, 0xff5cb0, 0xff4646,
        ]))
        .child(grid)
        .child(
            row()
                .center_y()
                .gap(10.0)
                .child(
                    el().size(28.0, 28.0)
                        .radius(14.0)
                        .fill(crate::c(rgb24(m.color()))),
                )
                .child(mono(m.hex_text(), 13.0, TEXT))
                .child(el().grow(1.0))
                .child(simulator_action(
                    p,
                    "Apply color",
                    "lantern-simulator-color",
                    LightingAction::Color,
                    simulator_enabled,
                )),
        )
}
fn scene_card(p: Palette, s: &Snapshot) -> El {
    let mut list = col().gap(7.0).w_full();
    for category in vm::categories() {
        let scenes: Vec<_> = vm::scenes(s)
            .iter()
            .filter(|scene| scene.category == *category)
            .collect();
        if scenes.is_empty() {
            continue;
        }
        list = list.child(label(*category, 11.0, 650.0, DIM));
        for pair in scenes.chunks(2) {
            let mut line = row().w_full().gap(7.0);
            for scene in pair {
                let color = rgb24(scene.color);
                let id = scene.id.clone();
                line = line.child(
                    row()
                        .grow(1.0)
                        .h(42.0)
                        .px(8.0)
                        .radius(9.0)
                        .gap(6.0)
                        .center_y()
                        .fill(ca(color, 0.07))
                        .border(1.0, ca(color, 0.15))
                        .role("button")
                        .label(format!("Preview scene {}", scene.name))
                        .focusable(true)
                        .hover(ca(color, 0.18))
                        .on_press(move |s: &mut State| {
                            let snapshot = s.bridge.snapshot();
                            let _ = s.lantern_model.load_scene(&snapshot, &id);
                        })
                        .child(tile("*", color, 23.0))
                        .child(label(scene.name.as_str(), 11.0, 500.0, TEXT)),
                );
            }
            list = list.child(line);
        }
    }
    if vm::scenes(s).is_empty() {
        list = list.child(label("No scenes available", 12.0, 400.0, DIM));
    }
    panel(p)
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(
            p,
            "Lighting scenes",
            format!("{} SCENES", vm::scenes(s).len()),
        ))
        .child(list)
}
fn tuning(p: Palette, s: &Snapshot, m: &LanternViewModel, simulator_enabled: bool) -> El {
    let v = m.params();
    let palette = v
        .palette
        .as_deref()
        .and_then(|id| vm::palettes(s).iter().find(|p| p.id == id))
        .map(|v| v.name.as_str())
        .unwrap_or("Base color");
    let mut body = panel(p)
        .padding(14.0)
        .gap(12.0)
        .w_full()
        .child(section(
            p,
            "Effect tuning",
            if m.params_dirty() {
                "UNSAVED DRAFT"
            } else {
                "SAVED PREFERENCES"
            },
        ))
        .child(label("Palette", 12.0, 500.0, MUTED))
        .child(strip(&palette_colors(s, m)))
        .child(label(palette, 12.0, 500.0, TEXT))
        .child(palette_picker(p, s, m))
        .child(local_slider(
            "Speed",
            format!("{:.2}x", v.speed),
            (v.speed - 0.25) / 2.75,
            p.primary,
            Param::Speed,
            p,
        ))
        .child(local_slider(
            "Intensity",
            format!("{:.0}%", v.intensity * 100.0),
            v.intensity,
            p.secondary,
            Param::Intensity,
            p,
        ))
        .child(local_slider(
            "Effect brightness",
            format!("{:.0}%", v.brightness * 100.0),
            (v.brightness - 0.2) / 0.8,
            p.iris,
            Param::Brightness,
            p,
        ))
        .child(simulator_action(
            p,
            "Apply tuning",
            "lantern-simulator-tuning",
            LightingAction::Params,
            simulator_enabled,
        ))
        .child(
            el().h(30.0)
                .radius(8.0)
                .center()
                .fill(ca(p.tint, 0.05))
                .role("button")
                .label("Revert local effect and tuning")
                .focusable(true)
                .on_press(|s: &mut State| s.lantern_model.revert_effect())
                .child(label("Revert local draft", 12.0, 600.0, TEXT)),
        );
    if let Some(caps) = LanternViewModel::actual_capabilities(s) {
        body = body
            .child(label(
                format!("Device brightness channels: {}", caps.brightness_channels),
                11.0,
                500.0,
                DIM,
            ))
            .child(slider(
                "Device brightness",
                format!("{}", m.brightness()),
                m.brightness() as f32 / 255.0,
                p.secondary,
            ));
    } else {
        body = body.child(label("Device brightness unavailable", 11.0, 400.0, DIM));
    }
    body
}
fn shows(p: Palette, s: &Snapshot, m: &LanternViewModel, simulator_enabled: bool) -> El {
    let mut list = col().gap(8.0).w_full();
    for show in vm::shows(s) {
        let current = vm::active_output(s).and_then(|a| a.show_id) == Some(show.id.as_str());
        let total: f64 = show.steps.iter().map(|step| step.hold_s).sum();
        list = list.child(
            col()
                .radius(9.0)
                .padding(8.0)
                .gap(4.0)
                .fill(ca(TEXT, 0.035))
                .child(
                    row()
                        .center_y()
                        .gap(7.0)
                        .child(label(show.name.as_str(), 12.0, 600.0, TEXT))
                        .child(el().grow(1.0))
                        .child(pill(
                            if current {
                                "ACTIVE"
                            } else if show.builtin {
                                "BUILT-IN"
                            } else {
                                "CUSTOM"
                            },
                            if current { p.primary } else { p.iris },
                        )),
                )
                .child(label(
                    format!(
                        "{} steps / {:.1} s{}",
                        show.steps.len(),
                        total,
                        if show.loop_forever { " / loops" } else { "" }
                    ),
                    11.0,
                    400.0,
                    MUTED,
                ))
                .child(show_action(p, &show.id, current, simulator_enabled)),
        );
    }
    if vm::shows(s).is_empty() {
        list = list.child(label("No saved shows", 12.0, 400.0, DIM));
    }
    let mut body = panel(p)
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(
            p,
            "Light shows",
            format!("{} SAVED", vm::shows(s).len()),
        ))
        .child(list);
    if let Some(draft) = m.show() {
        let mut steps =
            col()
                .gap(6.0)
                .child(label(format!("Draft: {}", draft.name), 12.0, 600.0, TEXT));
        for (index, step) in draft.steps.iter().enumerate() {
            steps = steps.child(
                row()
                    .gap(7.0)
                    .center_y()
                    .child(tile(&(index + 1).to_string(), p.primary, 26.0))
                    .child(label(step.effect.name(), 12.0, 500.0, TEXT))
                    .child(el().grow(1.0))
                    .child(mono(format!("{:.1} s", step.hold_s), 12.0, MUTED)),
            );
        }
        body = body.child(steps);
    }
    body.child(action("New light show"))
}
fn schedule(p: Palette, s: &Snapshot, m: &LanternViewModel) -> El {
    let staged = m.schedule();
    let state = if m.schedule_dirty() {
        "UNSAVED DRAFT"
    } else if staged.enabled {
        "ENABLED"
    } else {
        "DISABLED"
    };
    panel(p)
        .padding(14.0)
        .gap(8.0)
        .w_full()
        .child(section(p, "Automation", state))
        .child(label(
            format!("{} to {} local time", staged.start_hm, staged.end_hm),
            13.0,
            500.0,
            TEXT,
        ))
        .child(label(
            format!("Effect: {}", staged.kind.name()),
            12.0,
            400.0,
            MUTED,
        ))
        .child(label(
            if s.led.auto_session_led {
                "Session lighting preference: on"
            } else {
                "Session lighting preference: off"
            },
            11.0,
            400.0,
            DIM,
        ))
        .child(label(
            "Schedule preference is not an assertion of current output.",
            11.0,
            400.0,
            DIM,
        ))
        .child(action("Edit schedule"))
}
pub fn view(p: Palette, snap: &Snapshot, model: &LanternViewModel, simulator_enabled: bool) -> El {
    let simulator_enabled =
        simulator_enabled && connected(snap) && snap.device.as_ref().is_some_and(|d| d.is_demo);
    col()
        .key("lantern-page")
        .grow(1.0)
        .w_full()
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(hero(p, snap, model, simulator_enabled))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(
                    col()
                        .grow(1.6)
                        .gap(12.0)
                        .child(scene_card(p, snap))
                        .child(effects(p, model))
                        .child(color_card(p, model, simulator_enabled)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .gap(12.0)
                        .child(tuning(p, snap, model, simulator_enabled))
                        .child(shows(p, snap, model, simulator_enabled))
                        .child(schedule(p, snap, model)),
                ),
        )
}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    use rune::Runtime;
    #[test]
    fn lantern_pointer_effect_choice_changes_only_preview() {
        let snap = Snapshot::default();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(3);
        // Tall headless viewport covers the scene catalogue and effect library
        // without relying on scroll-wheel layout timing.
        let mut rt = Runtime::new(
            state,
            crate::view,
            (1440.0, 2400.0),
            rune::Env::new(true, 1.0),
        );
        rt.frame(0.0);
        let (x, y) = rt.find("lantern-effect-aurora").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.lantern_model.selected_kind(), LanternKind::Aurora);
        assert!(rt.state.lantern_model.selection_dirty());
        assert!(vm::active_output(&rt.state.bridge.snapshot()).is_none());
        assert_eq!(*rt.state.bridge.snapshot(), snap);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
    }
    #[test]
    fn simulator_lantern_pointer_start_and_stop_observed_output() {
        use crate::{
            core_bridge::ActionOutcome,
            engine_session::{DisconnectReceipt, EngineSession},
        };
        use dewpoint_core::fields::Family;
        use std::time::{Duration, Instant};
        fn click(rt: &mut Runtime<State>, key: &str) {
            rt.frame(0.0);
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        fn wait(rt: &mut Runtime<State>, f: impl Fn(&State) -> bool) {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                rt.update(|s, _| {
                    s.refresh();
                });
                rt.frame(0.0);
                if f(&rt.state) {
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "simulator lantern receipt timeout: {:?}",
                    rt.state.action_note
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let mut rt = Runtime::new(
            state,
            crate::view,
            (1440.0, 2400.0),
            rune::Env::new(true, 1.0),
        );
        rt.update(|s, _| s.request_connect_simulator(Family::Peak));
        wait(&mut rt, |s| s.can_simulator_device_control());
        rt.update(|s, _| s.page(3));
        rt.frame(0.0);
        assert!(rt.state.bridge.snapshot().device.as_ref().unwrap().is_demo);
        assert!(vm::active_output(&rt.state.bridge.snapshot()).is_none());
        click(&mut rt, "lantern-effect-aurora");
        assert!(vm::active_output(&rt.state.bridge.snapshot()).is_none());
        click(&mut rt, "lantern-simulator-start");
        wait(&mut rt, |s| {
            s.bridge.pending_count() == 0
                && vm::active_output(&s.bridge.snapshot())
                    .is_some_and(|a| a.kind == Some(LanternKind::Aurora))
        });
        assert!(matches!(
            rt.state.last_action.as_ref().unwrap().outcome,
            Ok(ActionOutcome::EngineAccepted)
        ));
        click(&mut rt, "lantern-simulator-stop");
        wait(&mut rt, |s| {
            s.bridge.pending_count() == 0 && vm::active_output(&s.bridge.snapshot()).is_none()
        });
        assert!(matches!(
            rt.state.last_action.as_ref().unwrap().outcome,
            Ok(ActionOutcome::EngineAccepted)
        ));
        assert!(!rt.state.bridge.snapshot().live.heating);
        drop(rt);
        let report = owner.shutdown(Duration::from_secs(3)).unwrap();
        assert!(matches!(
            report.disconnect,
            DisconnectReceipt::EngineAccepted {
                snapshot_status: ConnStatus::Disconnected,
                ..
            }
        ));
    }
}
