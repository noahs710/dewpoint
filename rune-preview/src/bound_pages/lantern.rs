use crate::bound_pages::PageFeedback;
use crate::lantern_view_model::{self as vm, LanternViewModel};
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use crate::{
    State, live_control_state_candidate::LightingIntent, live_device_control_candidate::ControlKey,
};
use dewpoint_core::codec::Rgb;
use dewpoint_core::lantern::LanternKind;
use dewpoint_core::snapshot::Snapshot;
#[cfg(test)]
use dewpoint_core::snapshot::ConnStatus;
use dewpoint_core::{
    led_show::{LedShow, LedStep},
    store::LedSchedule,
};
use rune::{El, ScrollSpec, TextStyle, col, el, row};
#[path = "receipt.rs"]
mod receipt;
#[path = "led_show_editor.rs"]
mod steps;
#[path = "studio.rs"]
mod studio;
pub use studio::StudioEditor;
use studio::{Field, Intent};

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
    live_key: Option<&ControlKey>,
) -> El {
    let live_key = live_key.cloned();
    if !enabled {
        return action(title)
            .key(key.to_string())
            .role("button")
            .label(title)
            .aria_disabled(true)
            .disabled(true);
    }
    let prominent = matches!(which, LightingAction::Start | LightingAction::Stop);
    let accent = if matches!(which, LightingAction::Stop) { 0xff776f } else { p.primary };
    el().key(key.to_string())
        .h(36.)
        .px(12.)
        .radius(9.)
        .center()
        .fill(ca(if prominent { accent } else { TEXT }, if prominent { 0.23 } else { 0.055 }))
        .border(1., ca(if prominent { accent } else { TEXT }, if prominent { 0.48 } else { 0.10 }))
        .with_feedback(accent, true)
        .role("button")
        .label(title)
        .focusable(true)
        .on_press(move |s: &mut State| {
            let snap = s.bridge.snapshot();
            if let Some(expected) = &live_key {
                let intent = match which {
                    LightingAction::Start => LightingIntent::Start,
                    LightingAction::Stop => LightingIntent::Stop,
                    LightingAction::Color => LightingIntent::Select,
                    LightingAction::Params => LightingIntent::Params,
                    LightingAction::Stealth => LightingIntent::Stealth(
                        !(snap.led.stealth || snap.device.as_ref().is_some_and(|d| d.stealth)),
                    ),
                    LightingAction::Brightness => LightingIntent::Brightness,
                };
                s.request_live_lighting(expected, intent);
                return;
            }
            if !s.can_simulator_device_control() {
                return;
            }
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
fn show_action(
    p: Palette,
    id: &str,
    stop: bool,
    enabled: bool,
    live_key: Option<&ControlKey>,
) -> El {
    let live_key = live_key.cloned();
    let title = match (live_key.is_some(), stop) {
        (true, true) => "Stop Show",
        (true, false) => "Run Show",
        (false, true) => "Stop Simulator Show",
        (false, false) => "Run Simulator Show",
    };
    if !enabled {
        return el().key(format!(
            "lantern-show-{}-{id}",
            if stop { "stop" } else { "run" }
        ))
        .w_full()
        .h(32.0)
        .px(10.0)
        .radius(9.0)
        .center()
        .fill(ca(TEXT, 0.035))
        .border(1.0, ca(TEXT, 0.10))
        .role("button")
        .label(title)
        .aria_disabled(true)
        .disabled(true)
        .child(label(title, 11.5, 600.0, DIM));
    }
    let id = id.to_owned();
    el().key(format!(
        "lantern-show-{}-{id}",
        if stop { "stop" } else { "run" }
    ))
    .w_full()
    .h(32.0)
    .px(10.0)
    .radius(9.0)
    .center()
    .fill(ca(p.secondary, 0.14))
    .border(1.0, ca(p.secondary, 0.42))
    .role("button")
    .label(title)
    .focusable(true)
    .with_feedback(p.secondary, true)
    .on_press(move |s: &mut State| {
        let snap = s.bridge.snapshot();
        if let Some(expected) = &live_key {
            let intent = if stop {
                LightingIntent::StopShow
            } else {
                LightingIntent::RunShow(id.clone())
            };
            s.request_live_lighting(expected, intent);
            return;
        }
        if !s.can_simulator_device_control() {
            return;
        }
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
    .child(label(title, 11.5, 600.0, TEXT))
}
fn section(_p: Palette, title: &str, status: impl Into<String>) -> El {
    row().w_full().min_w(0.).flex_wrap()
        .center_y().gap(8.)
        .child(label(title, 17., 650., TEXT).wrap())
        .child(el().grow(1.))
        .child(pill(status, MUTED))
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
                .child(label(name, 13., 500., TEXT).wrap())
                .child(el().grow(1.0))
                .child(mono(val, 13., TEXT)),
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
    el().size(30., 30.)
        .radius(8.)
        .center()
        .fill(ca(TEXT, 0.055))
        .border(1., ca(TEXT, 0.10))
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
        .with_feedback(p.primary, true)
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
                    .with_feedback(p.primary, true)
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
fn hero(
    p: Palette,
    s: &Snapshot,
    m: &LanternViewModel,
    simulator_enabled: bool,
    live_key: Option<&ControlKey>,
    pending: Option<crate::core_bridge::PendingDevice>,
    width: f32,
) -> El {
    let active = vm::active_output(s);
    let stealth = s.led.stealth || s.device.as_ref().is_some_and(|d| d.stealth);
    let verified_demo =
        simulator_enabled && connected(s) && s.device.as_ref().is_some_and(|d| d.is_demo);
    let verified_live = live_key.is_some_and(|k| k.physical())
        && connected(s)
        && s.device.as_ref().is_some_and(|d| !d.is_demo);
    let verified_device = verified_demo || verified_live;
    let kind = active.as_ref().and_then(|a| a.kind);
    let (title, description, source, color) = if let Some(a) = active {
        (
            kind.map(|k| k.name()).unwrap_or("Active effect"),
            kind.map(|k| k.description())
                .unwrap_or("Current effect not identified"),
            "Observed Active",
            rgb24(a.frame_rgb.unwrap_or(a.color)),
        )
    } else {
        let k = m.selected_kind();
        (
            k.name(),
            k.description(),
            "Local Preview",
            rgb24(m.preview(0).rgb),
        )
    };
    let device_state = if connected(s) {
        if s.led.stealth || s.device.as_ref().is_some_and(|d| d.stealth) {
            "Connected / stealth"
        } else {
            "Puffco connected"
        }
    } else if s.carta.as_ref().is_some_and(|c| c.connected) {
        "CARTA · local preview only"
    } else {
        "No device connected"
    };
    let lighting_pending = pending.filter(|action| matches!(action,
        crate::core_bridge::PendingDevice::MoodStart | crate::core_bridge::PendingDevice::MoodStop |
        crate::core_bridge::PendingDevice::MoodColor | crate::core_bridge::PendingDevice::MoodParams |
        crate::core_bridge::PendingDevice::Brightness | crate::core_bridge::PendingDevice::Stealth |
        crate::core_bridge::PendingDevice::ShowStart | crate::core_bridge::PendingDevice::ShowStop));
    let mut info = col().key("lantern-preview-summary")
        .min_w(0.)
        .gap(9.0)
        .child(
            row()
                .center_y()
                .flex_wrap()
                .gap(8.0)
                .child(pill(
                    if verified_demo&&active.is_some(){"Simulator Active"}else{source},
                    if active.is_some() { p.primary } else { p.iris },
                )),
        )
        .child(label(title, 24., 650., TEXT).min_w(0.0).wrap())
        .child(label(description, 13.0, 400.0, MUTED).min_w(0.0).wrap())
        .child(strip(&if active.is_some() {
            vec![color]
        } else {
            palette_colors(s, m)
        }))
        .child(if verified_device || lighting_pending.is_some() {
            row()
                .flex_wrap()
                .gap(7.0)
                .child(simulator_action(p,"Start Effect","lantern-simulator-start",LightingAction::Start,verified_device&&!stealth,live_key))
                .child(simulator_action(p,"Stop","lantern-simulator-stop",LightingAction::Stop,verified_device&&(active.is_some()||s.live.lantern_on),live_key))
                .child(toggle_state(simulator_action(p,if stealth{"Disable Stealth"}else{"Enable Stealth"},"lantern-simulator-stealth",LightingAction::Stealth,verified_device,live_key),p,stealth&&connected(s)))
        } else {el().h(0.)})
        .child(label(device_state, 12.0, 500.0, DIM).min_w(0.0).wrap())
        .child(if let Some(action) = lighting_pending {
            label(format!("{}… waiting for device response", action.caption()), 12.0, 650.0, p.secondary).min_w(0.0).wrap()
        } else { el().h(0.0) })
        .child(label(
            if verified_live {"Live color follows the device."}else if verified_demo {"Changes apply to the simulator only."}else if s.carta.as_ref().is_some_and(|c|c.connected){"CARTA lighting is preview-only here."}else{"Connect a Puffco device to apply a lighting effect."},
            11.0,
            400.0,
            DIM,
        ).min_w(0.0).wrap());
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
            info = info.child(label(a.message, 11.0, 400.0, MUTED).min_w(0.0).wrap());
        }
    }
    let effect=kind.unwrap_or(m.selected_kind());
    let orb_el=crate::optics::lamp(color,effect_accent(effect,p),!stealth && effect != LanternKind::Static);
    let content = if width < 556.0 {
        col()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(row().w_full().justify_center().child(orb_el))
            .child(info.w_full().min_w(0.0))
    } else {
        row()
            .center_y()
            .gap(18.0)
            .child(orb_el)
            .child(info.grow(1.0).min_w(0.0))
    };
    panel(p)
        .padding(18.0)
        .gap(12.0)
        .w_full()
        .child(content)
}
fn effect_columns(width: f32) -> usize {
    if width >= 570. { 3 } else if width >= 370. { 2 } else { 1 }
}
fn effects(p: Palette, m: &LanternViewModel, width: f32) -> El {
    let columns = effect_columns(width);
    let mut grid = col().key("lantern-effects-grid").gap(6.).w_full().min_w(0.);
    for chunk in vm::effects().chunks(columns) {
        let mut line = row().w_full().min_w(0.).gap(6.);
        for &kind in chunk {
            let name = kind.name();
            let accent = effect_accent(kind, p);
            let selected = kind == m.selected_kind();
            line = line.child(
                row()
                    .grow(1.).min_w(0.)
                    .min_h(46.)
                    .gap(8.).px(9.).center_y().radius(9.)
                    .fill(ca(if selected { p.primary } else { TEXT }, if selected { 0.16 } else { 0.035 }))
                    .border(1., ca(if selected { p.primary } else { TEXT }, if selected { 0.48 } else { 0.08 }))
                    .key(format!("lantern-effect-{}", kind.id()))
                    .role("button")
                    .label(format!("Preview {}", kind.name()))
                    .checked(selected)
                    .focusable(true)
                    .with_feedback(accent, true)
                    .on_press(move |s: &mut State| {
                        let _ = s.lantern_model.set_effect(kind.id());
                    })
                    .child(el().size(17.,17.).radius(8.5).fill(ca(accent,0.9)).a11y_hidden())
                    .child(col().grow(1.).min_w(0.).gap(1.)
                        .child(label(name, 13., 550., TEXT).wrap())
                        .child(if selected { label("Selected", 11., 500., MUTED) } else { el().h(0.) })),
            );
        }
        for _ in chunk.len()..columns { line=line.child(el().grow(1.).min_w(0.)); }
        grid = grid.child(line);
    }
    panel(p).key("lantern-effect-library")
        .padding(16.).gap(10.).w_full().min_w(0.)
        .child(section(p, "Effect Library", format!("{} Effects", vm::effects().len())))
        .child(label("Choose an effect to preview. Apply it to a verified device with the controls above.",12.,400.,MUTED).wrap())
        .child(grid)
}
fn color_card(
    p: Palette,
    m: &LanternViewModel,
    simulator_enabled: bool,
    live_key: Option<&ControlKey>,
    width: f32,
) -> El {
    let columns = if width >= 420. { 8 } else { 4 };
    let mut grid = col().gap(8.).w_full().min_w(0.);
    for chunk in COLORS.chunks(columns) {
        let mut line = row().gap(7.0).w_full();
        for &v in chunk {
            line = line.child(
                el().grow(1.0)
                    .h(34.)
                    .radius(8.)
                    .key(format!("lantern-color-{v:06X}"))
                    .fill(ca(v, 0.85))
                    .border(
                        if v == rgb24(m.color()) { 2.0 } else { 1.0 },
                        ca(TEXT, if v == rgb24(m.color()) { 0.95 } else { 0.25 }),
                    )
                    .role("button")
                    .label(format!("Local preview color #{v:06X}"))
                    .focusable(true)
                    .checked(v == rgb24(m.color()))
                    .with_feedback(0xffffff, true)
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
        .child(section(p, "Color", "Local preview"))
        .child(label("Choose a color, then apply it to a verified device.",12.,400.,MUTED).wrap())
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
                    "Apply Color",
                    "lantern-simulator-color",
                    LightingAction::Color,
                    simulator_enabled || live_key.is_some(),
                    live_key,
                )),
        )
}
fn scene_card(p: Palette, s: &Snapshot, width: f32) -> El {
    let columns = if width >= 400. { 2 } else { 1 };
    let mut list = col().gap(7.).w_full().min_w(0.);
    for category in vm::categories() {
        let scenes: Vec<_> = vm::scenes(s)
            .iter()
            .filter(|scene| scene.category == *category)
            .collect();
        if scenes.is_empty() {
            continue;
        }
        list = list.child(label(*category, 11.0, 650.0, DIM));
        for pair in scenes.chunks(columns) {
            let mut line = row().w_full().gap(7.0);
            for scene in pair {
                let color = rgb24(scene.color);
                let id = scene.id.clone();
                line = line.child(
                    row()
                        .grow(1.).min_w(0.)
                        .min_h(42.).px(8.).radius(9.).gap(8.).center_y()
                        .fill(ca(TEXT, 0.035))
                        .border(1., ca(TEXT, 0.08))
                        .role("button")
                        .label(format!("Preview scene {}", scene.name))
                        .focusable(true)
                        .with_feedback(color, true)
                        .on_press(move |s: &mut State| {
                            let snapshot = s.bridge.snapshot();
                            let _ = s.lantern_model.load_scene(&snapshot, &id);
                        })
                        .child(el().size(19.,19.).radius(9.5).fill(ca(color,0.9)).a11y_hidden())
                        .child(label(scene.name.as_str(), 13., 500., TEXT).min_w(0.).wrap()),
                );
            }
            for _ in pair.len()..columns { line=line.child(el().grow(1.).min_w(0.)); }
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
            "Lighting Scenes",
            format!("{} Scenes", vm::scenes(s).len()),
        ))
        .child(list)
}
fn tuning(
    p: Palette,
    s: &Snapshot,
    m: &LanternViewModel,
    simulator_enabled: bool,
    live_key: Option<&ControlKey>,
) -> El {
    let v = m.params();
    let palette = v
        .palette
        .as_deref()
        .and_then(|id| vm::palettes(s).iter().find(|p| p.id == id))
        .map(|v| v.name.as_str())
        .unwrap_or("Base color");
    let mut body = panel(p)
        .key("lantern-tuning-panel")
        .padding(14.0)
        .gap(12.0)
        .w_full()
        .child(section(
            p,
            "Effect Tuning",
            if m.params_dirty() {
                "Unsaved Draft"
            } else {
                "Saved Preferences"
            },
        ))
        .child(label("Palette", 13., 600., TEXT))
        .child(strip(&palette_colors(s, m)))
        .child(label(palette, 12., 500., MUTED))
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
            "Apply Tuning",
            "lantern-simulator-tuning",
            LightingAction::Params,
            simulator_enabled || live_key.is_some(),
            live_key,
        ))
        .child(
            el().h(30.0)
                .radius(8.0)
                .center()
                .fill(ca(p.tint, 0.05))
                .role("button")
                .label("Revert local effect and tuning")
                .focusable(true)
                .with_feedback(p.primary, true)
                .on_press(|s: &mut State| s.lantern_model.revert_effect())
                .child(label("Revert Local Draft", 12.0, 600.0, TEXT)),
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
        if caps.brightness_channels > 0 {
            let value = m.brightness();
            let min = caps.min_brightness.max(38);
            let allowed = simulator_enabled || live_key.is_some();
            body = body
                .child(
                    row()
                        .gap(4.0)
                        .child(studio_button(
                            p,
                            "lantern-device-brightness-minus",
                            "-16",
                            allowed && value > min,
                            move |state| {
                                let snap = state.bridge.snapshot();
                                if state.lantern_model.brightness() == value {
                                    let _ = state
                                        .lantern_model
                                        .set_brightness(&snap, value.saturating_sub(16));
                                }
                            },
                        ))
                        .child(studio_button(
                            p,
                            "lantern-device-brightness-plus",
                            "+16",
                            allowed && value < 255,
                            move |state| {
                                let snap = state.bridge.snapshot();
                                if state.lantern_model.brightness() == value {
                                    let _ = state
                                        .lantern_model
                                        .set_brightness(&snap, value.saturating_add(16));
                                }
                            },
                        )),
                )
                .child(simulator_action(
                    p,
                    "Apply Device Brightness",
                    "lantern-device-brightness-apply",
                    LightingAction::Brightness,
                    allowed && m.brightness_dirty() && m.request_brightness(s).is_ok(),
                    live_key,
                ));
        }
    } else {
        body = body.child(label("Device brightness unavailable", 11.0, 400.0, DIM));
    }
    body
}
fn studio_button(
    p: Palette,
    key: impl Into<String>,
    title: &str,
    enabled: bool,
    cb: impl Fn(&mut State) + 'static,
) -> El {
    let primary = matches!(title, "Save Show" | "New Light Show" | "Save Schedule");
    let destructive = matches!(title, "Remove" | "Delete" | "Confirm delete");
    let accent = if destructive { 0xff776f } else { p.primary };
    let node = el().key(key.into()).min_h(32.).px(10.)
        .radius(8.0)
        .center()
        .role("button")
        .label(title)
        .aria_disabled(!enabled)
        .disabled(!enabled)
        .fill(ca(if primary { accent } else { TEXT }, if enabled && primary { 0.23 } else { 0.045 }))
        .border(1., ca(if primary || destructive { accent } else { TEXT }, if enabled && primary { 0.48 } else { 0.10 }))
        .child(label(title, 12., 600., if !enabled { DIM } else if destructive { 0xffb1ac } else { TEXT }));
    if enabled {
        node.focusable(true)
            .with_feedback(accent, true)
            .on_press(cb)
    } else {
        node
    }
}
/// Visual selection follows the supplied local draft or confirmed snapshot only.
/// Disabled active toggles remain legible but never gain interaction feedback.
fn toggle_state(button: El, p: Palette, selected: bool) -> El {
    button
        .checked(selected)
        .fill(ca(p.secondary, if selected { 0.20 } else { 0.04 }))
        .border(1.0, ca(p.secondary, if selected { 0.76 } else { 0.20 }))
}
fn change_step(
    p: Palette,
    d: &LedShow,
    e: steps::StepEdit,
    key: String,
    title: &str,
    allowed: bool,
) -> El {
    let expected = d.clone();
    let mut trial = d.clone();
    let valid = steps::apply(&mut trial, d, e.clone()).is_ok();
    studio_button(p, key, title, allowed && valid, move |s| {
        if s.lantern_editor.locked() {
            return;
        }
        let _ = s.lantern_model.edit_show(|current| {
            let _ = steps::apply(current, &expected, e.clone());
        });
    })
}
fn local_text(p: Palette, editor: &StudioEditor, field: Field) -> El {
    let generation = editor.generation;
    let (value, key, title, limit) = match field {
        Field::Name => (&editor.name, "show-name", "Show name", 48),
        Field::Description => (
            &editor.description,
            "show-description",
            "Show description",
            240,
        ),
    };
    crate::text_fields::single_line(value, TextStyle::new(12.0, 500.0))
        .key(key)
        .label(title)
        .max_len(limit)
        .w_full()
        .h(30.0)
        .px(8.0)
        .radius(7.0)
        .fill(ca(p.base, 0.42))
        .color(crate::c(TEXT))
        .disabled(editor.locked())
        .on_edit_opt(move |s: &mut State| s.lantern_text_access(generation, field))
        .on_input_change(move |s: &mut State, _| s.lantern_text_changed(generation, field))
}
fn editor_controls(
    p: Palette,
    s: &Snapshot,
    m: &LanternViewModel,
    editor: &StudioEditor,
    key: Option<&ControlKey>,
    d: &LedShow,
) -> El {
    let on = !editor.locked();
    let expected = d.clone();
    let scope = key.cloned();
    let save = on && scope.is_some() && editor.accepts_text(m) && m.request_save_show(s).is_ok();
    let mut body = col()
        .w_full()
        .gap(5.0)
        .child(label(
            "Edit Light Show",
            17.,
            650.,
            TEXT,
        ))
    .child(
        row().key("show-draft-toolbar").w_full().min_w(0.).flex_wrap()
            .gap(6.)
            .child(studio_button(p, "show-save", "Save Show", save, move |s| {
                if let Some(k) = &scope {
                    s.request_lantern_studio(k, Intent::Save(expected.clone()));
                }
            }))
            .child(studio_button(p, "show-cancel", "Cancel", on, |s| {
                if !s.lantern_editor.locked() {
                    s.lantern_model.discard_show();
                    s.lantern_editor.reset_show(&s.lantern_model);
                }
            })),
    )
        .child(local_text(p, editor, Field::Name))
        .child(local_text(p, editor, Field::Description))
        .child(label("Steps",17.,650.,TEXT));
    for (i, step) in d.steps.iter().enumerate() {
        let mut next = step.clone();
        let kinds = LanternKind::ALL;
        let pos = kinds.iter().position(|k| *k == step.effect).unwrap_or(0);
        next.effect = kinds[(pos + 1) % kinds.len()];
        let mut minus = step.clone();
        minus.hold_s = (step.hold_s - 0.5).max(0.3);
        let mut plus = step.clone();
        plus.hold_s = (step.hold_s + 0.5).min(30.0);
        let mut color = step.clone();
        color.color = m.color();
        let mut palette = step.clone();
        palette.palette = m.params().palette.clone();
        let mut speed = step.clone();
        speed.speed = if speed.speed >= 3.0 {
            0.25
        } else {
            (speed.speed + 0.25).min(3.0)
        };
        let mut intensity = step.clone();
        intensity.intensity = if intensity.intensity >= 1.0 {
            0.0
        } else {
            (intensity.intensity + 0.1).min(1.0)
        };
        body = body.child(
            col()
                .gap(4.0)
                .padding(6.0)
                .radius(8.0)
                .fill(ca(TEXT, 0.035))
                .child(
                    row()
                        .center_y()
                        .gap(4.0)
                        .child(tile(&(i + 1).to_string(), p.primary, 23.0))
                        .child(label(step.effect.name(), 13., 550., TEXT).wrap())
                        .child(el().grow(1.0))
                        .child(mono(format!("{:.1} s", step.hold_s), 12., MUTED)),
                )
                .child(
                    row().w_full().min_w(0.).flex_wrap()
                        .gap(5.)
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Move {
                                from: i,
                                to: i.saturating_sub(1),
                            },
                            format!("show-up-{i}"),
                            "Up",
                            on && i > 0,
                        ))
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Move { from: i, to: i + 1 },
                            format!("show-down-{i}"),
                            "Down",
                            on && i + 1 < d.steps.len(),
                        ))
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Remove(i),
                            format!("show-remove-{i}"),
                            "Remove",
                            on,
                        )),
                )
                .child(
                    row().w_full().min_w(0.).flex_wrap()
                        .gap(5.)
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Replace {
                                index: i,
                                step: next,
                            },
                            format!("show-effect-{i}"),
                            "Next effect",
                            on,
                        ))
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Replace {
                                index: i,
                                step: minus,
                            },
                            format!("show-minus-{i}"),
                            "-0.5s",
                            on && step.hold_s > 0.3,
                        ))
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Replace {
                                index: i,
                                step: plus,
                            },
                            format!("show-plus-{i}"),
                            "+0.5s",
                            on && step.hold_s < 30.0,
                        )),
                )
                .child(
                    row().w_full().min_w(0.).flex_wrap()
                        .gap(5.)
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Replace {
                                index: i,
                                step: color,
                            },
                            format!("show-color-{i}"),
                            "Use draft color",
                            on,
                        ))
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Replace {
                                index: i,
                                step: palette,
                            },
                            format!("show-palette-{i}"),
                            "Use draft palette",
                            on,
                        )),
                )
                .child(
                    row().w_full().min_w(0.).flex_wrap()
                        .gap(5.)
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Replace {
                                index: i,
                                step: speed,
                            },
                            format!("show-speed-{i}"),
                            &format!("Speed {:.2}", step.speed),
                            on,
                        ))
                        .child(change_step(
                            p,
                            d,
                            steps::StepEdit::Replace {
                                index: i,
                                step: intensity,
                            },
                            format!("show-intensity-{i}"),
                            &format!("Intensity {:.1}", step.intensity),
                            on,
                        )),
                ),
        );
    }
    let step = LedStep {
        effect: m.selected_kind(),
        color: m.color(),
        palette: m.params().palette.clone(),
        speed: m.params().speed,
        intensity: m.params().intensity,
        hold_s: 4.0,
    };
    body.child(
        row().w_full().min_w(0.).flex_wrap()
            .gap(6.)
            .child(change_step(
                p,
                d,
                steps::StepEdit::Append(step),
                "show-add".into(),
                "+ Step",
                on,
            ))
            .child(toggle_state(
                change_step(
                    p,
                    d,
                    steps::StepEdit::Loop(!d.loop_forever),
                    "show-loop".into(),
                    if d.loop_forever { "Loop: On" } else { "Loop: Off" },
                    on,
                ),
                p,
                d.loop_forever,
            )),
    )
    .child(label(
        if key.is_some() {
            "Save waits for the device to confirm the new light show."
        } else {
            "Connect an idle device to save. Preview never changes it."
        },
        10.0,
        400.0,
        DIM,
    ))
}
fn schedule_edit(
    p: Palette,
    s: &Snapshot,
    m: &LanternViewModel,
    editor: &StudioEditor,
    key: Option<&ControlKey>,
) -> El {
    let d = m.schedule().clone();
    let on = !editor.locked();
    let local = |title: &str, key: &str, edit: fn(&mut LedSchedule), expected: LedSchedule| {
        studio_button(p, key.to_owned(), title, on, move |s| {
            if !s.lantern_editor.locked() && s.lantern_model.schedule() == &expected {
                s.lantern_model.edit_schedule(edit);
            }
        })
    };
    fn shift(hm: &mut String, by: i32) {
        let Some(v) = dewpoint_core::engine::parse_hm(hm) else {
            return;
        };
        let x = v.format("%H:%M").to_string();
        let Some((h, m)) = x.split_once(':') else {
            return;
        };
        if let (Ok(h), Ok(m)) = (h.parse::<i32>(), m.parse::<i32>()) {
            let t = (h * 60 + m + by).rem_euclid(1440);
            *hm = format!("{:02}:{:02}", t / 60, t % 60);
        }
    }
    let expected = d.clone();
    let effect = m.selected_kind();
    let color = m.color();
    let params = m.params().clone();
    let scope = key.cloned();
    let expected_save = d.clone();
    let save = on && scope.is_some() && m.schedule_dirty() && m.request_schedule(s).is_ok();
    let auto = s.led.auto_session_led;
    let auto_key = key.cloned();
    col()
        .w_full()
        .gap(8.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .child(
                    toggle_state(
                        local(
                            if d.enabled { "Schedule: On" } else { "Schedule: Off" },
                            "schedule-toggle",
                            |d| d.enabled = !d.enabled,
                            d.clone(),
                        ),
                        p,
                        d.enabled,
                    )
                    .grow(1.0)
                    .min_w(148.0),
                )
                .child(
                    toggle_state(
                        studio_button(
                            p,
                            "schedule-auto",
                            if auto { "Session glow: On" } else { "Session glow: Off" },
                            on && auto_key.is_some(),
                            move |s| {
                                if let Some(k) = &auto_key {
                                    s.request_lantern_studio(
                                        k,
                                        Intent::AutoSession { before: auto, on: !auto },
                                    );
                                }
                            },
                        ),
                        p,
                        auto,
                    )
                    .grow(1.0)
                    .min_w(148.0),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(148.0)
                        .gap(4.0)
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(6.0)
                                .child(label("Start", 11.5, 600.0, MUTED))
                                .child(mono(d.start_hm.clone(), 13.0, TEXT).grow(1.0)),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(6.0)
                                .child(
                                    local(
                                        "-15m",
                                        "schedule-start-minus",
                                        |d| shift(&mut d.start_hm, -15),
                                        d.clone(),
                                    )
                                    .grow(1.0),
                                )
                                .child(
                                    local(
                                        "+15m",
                                        "schedule-start-plus",
                                        |d| shift(&mut d.start_hm, 15),
                                        d.clone(),
                                    )
                                    .grow(1.0),
                                ),
                        ),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(148.0)
                        .gap(4.0)
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(6.0)
                                .child(label("End", 11.5, 600.0, MUTED))
                                .child(mono(d.end_hm.clone(), 13.0, TEXT).grow(1.0)),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(6.0)
                                .child(
                                    local(
                                        "-15m",
                                        "schedule-end-minus",
                                        |d| shift(&mut d.end_hm, -15),
                                        d.clone(),
                                    )
                                    .grow(1.0),
                                )
                                .child(
                                    local(
                                        "+15m",
                                        "schedule-end-plus",
                                        |d| shift(&mut d.end_hm, 15),
                                        d.clone(),
                                    )
                                    .grow(1.0),
                                ),
                        ),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(
                    studio_button(
                        p,
                        "schedule-use-effect",
                        "Use current effect",
                        on,
                        move |s| {
                            if !s.lantern_editor.locked() && s.lantern_model.schedule() == &expected {
                                s.lantern_model.edit_schedule(|d| {
                                    d.kind = effect;
                                    d.color = color;
                                    d.params = params.clone();
                                });
                            }
                        },
                    )
                    .w_full(),
                )
                .child(
                    label(
                        "Copies the effect, color and tuning currently previewed above.",
                        10.5,
                        400.0,
                        DIM,
                    )
                    .w_full()
                    .wrap(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .flex_wrap()
                .child(
                    studio_button(
                        p,
                        "schedule-save",
                        "Save Schedule",
                        save,
                        move |s| {
                            if let Some(k) = &scope {
                                s.request_lantern_studio(k, Intent::Schedule(expected_save.clone()));
                            }
                        },
                    )
                    .grow(1.0)
                    .min_w(140.0),
                )
                .child(
                    studio_button(
                        p,
                        "schedule-revert",
                        "Revert",
                        on && m.schedule_dirty(),
                        |s| {
                            if !s.lantern_editor.locked() {
                                s.lantern_model.revert_schedule();
                            }
                        },
                    )
                    .grow(1.0)
                    .min_w(120.0),
                ),
        )
}

fn shows(
    p: Palette,
    s: &Snapshot,
    m: &LanternViewModel,
    simulator_enabled: bool,
    live_key: Option<&ControlKey>,
    editor: &StudioEditor,
    width: f32,
) -> El {
    let key = studio::render_key(s, simulator_enabled, live_key);
    let shows = vm::shows(s);
    let columns = if width >= 1400.0 {
        3
    } else if width >= 760.0 {
        2
    } else {
        1
    };
    let mut list = col().key("saved-shows-list").gap(8.0).w_full();
    for chunk in shows.chunks(columns) {
        let mut line = row().w_full().min_w(0.0).gap(8.0);
        for show in chunk {
            let current = vm::active_output(s).and_then(|a| a.show_id) == Some(show.id.as_str());
            let total: f64 = show.steps.iter().map(|step| step.hold_s).sum();
            let on = !editor.locked() && m.show().is_none();
            let displayed = show.clone();
            let copy = show.clone();
            let del = show.clone();
            let confirm = show.clone();
            let scope = key.clone();
            let is_confirm = editor.delete_confirm.as_ref() == Some(show);
            let card = col()
                .key(format!("saved-show-card-{}", show.id))
                .min_w(0.0)
                .radius(10.0)
                .padding(10.0)
                .gap(7.0)
                .fill(ca(TEXT, 0.035))
                .border(1.0, ca(TEXT, if current { 0.16 } else { 0.07 }))
                .child(
                    row()
                        .w_full()
                        .min_w(0.0)
                        .center_y()
                        .gap(7.0)
                        .child(
                            label(show.name.as_str(), 12.5, 650.0, TEXT)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(pill(
                            if current {
                                "Active"
                            } else if show.builtin {
                                "Built-in"
                            } else {
                                "Custom"
                            },
                            if current { p.primary } else { p.iris },
                        )),
                )
                .child(label(
                    format!(
                        "{} steps · {:.1} s{}",
                        show.steps.len(),
                        total,
                        if show.loop_forever { " · loops" } else { "" }
                    ),
                    11.0,
                    400.0,
                    MUTED,
                ))
                .child(show_action(
                    p,
                    &show.id,
                    current,
                    simulator_enabled || live_key.is_some(),
                    live_key,
                ))
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .child(
                            studio_button(
                                p,
                                format!("show-edit-{}", show.id),
                                "Edit",
                                on && !show.builtin,
                                move |s| {
                                    let snap = s.bridge.snapshot();
                                    if !s.lantern_editor.locked()
                                        && s.lantern_model.show().is_none()
                                        && snap.led.shows.iter().any(|x| x == &displayed)
                                        && s.lantern_model.edit_show_from(&snap, &displayed.id).is_ok()
                                    {
                                        s.lantern_editor.reset_show(&s.lantern_model);
                                    }
                                },
                            )
                            .grow(1.0),
                        )
                        .child(
                            studio_button(
                                p,
                                format!("show-copy-{}", show.id),
                                "Copy",
                                on,
                                move |s| {
                                    let snap = s.bridge.snapshot();
                                    if !s.lantern_editor.locked()
                                        && s.lantern_model.show().is_none()
                                        && snap.led.shows.iter().any(|x| x == &copy)
                                        && s.lantern_model.copy_show(&snap, &copy.id).is_ok()
                                    {
                                        s.lantern_editor.reset_show(&s.lantern_model);
                                    }
                                },
                            )
                            .grow(1.0),
                        )
                        .child(
                            studio_button(
                                p,
                                format!("show-delete-{}", show.id),
                                if is_confirm {
                                    "Confirm delete"
                                } else {
                                    "Delete"
                                },
                                on && !show.builtin && scope.is_some(),
                                move |s| {
                                    if s.lantern_editor.locked() || s.lantern_model.show().is_some() {
                                        return;
                                    }
                                    let snap = s.bridge.snapshot();
                                    if !snap.led.shows.iter().any(|x| x == &del) {
                                        return;
                                    }
                                    if is_confirm {
                                        if let Some(k) = &scope {
                                            s.request_lantern_studio(
                                                k,
                                                Intent::Delete(confirm.clone()),
                                            );
                                        }
                                    } else {
                                        s.lantern_editor.delete_confirm = Some(del.clone());
                                    }
                                },
                            )
                            .grow(1.0),
                        ),
                );
            line = line.child(card.grow(1.0).min_w(0.0));
        }
        for _ in chunk.len()..columns {
            line = line.child(el().grow(1.0).min_w(0.0));
        }
        list = list.child(line);
    }
    if shows.is_empty() {
        list = list.child(label("No saved shows", 12.0, 400.0, DIM));
    }
    let mut body = panel(p)
        .key("saved-shows-panel")
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(p, "Light Shows", format!("{} Saved", shows.len())))
        .child(
            studio_button(
                p,
                "show-new",
                "New Light Show",
                !editor.locked() && m.show().is_none(),
                |s| {
                    if !s.lantern_editor.locked() && s.lantern_model.show().is_none() {
                        s.lantern_model.new_show();
                        s.lantern_editor.reset_show(&s.lantern_model);
                    }
                },
            )
            .w_full(),
        );
    if let Some(draft) = m.show() {
        body = body
            .child(editor_controls(p, s, m, editor, key.as_ref(), draft).key("show-editor-draft"));
    }
    body = body.child(list);
    if let Some(note) = editor.note.as_deref() {
        body = body.child(label(note, 12., 400., MUTED).w_full().wrap());
    }
    body
}
fn schedule(
    p: Palette,
    s: &Snapshot,
    m: &LanternViewModel,
    editor: &StudioEditor,
    key: Option<&ControlKey>,
) -> El {
    let staged = m.schedule();
    let state = if m.schedule_dirty() {
        "Unsaved Draft"
    } else if staged.enabled {
        "Enabled"
    } else {
        "Disabled"
    };
    panel(p)
        .key("lantern-schedule-panel")
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(p, "Automation", state))
        .child(
            col()
                .w_full()
                .gap(3.0)
                .child(
                    label(
                        format!("{} to {} local time", staged.start_hm, staged.end_hm),
                        13.0,
                        550.0,
                        TEXT,
                    )
                    .wrap(),
                )
                .child(
                    label(
                        format!("Uses {} · local clock", staged.kind.name()),
                        11.5,
                        400.0,
                        MUTED,
                    )
                    .wrap(),
                ),
        )
        .child(schedule_edit(p, s, m, editor, key))
        .child(
            label(
                if m.schedule_dirty() {
                    "Unsaved changes stay local until you save the schedule."
                } else {
                    "Saving changes the schedule setting; it does not start a light show."
                },
                10.5,
                400.0,
                DIM,
            )
            .w_full()
            .wrap(),
        )
}

pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &LanternViewModel,
    simulator_enabled: bool,
    live_key: Option<&ControlKey>,
    editor: &StudioEditor,
    width: f32,
    pending: Option<crate::core_bridge::PendingDevice>,
) -> El {
    let simulator_enabled =
        simulator_enabled && connected(snap) && snap.device.as_ref().is_some_and(|d| d.is_demo);
    let ratio = [1.6_f32, 1.0, 2.0][p.arrangement.min(2)];
    let left_width = if width < 900. { width } else { (width - 12.) * ratio / (1. + ratio) };
    let right_width = if width < 900. { width } else { width - 12. - left_width };
    let scenes_effects = col().min_w(0.).gap(12.)
        .child(effects(p, model, left_width - 32.))
        .child(scene_card(p, snap, left_width - 28.));
    let tuning_card = tuning(p, snap, model, simulator_enabled, live_key);
    let color = color_card(p, model, simulator_enabled, live_key, right_width - 28.);
    let key = studio::render_key(snap, simulator_enabled, live_key);
    let schedule_card = schedule(p, snap, model, editor, key.as_ref());
    let shows_card = shows(p, snap, model, simulator_enabled, live_key, editor, width);
    let body = if width < 900.0 {
        col()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(scenes_effects.w_full())
            .child(tuning_card.w_full())
            .child(color.w_full())
            .child(shows_card.w_full())
            .child(schedule_card.w_full())
    } else {
        let right = col()
            .min_w(0.0)
            .gap(12.0)
            .child(tuning_card)
            .child(color)
            .child(schedule_card);
        col()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(12.0)
                    .child(
                        scenes_effects
                            .grow([1.6, 1.0, 2.0][p.arrangement.min(2)])
                            .min_w(0.0),
                    )
                    .child(right.grow(1.0).min_w(0.0)),
            )
            .child(shows_card.w_full())
    };
    col()
        .key("lantern-page")
        .grow(1.0)
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .py(4.0)
        .child(if editor.unverified {
            // An unconfirmed operation affects the entire editor. Put recovery
            // above its controls, not after the potentially long show library.
            panel(p).key("lighting-recovery-banner").w_full().min_w(0.)
                .padding(14.).gap(8.)
                .child(label("Lighting change not confirmed", 16., 650., TEXT).wrap())
                .child(label(
                    "Restore the controls to refresh and try again. Unsaved show and schedule drafts will be discarded.",
                    12., 400., MUTED,
                ).wrap())
                .child(studio_button(
                    p, "studio-review", "Restore lighting controls", true,
                    |s| {
                        if s.lantern_editor.unverified {
                            s.lantern_editor.unverified = false;
                            s.lantern_model.discard_show();
                            s.lantern_model.revert_schedule();
                            s.lantern_editor.reset_show(&s.lantern_model);
                        }
                    },
                ).w_full())
        } else { el().h(0.) })
        .child(hero(
            p,
            snap,
            model,
            simulator_enabled,
            live_key,
            pending,
            width,
        ))
        .child(body)
}

#[cfg(test)]
mod pointer_tests {
    use super::*;
    use rune::Runtime;
    #[test]
    fn effect_library_selects_safe_column_count_for_available_pane_width() {
        assert_eq!([effect_columns(250.), effect_columns(400.), effect_columns(600.)], [1,2,3]);
        let snap = Snapshot::default();
        for size in [(760., 1800.), (1440., 1800.)] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(3);
            let mut rt = Runtime::new(state, crate::view, size, rune::Env::new(true, 1.));
            rt.frame(0.);
            let elements=rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref()==Some(key)).expect(key).rect;
            let library=rect("lantern-effects-grid");
            let effect=rect("lantern-effect-aurora");
            assert!(effect[0] >= library[0] && effect[0]+effect[2] <= library[0]+library[2]+1.);
            assert_eq!(rt.state.bridge.pending_count(),0);
            assert_eq!(*rt.state.bridge.snapshot(),snap);
        }
    }

    #[test]
    fn studio_simulator_pointer_edit_save_delete_and_schedule_readback() {
        use crate::engine_session::{DisconnectReceipt, EngineSession};
        use dewpoint_core::fields::Family;
        use std::time::{Duration, Instant};
        let (state, owner) =
            State::from_owned_session(EngineSession::temporary_in_memory().unwrap());
        let mut rt = Runtime::new(state, crate::view, (1440., 4200.), rune::Env::new(true, 1.));
        fn click(rt: &mut Runtime<State>, key: &str) {
            rt.click(key);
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
                    "studio receipt timeout: {:?} {:?}",
                    rt.state.action_note,
                    rt.state.lantern_editor.note
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn type_text(rt: &mut Runtime<State>, value: &str, key: &str) {
            click(rt, key);
            rt.key(rune::KeyEvent {
                key: rune::Key::Command('a'),
                mods: rune::Mods {
                    cmd: true,
                    ..Default::default()
                },
            });
            rt.key(rune::KeyEvent {
                key: rune::Key::Text(value.into()),
                mods: Default::default(),
            });
            rt.frame(0.0);
        }
        rt.update(|s, _| s.request_connect_simulator(Family::Peak));
        wait(&mut rt, |s| s.can_simulator_device_control());
        rt.update(|s, _| s.page(3));
        let before = rt.state.bridge.snapshot();
        assert!(before.device.as_ref().unwrap().is_demo && !before.live.heating);
        click(&mut rt, "show-new");
        type_text(&mut rt, "Native studio fixture", "show-name");
        type_text(
            &mut rt,
            "Edited by pointer and keyboard",
            "show-description",
        );
        assert_eq!(
            rt.state.lantern_model.show().unwrap().name,
            "Native studio fixture"
        );
        assert_eq!(
            rt.state.lantern_model.show().unwrap().description,
            "Edited by pointer and keyboard"
        );
        click(&mut rt, "show-add");
        click(&mut rt, "show-plus-1");
        click(&mut rt, "show-up-1");
        assert_eq!(rt.state.lantern_model.show().unwrap().steps[0].hold_s, 4.5);
        click(&mut rt, "show-save");
        wait(&mut rt, |s| {
            s.bridge.pending_count() == 0 && s.lantern_model.show().is_none()
        });
        assert!(!rt.state.lantern_editor.unverified);
        let saved = rt
            .state
            .bridge
            .snapshot()
            .led
            .shows
            .iter()
            .find(|s| s.name == "Native studio fixture")
            .unwrap()
            .clone();
        assert_eq!(saved.steps.len(), 2);
        assert_eq!(saved.steps[0].hold_s, 4.5);
        click(&mut rt, &format!("show-edit-{}", saved.id));
        type_text(&mut rt, "Native studio edited", "show-name");
        click(&mut rt, "show-loop");
        click(&mut rt, "show-save");
        wait(&mut rt, |s| {
            s.bridge.pending_count() == 0 && s.lantern_model.show().is_none()
        });
        let actual = rt
            .state
            .bridge
            .snapshot()
            .led
            .shows
            .iter()
            .find(|s| s.id == saved.id)
            .unwrap()
            .clone();
        assert_eq!(actual.name, "Native studio edited");
        assert!(!actual.loop_forever);
        click(&mut rt, &format!("show-delete-{}", saved.id));
        assert!(
            rt.state
                .bridge
                .snapshot()
                .led
                .shows
                .iter()
                .any(|s| s.id == saved.id)
        );
        assert_eq!(rt.state.bridge.pending_count(), 0);
        click(&mut rt, &format!("show-delete-{}", saved.id));
        wait(&mut rt, |s| {
            s.bridge.pending_count() == 0
                && s.bridge
                    .snapshot()
                    .led
                    .shows
                    .iter()
                    .all(|r| r.id != saved.id)
        });
        assert!(!rt.state.lantern_editor.unverified);
        click(&mut rt, "schedule-start-plus");
        let wanted = rt.state.lantern_model.schedule().clone();
        assert!(!wanted.enabled);
        click(&mut rt, "schedule-save");
        wait(&mut rt, |s| {
            s.bridge.pending_count() == 0 && s.bridge.snapshot().led.schedule == wanted
        });
        assert!(!rt.state.lantern_editor.unverified);
        let auto = rt.state.bridge.snapshot().led.auto_session_led;
        click(&mut rt, "schedule-auto");
        wait(&mut rt, |s| {
            s.bridge.pending_count() == 0 && s.bridge.snapshot().led.auto_session_led != auto
        });
        assert!(!rt.state.lantern_editor.unverified);
        assert!(!rt.state.bridge.snapshot().live.heating);
        assert!(!rt.state.bridge.snapshot().session.active);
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
    #[test]
    fn studio_preview_pointer_edits_only_local_drafts() {
        let snap = Snapshot::default();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(3);
        let mut rt = Runtime::new(
            state,
            crate::view,
            (1440.0, 4200.0),
            rune::Env::new(true, 1.0),
        );
        fn click(rt: &mut Runtime<State>, key: &str) {
            rt.click(key);
        }
        click(&mut rt, "show-new");
        assert_eq!(rt.state.lantern_model.show().unwrap().steps.len(), 1);
        click(&mut rt, "show-add");
        assert_eq!(rt.state.lantern_model.show().unwrap().steps.len(), 2);
        click(&mut rt, "show-plus-1");
        assert_eq!(rt.state.lantern_model.show().unwrap().steps[1].hold_s, 4.5);
        click(&mut rt, "show-up-1");
        assert_eq!(rt.state.lantern_model.show().unwrap().steps[0].hold_s, 4.5);
        click(&mut rt, "show-loop");
        assert!(!rt.state.lantern_model.show().unwrap().loop_forever);
        click(&mut rt, "schedule-toggle");
        assert!(rt.state.lantern_model.schedule_dirty());
        click(&mut rt, "schedule-start-plus");
        assert_ne!(
            rt.state.lantern_model.schedule().start_hm,
            snap.led.schedule.start_hm
        );
        assert_eq!(*rt.state.bridge.snapshot(), snap);
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.state.last_action.is_none());
    }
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

#[cfg(test)]
mod layout_tests {
    use super::*;
    use crate::State;
    use rune::Runtime;

    fn rect(els: &[rune::ElementInfo], key: &str) -> [f32; 4] {
        els.iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    }

    fn contains(outer: [f32; 4], inner: [f32; 4], tol: f32) -> bool {
        inner[0] >= outer[0] - tol
            && inner[0] + inner[2] <= outer[0] + outer[2] + tol
            && inner[1] >= outer[1] - tol
            && inner[1] + inner[3] <= outer[1] + outer[3] + tol
    }

    #[test]
    fn lantern_lower_half_balances_and_does_not_overflow_across_widths() {
        for (size, scale) in [
            ((720.0, 520.0), 1.0),
            ((720.0, 520.0), 1.25),
            ((1280.0, 980.0), 1.0),
            ((1280.0, 980.0), 1.25),
            ((1920.0, 1080.0), 1.0),
        ] {
            let mut state = State::from_preview_snapshot(Snapshot::default());
            state.page(3);
            let mut rt = Runtime::new(state, crate::view, size, rune::Env::new(true, scale));
            rt.frame(0.0);
            let els = rt.elements();
            let context = format!("{size:?} scale {scale}");
            let page = rect(&els, "lantern-page");
            let shows = rect(&els, "saved-shows-panel");
            let schedule = rect(&els, "lantern-schedule-panel");
            let tuning = rect(&els, "lantern-tuning-panel");
            assert_eq!(els.iter().filter(|e| e.key.as_deref() == Some("lantern-page")).count(), 1, "{context}");
            for key in [
                "saved-shows-panel",
                "saved-shows-list",
                "lantern-schedule-panel",
                "lantern-tuning-panel",
                "show-new",
                "schedule-toggle",
                "schedule-auto",
                "schedule-start-minus",
                "schedule-start-plus",
                "schedule-end-minus",
                "schedule-end-plus",
                "schedule-use-effect",
                "schedule-save",
                "schedule-revert",
            ] {
                let r = rect(&els, key);
                assert!(
                    r[2] > 0.0 && r[3] > 0.0,
                    "{key} has no layout at {context}: {r:?}"
                );
                assert!(
                    r[0] >= page[0] - 1.0 && r[0] + r[2] <= page[0] + page[2] + 1.0,
                    "{key} overflows the page horizontally at {context}: {r:?} vs page {page:?}"
                );
            }
            // Automation controls stay inside their panel and start/end align.
            for key in [
                "schedule-toggle",
                "schedule-auto",
                "schedule-start-minus",
                "schedule-start-plus",
                "schedule-end-minus",
                "schedule-end-plus",
                "schedule-use-effect",
                "schedule-save",
                "schedule-revert",
            ] {
                assert!(
                    contains(schedule, rect(&els, key), 1.0),
                    "{key} leaves the automation panel at {context}: {:?} vs {schedule:?}",
                    rect(&els, key)
                );
            }
            let start_minus = rect(&els, "schedule-start-minus");
            let end_minus = rect(&els, "schedule-end-minus");
            assert!(
                (start_minus[1] - end_minus[1]).abs() <= 1.5,
                "start/end controls align at {context}: {start_minus:?} {end_minus:?}"
            );
            assert!(
                (start_minus[2] - end_minus[2]).abs() <= 1.5,
                "start/end buttons match width at {context}: {start_minus:?} {end_minus:?}"
            );
            let save = rect(&els, "schedule-save");
            let revert = rect(&els, "schedule-revert");
            assert!(
                (save[1] - revert[1]).abs() <= 1.5 && (save[3] - revert[3]).abs() <= 1.5,
                "save/revert align at {context}: {save:?} {revert:?}"
            );

            let cards: Vec<&rune::ElementInfo> = els
                .iter()
                .filter(|e| {
                    !e.exiting
                        && e.key
                            .as_deref()
                            .is_some_and(|k| k.starts_with("saved-show-card-"))
                })
                .collect();
            assert!(!cards.is_empty(), "built-in shows render at {context}");
            let wide = size.0 >= 1280.0;
            if wide {
                assert!(
                    shows[2] >= page[2] * 0.85,
                    "light shows use the full lower width at {context}: {shows:?} vs {page:?}"
                );
                assert!(
                    shows[1] >= tuning[1] + tuning[3] - 1.0,
                    "light shows sit below the balanced upper row at {context}"
                );
                assert!(
                    cards[0].rect[1] >= shows[1] && cards[0].rect[1] <= shows[1] + shows[3],
                    "show cards live in the shows panel at {context}"
                );
                assert!(
                    cards.len() >= 2
                        && (cards[0].rect[1] - cards[1].rect[1]).abs() <= 1.5
                        && cards[1].rect[0] > cards[0].rect[0] + cards[0].rect[2] * 0.5,
                    "wide shows arrange in aligned columns at {context}"
                );
                assert!(
                    (cards[0].rect[2] - cards[1].rect[2]).abs() <= 2.0,
                    "show grid columns match width at {context}: {:?} {:?}",
                    cards[0].rect,
                    cards[1].rect
                );
                // Upper columns are balanced: scenes+effects on the left and tuning/color/automation on the right.
                assert!(
                    (schedule[0] - tuning[0]).abs() <= 1.5,
                    "automation stays in the right column at {context}"
                );
                assert!(
                    schedule[0] > page[0] + page[2] * 0.5,
                    "automation sits right of the scenes/effects column at {context}"
                );
            } else {
                assert!(
                    (shows[2] - schedule[2]).abs() <= 2.0,
                    "narrow shows and automation share full width at {context}: {shows:?} {schedule:?}"
                );
                assert!(
                    shows[1] <= schedule[1],
                    "narrow order keeps shows before automation at {context}"
                );
            }
            for card in &cards {
                let id = card
                    .key
                    .as_deref()
                    .unwrap()
                    .trim_start_matches("saved-show-card-");
                let inside = |key: &str| contains(card.rect, rect(&els, key), 1.0);
                assert!(
                    inside(&format!("show-edit-{id}"))
                        && inside(&format!("show-copy-{id}"))
                        && inside(&format!("show-delete-{id}")),
                    "card actions stay inside {id} at {context}"
                );
                let edit = rect(&els, &format!("show-edit-{id}"));
                let copy = rect(&els, &format!("show-copy-{id}"));
                let delete = rect(&els, &format!("show-delete-{id}"));
                assert!(
                    edit[0] + edit[2] + 4.0 <= copy[0] && copy[0] + copy[2] + 4.0 <= delete[0],
                    "show card actions have spacing at {context}: {edit:?} {copy:?} {delete:?}"
                );
                assert!(
                    (edit[1] - copy[1]).abs() <= 1.5 && (copy[1] - delete[1]).abs() <= 1.5,
                    "show card actions align at {context}"
                );
            }
            assert!(
                els.iter().all(|e| !e.text.as_deref().is_some_and(|t| t.contains("Reviewed catalogue"))),
                "permanent developer recovery label is gone at {context}"
            );
            assert!(
                els.iter().all(|e| e.key.as_deref() != Some("studio-review")),
                "recovery action only appears after an unconfirmed change at {context}"
            );
        }
    }

    #[test]
    fn lantern_recovery_action_only_shows_when_unverified() {
        let mut state = State::from_preview_snapshot(Snapshot::default());
        state.page(3);
        let mut rt = Runtime::new(state, crate::view, (1280.0, 2400.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("studio-review").is_none());
        rt.update(|s, _| s.lantern_editor.unverified = true);
        rt.frame(0.1);
        assert!(rt.find("studio-review").is_some());
        let text = rt
            .elements()
            .into_iter()
            .filter_map(|e| e.text)
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(text.contains("Restore lighting controls"), "{text}");
        assert!(!text.contains("Reviewed catalogue"), "{text}");
        let (_, y) = rt.find("studio-review").unwrap();
        let (_, preview_y) = rt.find("lantern-preview-summary").unwrap();
        assert!(y < preview_y, "Recovery must remain in view above the preview and long catalogue");
        let (x, y) = rt.find("studio-review").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.2);
        assert!(!rt.state.lantern_editor.unverified);
        assert!(rt.find("studio-review").is_none());
    }
}
