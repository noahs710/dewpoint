//! Native Rune opacity sliders for the Appearance card. Requested opacity is a local draft until
//! explicit release and an owned setting acknowledgement.
use crate::bound_pages::PageFeedback;
use crate::{
    DIM, MUTED, State, TEXT, c, ca, label, mono, opacity_model::OpacityModel, palette::Palette,
    panel,
};
use dewpoint_core::store::MIN_OPACITY;
use rune::{Drag, El, Phase, Tx, col, el, row};
fn slider(p: Palette, model: &OpacityModel, window: bool, width: f32) -> El {
    let w = width.max(100.0);
    let h = 24.0;
    let kd = 16.0;
    let bar = 5.0;
    let color = if window { p.primary } else { p.secondary };
    let v = model.value(window);
    let confirmed = model.confirmed(window);
    let dragging = model.is_dragging(window);
    let value_text = if dragging || v != confirmed {
        format!("Draft {:.0}% / snapshot {:.0}%", v * 100., confirmed * 100.)
    } else {
        format!("{:.0}%", v * 100.)
    };
    let u = ((v - MIN_OPACITY) / (1.0 - MIN_OPACITY)).clamp(0.0, 1.0);
    let travel = w - kd;
    let name = if window {
        "Window opacity"
    } else {
        "HUD opacity"
    };
    let desc = if window {
        "Fade the main glass window over the desktop."
    } else {
        "Control the floating HUD glass independently."
    };
    col()
        .w_full()
        .gap(4.0)
        .child(
            row()
                .center_y()
                .gap(7.0)
                .w_full()
                .child(label(if window { "▣" } else { "▢" }, 14.0, 600.0, color))
                .child(label(name, 13.5, 600.0, TEXT))
                .child(el().grow(1.0))
                .child(mono(
                    value_text,
                    11.5,
                    if dragging || v != confirmed {
                        p.iris
                    } else {
                        color
                    },
                )),
        )
        .child(label(desc, 11.0, 400.0, MUTED))
        .child(
            el().key(if window {
                "opacity-window-slider"
            } else {
                "opacity-hud-slider"
            })
            .role("slider")
            .label(name)
            .radius(h / 2.)
            .size(w, h)
            .with_feedback(color, true)
            .on_drag(
                move |s: &mut State, d: &mut Drag, tx: &mut Tx| match d.phase {
                    Phase::Down => {
                        s.opacity_model.begin(window);
                        s.opacity_model.drag_to(window, d.x, d.w);
                        tx.instant();
                    }
                    Phase::Move => {
                        s.opacity_model.drag_to(window, d.x, d.w);
                        tx.instant();
                    }
                    Phase::Up => {
                        if d.cancelled() {
                            let _ = s.opacity_model.end(window, true);
                        } else {
                            if let Some(value) = s.opacity_model.end(window, false) {
                                s.request_opacity(window, value);
                            }
                        }
                        tx.instant();
                    }
                },
            )
            .child(
                el().absolute(0.0, (h - bar) / 2.)
                    .size(w, bar)
                    .radius(bar / 2.)
                    .fill(ca(0xffffff, 0.14)),
            )
            .child(
                el().absolute(0.0, (h - bar) / 2.)
                    .size(kd / 2. + u * travel, bar)
                    .radius(bar / 2.)
                    .fill(ca(color, 0.85)),
            )
            .child(
                el().absolute(u * travel, (h - kd) / 2.)
                    .size(kd, kd)
                    .radius(kd / 2.)
                    .fill(c(color))
                    .border(
                        if dragging { 2.0 } else { 1.0 },
                        ca(0xffffff, if dragging { 0.95 } else { 0.35 }),
                    ),
            ),
        )
}
pub fn view(p: Palette, model: &OpacityModel, width: f32, native_alpha: bool) -> El {
    let track = (width - 36.).max(100.);
    panel(p)
        .padding(18.)
        .gap(9.)
        .w_full()
        .child(label("Opacity", 16., 600., TEXT))
        .child(slider(p, model, true, track))
        .child(el().w_full().h(1.).fill(ca(0xffffff, 0.10)))
        .child(slider(p, model, false, track))
        .child(label(
            if native_alpha {
                "Window and HUD transparency are independent."
            } else {
                "Desktop transparency is available in the live app."
            },
            10.5,
            400.,
            DIM,
        ))
}

fn set_glass(s: &mut State, glass: crate::glass_surface_candidate::Glass) {
    s.glass = glass;
    s.glass_save_failed = s
        .glass_file
        .as_ref()
        .is_some_and(|path| glass.save(path).is_err());
}

pub fn material(s: &State, p: Palette) -> El {
    let mut card = panel(p)
        .key("liquid-glass")
        .justify_between()
        .w_full()
        .padding(16.)
        .gap(6.)
        .child(
            row()
                .center_y()
                .w_full()
                .child(label("Liquid Glass", 16., 600., TEXT))
                .child(el().grow(1.))
                .child(
                    crate::interactive_feedback(
                        el().key("glass-reset")
                            .role("button")
                            .label("Reset glass")
                            .focusable(true)
                            .radius(12.)
                            .px(10.)
                            .h(25.)
                            .center()
                            .fill(ca(p.tint, 0.08)),
                        p.secondary,
                        true,
                    )
                    .on_press(|s: &mut State| {
                        set_glass(s, crate::glass_surface_candidate::Glass::DEFAULT)
                    })
                    .child(label("Reset glass", 11., 600., p.secondary)),
                ),
        );
    for (axis, (key, title, names)) in [
        ("blur", "Backdrop blur", ["Off", "12 px", "26 px"]),
        ("tint", "Glass tint", ["Clear", "Smoked", "Dark"]),
        ("light", "Reflections", ["Matte", "Satin", "Gloss"]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut tabs = row()
            .gap(3.)
            .grow(1.)
            .padding(3.)
            .radius(17.)
            .fill(ca(0x040713, 0.32));
        for (level, name) in names.into_iter().enumerate() {
            let active = s.glass.0[axis] == level as u8;
            let tab = el()
                .key(format!("glass-{key}-{level}"))
                .role("button")
                .label(format!("{title}, {name}"))
                .focusable(true)
                .checked(active)
                .w(0.)
                .grow(1.)
                .h(28.)
                .center()
                .radius(14.)
                .fill(if active {
                    ca(p.secondary, 0.22)
                } else {
                    rune::Color::TRANSPARENT
                })
                .border_gradient(
                    1.,
                    ca(0xffffff, if active { 0.52 } else { 0. }),
                    ca(p.secondary, if active { 0.27 } else { 0. }),
                );
            tabs = tabs.child(
                crate::interactive_feedback(tab, p.secondary, true)
                    .on_press(move |s: &mut State| {
                        let mut glass = s.glass;
                        glass.0[axis] = level as u8;
                        set_glass(s, glass);
                    })
                    .child(label(
                        name,
                        12.,
                        if active { 650. } else { 500. },
                        if active { TEXT } else { MUTED },
                    )),
            );
        }
        card = card.child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(label(title, 13., 550., TEXT).w(116.))
                .child(tabs),
        );
    }
    if s.glass_save_failed {
        card = card.child(label(
            "Glass changed for this session only. Could not save preferences.",
            11.,
            500.,
            0xffd36e,
        ));
    }
    card
}

fn set_hud_glass(s: &mut State, glass: crate::glass_surface_candidate::HudGlass) {
    s.hud_glass = glass;
    s.hud_glass_save_failed = s.hud_glass_file.as_ref()
        .is_some_and(|path| glass.save(path).is_err());
}

pub fn hud_material(s: &State, p: Palette, width: f32) -> El {
    use crate::glass_surface_candidate::HudGlass;
    let mut tabs = row().w_full().gap(6.);
    for (i, (name, glass)) in HudGlass::PRESETS.into_iter().enumerate() {
        let active = s.hud_glass == glass;
        tabs = tabs.child(crate::interactive_feedback(
            el().key(format!("hud-glass-preset-{i}")).role("button").label(name)
                .checked(active).focusable(true).w(0.).grow(1.).h(32.).radius(12.).center()
                .fill(ca(p.secondary, if active { 0.25 } else { 0.07 }))
                .border(1., ca(p.secondary, if active { 0.75 } else { 0.12 })),
            p.secondary, true,
        ).on_press(move |s: &mut State| set_hud_glass(s, glass))
            .child(label(name, 12., 600., if active { p.secondary } else { TEXT })));
    }
    let mut card = panel(p).key("hud-glass-material").w_full().padding(16.).gap(8.)
        .child(label("Floating HUD glass", 16., 600., TEXT))
        .child(label("Choose a translucent style, then tune the tint and reflection independently.", 11., 400., MUTED))
        .child(tabs);
    for (axis, title) in [(true, "HUD tint"), (false, "HUD reflection")] {
        let value = if axis { s.hud_glass.tint } else { s.hud_glass.reflection };
        let w = (width - 36.).max(100.);
        let u = f32::from(value) / 100.;
        let knob = 16.;
        let travel = w - knob;
        card = card.child(row().w_full().center_y()
            .child(label(title, 13., 600., TEXT)).child(el().grow(1.))
            .child(mono(format!("{value}%"), 12., p.secondary)))
            .child(el().key(if axis { "hud-glass-tint-slider" } else { "hud-glass-reflection-slider" })
                .role("slider").label(title).size(w, 24.).radius(12.)
                .with_feedback(p.secondary, true)
                .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                    match d.phase {
                        Phase::Down => {
                            s.hud_glass_drag_start = Some(s.hud_glass);
                            s.hud_glass = s.hud_glass.with_drag(axis, d.x, d.w);
                        }
                        Phase::Move => { s.hud_glass = s.hud_glass.with_drag(axis, d.x, d.w); }
                        Phase::Up => {
                            let start = s.hud_glass_drag_start.take();
                            if d.cancelled() {
                                if let Some(start) = start { s.hud_glass = start; }
                            } else {
                                let glass = s.hud_glass.with_drag(axis, d.x, d.w);
                                set_hud_glass(s, glass);
                            }
                        }
                    }
                    tx.instant();
                })
                .child(el().absolute(0., 9.).size(w, 6.).radius(3.).fill(ca(0xffffff, 0.14)))
                .child(el().absolute(0., 9.).size(knob/2. + u*travel, 6.).radius(3.).fill(ca(p.secondary, 0.85)))
                .child(el().absolute(travel*u, 4.).size(knob, knob).radius(knob/2.)
                    .fill(c(p.secondary)).border(1., ca(0xffffff, 0.5))));
    }
    card = card.child(label("Mica-like and Acrylic-like are composited styles; desktop blur is not required.", 10.5, 400., DIM));
    if s.hud_glass_save_failed {
        card = card.child(label("HUD glass preference could not be saved.", 11., 600., p.iris));
    }
    card
}
