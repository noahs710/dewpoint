//! Native Rune opacity sliders for the Appearance card. Requested opacity is a local draft until
//! explicit release and an owned setting acknowledgement.
use crate::bound_pages::PageFeedback;
use crate::{
    DIM, MUTED, State, TEXT, c, ca, label, mono, opacity_model::OpacityModel, palette::Palette,
    panel, experience::Experience,
};
use dewpoint_core::store::MIN_OPACITY;
use rune::{Drag, El, Key, KeyEvent, Mods, Phase, Tx, col, el, row};

/// Match the existing one-percent pointer detents, without stealing modified
/// keyboard shortcuts from the containing page.
fn percent_key(event: &KeyEvent, current: u64, min: u64, max: u64) -> Option<u64> {
    if event.mods != Mods::NONE { return None; }
    let current = current.clamp(min, max);
    Some(match &event.key {
        Key::Left | Key::Down => current.saturating_sub(1).max(min),
        Key::Right | Key::Up => current.saturating_add(1).min(max),
        Key::Home => min,
        Key::End => max,
        _ => return None,
    })
}
fn slider(p: Palette, model: &OpacityModel, window: bool, width: f32) -> El {
    let w = width.max(100.0);
    let h = 24.0;
    let kd = 16.0;
    let bar = 5.0;
    let color = p.primary;
    let v = model.value(window);
    let confirmed = model.confirmed(window);
    let dragging = model.is_dragging(window);
    let value_text = if dragging || v != confirmed {
        format!("{:.0}% (confirmed {:.0}%)", v * 100., confirmed * 100.)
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
        "How see-through the main window is."
    } else {
        "How see-through the floating HUD is."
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
        .child(label(desc, 11.0, 400.0, MUTED).wrap())
        .child(
            el().key(if window {
                "opacity-window-slider"
            } else {
                "opacity-hud-slider"
            })
            .role("slider")
            .label(name)
            .help("Drag or use arrow keys to adjust by 1%; Home and End select the bounds.")
            .focusable(true)
            .radius(h / 2.)
            .size(w, h)
            .with_slider_feedback(color, true)
            .on_key(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
                let min = (MIN_OPACITY * 100.).round() as u64;
                let current = (s.opacity_model.value(window) * 100.).round() as u64;
                let Some(next) = percent_key(event, current, min, 100) else { return false; };
                if s.opacity_model.is_dragging(true) || s.opacity_model.is_dragging(false) {
                    return true;
                }
                if next != current {
                    // Reuse the pointer model's admission and acknowledgement path.
                    s.opacity_model.begin(window);
                    s.opacity_model.drag_to(window, (next - min) as f32, (100 - min) as f32);
                    if let Some(value) = s.opacity_model.end(window, false) {
                        s.request_opacity(window, value);
                    }
                    tx.instant();
                }
                true
            })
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
                        if !d.cancelled() {
                            // Release can contain the final coordinate even if a
                            // separate pointer-move event was not delivered.
                            s.opacity_model.drag_to(window, d.x, d.w);
                        }
                        if let Some(value) = s.opacity_model.end(window, d.cancelled()) {
                            s.request_opacity(window, value);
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
                    .fill(ca(0xffffff,0.98)).shadow(1.,2.,ca(0x000000,0.28))
                    .border(1.,ca(color,if dragging{0.95}else{0.35})),
            ),
        )
}
pub fn view(p: Palette, model: &OpacityModel, width: f32, native_alpha: bool) -> El {
    let track = (width - 36.).max(100.);
    panel(p)
        .key("appearance-transparency")
        .padding(18.)
        .gap(9.)
        .w_full()
        .child(label("Transparency", 16., 600., TEXT))
        .child(slider(p, model, true, track))
        .child(crate::settings_nav::separator())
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
        ).wrap())
}

fn set_atmosphere(s: &mut State, value: u64, layout: bool) {
    if layout {
        s.experience.preview_layout("atmosphere", serde_json::json!(value));
    } else {
        s.experience.prefs[&s.experience.key]["atmosphere"] = serde_json::json!(value);
    }
}

pub fn atmosphere_slider(p: Palette, x: &Experience, layout: bool, width: f32) -> El {
    let w = width.max(100.);
    let knob = 16.;
    let bar = 6.;
    let value = x.setting("atmosphere");
    let dragging = x.atmosphere_drag_start.is_some();
    let travel = w - knob;
    let progress = value as f32 / 200.;
    let label_text = if dragging {
        format!("Preview {value}%")
    } else {
        format!("{value}%")
    };
    col().w_full().gap(4.)
        .child(row().w_full().center_y()
            .child(label("Intensity · 0–200%", 12., 600., TEXT))
            .child(el().grow(1.))
            .child(mono(label_text, 11.5, if dragging { p.iris } else { p.secondary })))
        .child(el().key(if layout { "layout-atmosphere-slider" } else { "appearance-atmosphere-slider" })
            .role("slider")
            .label("Atmosphere intensity")
            .help("0% removes color blooms; 100% is standard; 200% strengthens them. Arrow keys adjust by 1%; Home and End select the bounds.")
            .focusable(true)
            .size(w, 24.)
            .radius(12.)
            .with_slider_feedback(p.secondary, true)
            .on_key(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
                let current = s.experience.setting("atmosphere");
                let Some(next) = percent_key(event, current, 0, 200) else { return false; };
                if s.experience.atmosphere_drag_start.is_none() && next != current {
                    set_atmosphere(s, next, layout);
                    if !layout { s.experience.save(s.live_launch); }
                    tx.instant();
                }
                true
            })
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                let value = if d.w.is_finite() && d.w > 0. && d.x.is_finite() {
                    (200. * d.x / d.w).round().clamp(0., 200.) as u64
                } else {
                    s.experience.setting("atmosphere")
                };
                match d.phase {
                    Phase::Down => {
                        let start = s.experience.setting("atmosphere");
                        s.experience.atmosphere_drag_start = Some(start);
                        set_atmosphere(s, value, layout);
                    }
                    Phase::Move => set_atmosphere(s, value, layout),
                    Phase::Up => {
                        let start = s.experience.atmosphere_drag_start.take()
                            .unwrap_or_else(|| s.experience.setting("atmosphere"));
                        if d.cancelled() {
                            set_atmosphere(s, start, layout);
                        } else {
                            set_atmosphere(s, value, layout);
                            if !layout { s.experience.save(s.live_launch); }
                        }
                    }
                }
                tx.instant();
            })
            .child(el().absolute(0., (24. - bar) / 2.)
                .size(w, bar).radius(bar / 2.).fill(ca(0xffffff, 0.14)))
            .child(el().absolute(0., (24. - bar) / 2.)
                .size(knob / 2. + progress * travel, bar)
                .radius(bar / 2.).fill(ca(p.secondary, 0.85)))
            .child(el().absolute(progress * travel, (24. - knob) / 2.)
                .size(knob, knob).radius(knob / 2.)
                .gradient(c(crate::mix(p.secondary, 0xffffff, 0.18)), c(p.secondary))
                .border_gradient(if dragging { 2. } else { 1. },
                    ca(0xffffff, if dragging { 0.95 } else { 0.55 }), ca(p.secondary, 0.30))))
}

pub fn atmosphere(p: Palette, x: &Experience, width: f32) -> El {
    panel(p).key("appearance-atmosphere").w_full().padding(16.).gap(8.)
        .child(label("Background colors", 16., 600., TEXT))
        .child(label("Adjust the color glow behind the glass. 100% is the standard look.", 11., 400., MUTED).wrap())
        .child(atmosphere_slider(p, x, false, (width - 32.).max(100.)))
}

// Notification appearance is an app preference, not a device profile.
// Store it in the default preference scope so reconnecting a device does not
// silently change the user's chosen notification treatment.
impl Experience {
    pub(crate) fn toast_style(&self) -> u64 {
        self.prefs["default"]["toast_style"].as_u64().filter(|style| *style <= 2).unwrap_or(0)
    }

    fn set_toast_style(&mut self, style: u64, live: bool) {
        if style <= 2 {
            self.prefs["default"]["toast_style"] = serde_json::json!(style);
            self.save(live);
        }
    }
}

pub(crate) fn toast_style(s: &State, p: Palette) -> El {
    let selected = s.experience.toast_style();
    let mut styles = row().w_full().min_w(0.).flex_wrap().gap(3.).padding(3.).radius(9.).fill(ca(0x000000,0.18));
    for (style, title) in [(0, "Compact"), (1, "Clear glass"), (2, "Solid")] {
        let active = selected == style;
        styles = styles.child(crate::interactive_feedback(
            crate::settings_nav::selection_face(el().key(format!("toast-style-{style}"))
                .role("button").label(format!("Toast style: {title}"))
                .checked(active).focusable(true).h(30.).px(12.).radius(7.).center()
                .child(label(title, 12., if active { 650. } else { 500. }, TEXT)),p,active),
            p.primary, true,
        ).on_press(move |s: &mut State| s.experience.set_toast_style(style, s.live_launch)));
    }
    panel(p).key("appearance-toast-style").w_full().padding(16.).gap(8.)
        .child(row().w_full().center_y().gap(6.)
            .child(label("Toast style", 16., 600., TEXT))
            .child(el().grow(1.).min_w(0.))
            .child(crate::interactive_feedback(
                el().key("toast-style-reset").role("button").label("Reset toast style")
                    .focusable(selected != 0).aria_disabled(selected == 0).disabled(selected == 0)
                    .h(30.).px(10.).radius(10.).center().fill(ca(p.tint, 0.08))
                    .child(label("Reset", 11.5, 550., if selected == 0 { DIM } else { p.secondary })),
                p.secondary, selected != 0,
            ).on_press(|s: &mut State| s.experience.set_toast_style(0, s.live_launch))))
        .child(label("Choose the look of action notifications. Their content and timing stay the same.", 11., 400., MUTED).wrap())
        .child(styles)
}

/// A real slider hit target with a growing fill and independently sized thumb.
fn preference_track(p: Palette, fraction: f32) -> El {
    let f = fraction.clamp(0.,1.);
    let mut track=row().w_full().min_w(0.).center_y();
    if f>0. { track=track.child(el().grow(f).h(5.).radius(3.).fill(ca(p.secondary,0.85))); }
    track=track.child(el().size(16.,16.).radius(8.).fill(c(0xffffff)).border(1.,ca(p.secondary,0.65)));
    if f<1. { track=track.child(el().grow(1.-f).h(5.).radius(3.).fill(ca(0xffffff,0.14))); }
    track
}
fn drag_fraction(d:&Drag)->Option<f32> {
    (d.x.is_finite() && d.w.is_finite() && d.w>0.).then(||(d.x/d.w).clamp(0.,1.))
}
fn appearance_slider(p:Palette,key:&str,title:&str,value:&str,fraction:f32,help:&str)->(El,El) {
    let header=row().w_full().min_w(0.).center_y().gap(6.).flex_wrap()
        .child(label(title,13.,550.,TEXT)).child(el().grow(1.).min_w(0.))
        .child(label(value,12.,600.,p.secondary));
    let slider=el().key(key.to_owned()).role("slider").label(title.to_owned()).help(help.to_owned())
        .w_full().min_w(0.).h(28.).focusable(true).center_y()
        .with_slider_feedback(p.secondary,true).child(preference_track(p,fraction));
    (header,slider)
}
fn set_glass(s: &mut State, glass: crate::glass_surface_candidate::Glass) {
    s.glass_drag_start = None;
    s.glass = glass;
    s.glass_save_failed = s
        .glass_file
        .as_ref()
        .is_some_and(|path| glass.save(path).is_err());
}

/// The actual navigation material over an authored contrast pattern. The
/// preview is explicitly illustrative, not a claim to blur the desktop.
fn navigation_glass_sample(s: &State, mut p: Palette) -> El {
    p.glass = s.glass;
    let tint=["Clear","Smoked","Dark"][usize::from(s.glass.0[1])];
    let light=["Matte","Satin","Gloss"][usize::from(s.glass.0[2])];
    let backdrop=row().absolute(0.,0.).w_full().h_full().clip_rounded(12.).a11y_hidden()
        .child(el().grow(1.).h_full().fill(ca(crate::mix(p.base,p.tint,0.40),1.)))
        .child(el().grow(1.).h_full().fill(ca(crate::mix(p.base,p.primary,0.37),1.)))
        .child(el().grow(1.).h_full().fill(ca(crate::mix(p.base,p.secondary,0.45),1.)))
        .child(el().grow(1.).h_full().fill(ca(crate::mix(p.base,p.iris,0.37),1.)));
    col().w_full().min_w(0.).gap(5.)
        .child(label("Live material sample",11.,600.,MUTED))
        .child(col().w_full().h(72.).radius(12.).center().fill(ca(p.base,1.)).child(backdrop)
            .child(crate::glass_surface_candidate::chrome(p).key("navigation-glass-sample")
                .role("img").label(format!("Navigation glass sample: {tint}, {light}, {} pixel blur",s.glass.sigma()))
                .size(158.,50.).radius(15.).center().gap(2.)
                .child(label(tint,13.,650.,TEXT))
                .child(label(light,11.,500.,TEXT))))
}

pub fn material(s: &State, p: Palette) -> El {
    let mut card = panel(p)
        .key("liquid-glass")
        .w_full().min_w(0.)
        .padding(16.)
        .gap(9.)
        .child(
            row()
                .center_y()
                .w_full()
                .child(label("Navigation glass", 16., 650., TEXT))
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
        )
        .child(label("Tune the glass over navigation and controls. Clear reveals more color; Dark softens distraction; Gloss strengthens edge reflections. Content remains on quiet surfaces.",11.5,400.,MUTED).wrap());
    for (axis, (key, title, names)) in [
        ("blur", "Backdrop blur", ["Off", "12 px", "26 px"]),
        ("tint", "Glass tint", ["Clear", "Smoked", "Dark"]),
        ("light", "Reflections", ["Matte", "Satin", "Gloss"]),
    ]
    .into_iter()
    .enumerate()
    {
        let active=usize::from(s.glass.0[axis]).min(2);
        let (header,slider)=appearance_slider(p,&format!("glass-{key}-slider"),title,names[active],active as f32/2.,
            "Three fixed positions. Arrow keys step between choices; Home and End select the bounds.");
        card=card.child(header).child(slider
            .on_key(move |s:&mut State,event:&KeyEvent,tx:&mut Tx| {
                let Some(next)=percent_key(event,u64::from(s.glass.0[axis]),0,2) else {return false;};
                if s.glass_drag_start.is_none() && next!=u64::from(s.glass.0[axis]) {
                    let mut glass=s.glass; glass.0[axis]=next as u8; set_glass(s,glass); tx.instant();
                }
                true
            })
            .on_drag(move |s:&mut State,d:&mut Drag,tx:&mut Tx| {
                let value=drag_fraction(d).map(|v|(v*2.).round() as u8);
                match d.phase {
                    Phase::Down if value.is_some() => { s.glass_drag_start=Some((axis,s.glass)); s.glass.0[axis]=value.unwrap(); }
                    Phase::Move if s.glass_drag_start.is_some_and(|(a,_)|a==axis) => {
                        if let Some(value)=value { s.glass.0[axis]=value; }
                    }
                    Phase::Up if s.glass_drag_start.is_some_and(|(a,_)|a==axis) => {
                        let (_,start)=s.glass_drag_start.take().unwrap();
                        if d.cancelled() || value.is_none() {s.glass=start;}
                        else {let mut glass=s.glass;glass.0[axis]=value.unwrap();set_glass(s,glass);}
                    }
                    _=>return,
                }
                tx.instant();
            }))
            .child(row().w_full().min_w(0.).justify_between().gap(4.)
                .child(label(names[0],10.5,500.,MUTED)).child(label(names[1],10.5,500.,MUTED))
                .child(label(names[2],10.5,500.,MUTED)));
    }
    card=card.child(navigation_glass_sample(s,p));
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

fn set_workspace_value(s:&mut State,field:&'static str,value:serde_json::Value) {
    if s.experience.layout.is_some() {s.experience.preview_layout(field,value);}
    else {s.experience.set(field,value,s.live_launch);}
}
fn workspace_drag(s:&mut State,field:&'static str,d:&Drag,value:Option<serde_json::Value>) {
    if s.experience.layout.is_some() && d.phase==Phase::Up {
        let matches=s.experience.inline_preference_drag.as_ref().is_some_and(|(key,active,_)|key==&s.experience.key && *active==field);
        s.experience.inline_preference_gesture(field,d.phase,true,None,s.live_launch);
        if matches && !d.cancelled() && let Some(value)=value {s.experience.preview_layout(field,value);}
    } else {s.experience.inline_preference_gesture(field,d.phase,d.cancelled(),value,s.live_launch);}
}

pub(crate) fn workspace(s:&State,p:Palette)->El {
    use crate::layout_editor::{WORKSPACE_SCALE_MIN as MIN,WORKSPACE_SCALE_MAX as MAX};
    let x=&s.experience;
    let scale=x.workspace_scale_percent();
    let (header,slider)=appearance_slider(p,"appearance-workspace-scale","Interface scale",&format!("{scale}%"),
        (scale-MIN) as f32/(MAX-MIN) as f32,"25 to 250%. Drag in 5% steps, use arrow keys, or Home and End.");
    // Model order is historical (Classic, Close, Balanced), so expose an
    // ordered slider without changing stored values or voice bindings.
    let spacing_values=[1u64,2,0];
    let spacing_names=["Close · 8 px","Balanced · 12 px","Classic · 18 px"];
    let spacing=spacing_values.iter().position(|v|*v==x.setting("spacing")).unwrap_or(2);
    let (spacing_header,spacing_slider)=appearance_slider(p,"appearance-spacing-slider","Workspace spacing",spacing_names[spacing],
        spacing as f32/2.,"Three fixed spacing positions. Arrow keys step between choices; Home and End select the bounds.");
    panel(p).key("appearance-workspace").w_full().min_w(0.).padding(16.).gap(7.)
        .child(row().w_full().center_y().gap(6.).flex_wrap()
            .child(label("Workspace",16.,650.,TEXT)).child(el().grow(1.).min_w(0.))
            .child(crate::interactive_feedback(el().key("appearance-scale-reset").role("button").label("Reset interface scale")
                .h(26.).radius(8.).px(8.).center().focusable(true).fill(ca(p.tint,0.08)),p.secondary,true)
                .on_press(|s:&mut State|s.experience.reset_workspace_scale(s.live_launch))
                .child(label("Reset scale",11.,600.,p.secondary))))
        .child(header).child(slider
            .on_key(|s:&mut State,event:&KeyEvent,tx:&mut Tx| {
                if event.mods!=Mods::NONE{return false;}
                let current=s.experience.workspace_scale_percent();
                let next=match &event.key {
                    Key::Left|Key::Down=>current.saturating_sub(5).max(MIN),
                    Key::Right|Key::Up=>(current+5).min(MAX),
                    Key::Home=>MIN,Key::End=>MAX,_=>return false,
                };
                if next!=current && s.experience.inline_preference_drag.is_none() {
                    set_workspace_value(s,"scale",serde_json::json!(next));tx.instant();
                }
                true
            })
            .on_drag(|s:&mut State,d:&mut Drag,tx:&mut Tx| {
                let value=drag_fraction(d).map(|f|serde_json::json!(MIN+(f*((MAX-MIN)/5) as f32).round() as u64*5));
                workspace_drag(s,"scale",d,value);tx.instant();
            }))
        .child(row().w_full().justify_between().child(label("25%",10.5,500.,MUTED)).child(label("250%",10.5,500.,MUTED)))
        .child(spacing_header).child(spacing_slider
            .on_key(move |s:&mut State,event:&KeyEvent,tx:&mut Tx| {
                let current=spacing_values.iter().position(|v|*v==s.experience.setting("spacing")).unwrap_or(2);
                let Some(next)=percent_key(event,current as u64,0,2) else{return false;};
                if next!=current as u64 && s.experience.inline_preference_drag.is_none(){
                    set_workspace_value(s,"spacing",serde_json::json!(spacing_values[next as usize]));tx.instant();
                }
                true
            })
            .on_drag(move |s:&mut State,d:&mut Drag,tx:&mut Tx| {
                let value=drag_fraction(d).map(|f|serde_json::json!(spacing_values[(f*2.).round() as usize]));
                workspace_drag(s,"spacing",d,value);tx.instant();
            }))
        .child(row().w_full().justify_between().child(label("Close",10.5,500.,MUTED)).child(label("Classic",10.5,500.,MUTED)))
}

fn set_hud_glass(s: &mut State, glass: crate::glass_surface_candidate::HudGlass) {
    s.hud_glass = glass;
    s.hud_glass_save_failed = s.hud_glass_file.as_ref()
        .is_some_and(|path| glass.save(path).is_err());
}

pub fn hud_material(s: &State, p: Palette, width: f32) -> El {
    use crate::glass_surface_candidate::HudGlass;
    let mut tabs = row().w_full().min_w(0.).gap(3.).padding(3.).radius(9.).fill(ca(0x000000,0.18));
    for (i, (name, glass)) in HudGlass::PRESETS.into_iter().enumerate() {
        let active = s.hud_glass.same_style(glass);
        tabs = tabs.child(crate::interactive_feedback(
            crate::settings_nav::selection_face(el().key(format!("hud-glass-preset-{i}")).role("button").label(name)
                .checked(active).focusable(true).w(0.).grow(1.).min_w(0.).h(35.).radius(7.).center(),p,active),
            p.secondary, true,
        ).on_press(move |s: &mut State| { let next=s.hud_glass.with_style(glass); set_hud_glass(s,next); })
            .child(label(name, 12., if active {650.}else{550.}, TEXT).wrap()));
    }
    let mut card = panel(p).key("hud-glass-material").w_full().padding(16.).gap(8.)
        .child(label("Floating HUD glass", 16., 600., TEXT))
        .child(label("Pick a glass style, or fine-tune its color and shine.", 11., 400., MUTED).wrap())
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
                .role("slider").label(title)
                .help("Drag or use arrow keys to adjust by 1%; Home and End select the bounds.")
                .focusable(true).size(w, 24.).radius(12.)
                .with_slider_feedback(p.secondary, true)
                .on_key(move |s: &mut State, event: &KeyEvent, tx: &mut Tx| {
                    let current = u64::from(if axis { s.hud_glass.tint } else { s.hud_glass.reflection });
                    let Some(next) = percent_key(event, current, 0, 100) else { return false; };
                    if s.hud_glass_drag_start.is_none() && next != current {
                        let glass = s.hud_glass.with_drag(axis, next as f32, 100.);
                        set_hud_glass(s, glass);
                        tx.instant();
                    }
                    true
                })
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
                    .gradient(c(crate::mix(p.secondary, 0xffffff, 0.18)), c(p.secondary))
                    .border_gradient(1., ca(0xffffff, 0.55), ca(p.secondary, 0.30))));
    }
    let native_available=HudGlass::native_feature();
    let requested=s.hud_glass.native_blur_requested;
    card=card.child(row().w_full().gap(8.).center_y()
        .child(col().grow(1.).min_w(0.).gap(3.)
            .child(label("Desktop blur (experimental)",13.,600.,TEXT))
            .child(label(if !native_available {
                "This build uses the composited fallback only."
            } else if requested && !s.hud_glass.native_leaf_requested() {
                "Requested; exact 0% and 100% tint use the composited style."
            } else if requested {
                "Requested; Windows graphics and effects policy decide whether blur renders."
            } else {
                "Optional Windows 11 acrylic material. Off by default."
            },11.,400.,MUTED).wrap().min_w(0.)))
        .child(crate::interactive_feedback(
            el().key("hud-native-blur-toggle").role("button").label("Desktop blur (experimental)")
                .checked(requested).disabled(!native_available).focusable(native_available)
                .radius(12.).size(100.,32.).center()
                .fill(ca(p.secondary,if requested {0.25} else {0.07}))
                .border(1.,ca(p.secondary,if requested {0.75} else {0.12})),
            p.secondary,native_available)
            .on_press(move |s:&mut State| {
                if native_available {
                    let next=HudGlass {native_blur_requested:!s.hud_glass.native_blur_requested,..s.hud_glass};
                    set_hud_glass(s,next);
                }
            })
            .child(label(if !native_available {"Unavailable"} else if requested {"Requested"} else {"Off"},
                11.,600.,if requested && native_available {p.secondary} else {MUTED}))))
        .child(label("Mica-like and Acrylic-like are visual styles, not system Mica. The native option falls back to the same authored tint when unavailable.", 10.5, 400., DIM).wrap());
    if s.hud_glass_save_failed {
        card = card.child(label("HUD glass preference could not be saved.", 11., 600., p.iris));
    }
    card
}

// Deterministic HUD positioning. These controls dispatch only existing native
// placement intents, never AI inference or physical device commands.
#[derive(Clone,Debug)]
pub(crate) struct HudPositionPanel {
    x:rune::TextEdit,
    y:rune::TextEdit,
    step:i32,
    feedback:Option<String>,
    advanced_open:bool,
}
impl Default for HudPositionPanel {
    fn default()->Self { Self {x:rune::TextEdit::new(""),y:rune::TextEdit::new(""),step:1,feedback:None,advanced_open:false} }
}
impl HudPositionPanel {
    fn coordinates(&self)->Option<(i32,i32)> {
        Some((self.x.text.trim().parse().ok()?,self.y.text.trim().parse().ok()?))
    }
    fn use_coordinates(&mut self,pos:(i32,i32)) {
        self.x=rune::TextEdit::new(pos.0.to_string());self.y=rune::TextEdit::new(pos.1.to_string());
    }
    fn delta(&self,dx:i32,dy:i32)->(i32,i32) {
        let step=if [1,5,20].contains(&self.step) {self.step} else {1};
        (dx.saturating_mul(step),dy.saturating_mul(step))
    }
}
fn position_button(p:Palette,key:impl Into<String>,title:impl Into<String>,active:bool,enabled:bool)->El {
    let title=title.into();
    let key:String=key.into();
    crate::interactive_feedback(el().key(key).role("button").label(title.clone())
        .checked(active).disabled(!enabled).focusable(enabled).w(0.).grow(1.).h(34.)
        .radius(7.).center().fill(ca(if active{p.primary}else{0xffffff},if active{0.18}else{0.06}))
        .border(1.,ca(if active{p.primary}else{0xffffff},if active{0.48}else{0.13})),p.primary,enabled)
        .child(label(title,12.,600.,if !enabled{DIM}else{TEXT}).wrap())
}
fn position_input(s:&State,p:Palette,x:bool)->El {
    let field=if x {&s.hud_position_panel.x} else {&s.hud_position_panel.y};
    let title=if x {"Desktop X (px)"} else {"Desktop Y (px)"};
    col().w(0.).grow(1.).min_w(0.).gap(4.)
        .child(label(title,11.,600.,MUTED))
        .child(crate::text_fields::single_line(field,rune::TextStyle::new(13.,600.))
            .key(if x {"hud-coordinate-x"}else{"hud-coordinate-y"}).label(title).max_len(12)
            .w_full().h(34.).px(8.).radius(8.).align(rune::Align::Center).align_y(rune::Align::Center)
            .fill(ca(0xffffff,0.06)).border(1.,ca(0xffffff,0.14))
            .focus_ring(2.,1.,ca(p.primary,0.85))
            .color(c(TEXT)).on_edit_opt(move|s:&mut State|Some(if x{&mut s.hud_position_panel.x}else{&mut s.hud_position_panel.y})))
}
pub(crate) fn hud_position(s:&State,p:Palette)->El {
    use crate::hud_native::{HudPlacementAnchor,HudPhase};
    let now=std::time::Instant::now();
    let read=s.hud_lifecycle.position_readback(now);
    let phase=s.hud_lifecycle.phase();
    let editable=s.hud_lifecycle.position_editable();
    let requested=s.hud_lifecycle.placement();
    let readback=match (phase,read.observed,read.saved,read.pending) {
        (HudPhase::Ready,Some((x,y)),_,false)=>format!("Observed position: X {x} / Y {y} px"),
        (HudPhase::Ready,Some((x,y)),Some((sx,sy)),true)=>format!("Pending: requested X {sx} / Y {sy} px; last observed X {x} / Y {y}"),
        (HudPhase::Ready,_,Some((x,y)),_)| (HudPhase::Opening,_,Some((x,y)),_)=>format!("Pending native position: X {x} / Y {y} px"),
        (HudPhase::Closed,_,Some((x,y)),_)=>format!("Last saved position: X {x} / Y {y} px"),
        _=>"No native position available; open the HUD first.".into(),
    };
    let mut card=panel(p).key("hud-position-panel").w_full().padding(16.).gap(8.)
        .child(row().w_full().center_y().gap(8.)
            .child(label("HUD position",16.,600.,TEXT)).child(el().grow(1.))
            .child(position_button(p,"hud-position-open",if s.hud_lifecycle.wants_open(){"Close HUD"}else{"Open HUD"},false,true)
                .on_press(|s:&mut State,tx:&mut Tx|s.toggle_hud(tx))))
        .child(label("Choose a corner or edge. Drag the HUD to another monitor to position it there.",11.,400.,MUTED).wrap())
        .child(label(format!("Placement: {}",requested.anchor.label()),12.,600.,TEXT).wrap())
        .child(mono(readback,12.,p.secondary).wrap());
    let mut grid=col().w_full().gap(5.);
    for anchors in HudPlacementAnchor::ALL.chunks(3) {
        let mut line=row().w_full().gap(5.);
        for &anchor in anchors {
            line=line.child(position_button(p,format!("hud-anchor-{}",anchor.id()),anchor.label(),requested.anchor==anchor,true)
                .on_press(move|s:&mut State,tx:&mut Tx|{
                    let result=s.move_hud_to_anchor(anchor,tx);
                    s.hud_position_panel.feedback=Some(result);
                    tx.instant();
                }));
        }
        grid=grid.child(line);
    }
    let advanced=s.hud_position_panel.advanced_open;
    card=card.child(grid)
        .child(row().w_full().gap(6.)
            .child(position_button(p,"hud-position-reset","Reset position",false,true)
                .on_press(|s:&mut State,tx:&mut Tx|{
                    let result=s.reset_hud_position(tx);
                    s.hud_position_panel.feedback=Some(result);
                }))
            .child(position_button(p,"hud-position-advanced",if advanced {"Hide fine tuning"} else {"Fine-tune position"},advanced,true)
                .on_press(|s:&mut State|s.hud_position_panel.advanced_open=!s.hud_position_panel.advanced_open)));
    if advanced {
        let mut details=col().key("hud-position-advanced-details").w_full().gap(7.)
        .child(el().w_full().h(1.).fill(ca(0xffffff,0.10)))
        .child(label("Exact desktop position",13.,600.,TEXT))
        .child(label(format!("Requested offset: X {} / Y {} px",requested.offset[0],requested.offset[1]),11.,400.,MUTED).wrap());
        if let Some([l,t,r,b])=read.work_area {
            details=details.child(mono(format!("Monitor work area: X {l}..{r}, Y {t}..{b} px"),11.,DIM).wrap());
        }
        details=details
            .child(row().w_full().gap(6.).center_y()
                .child(position_input(s,p,true)).child(position_input(s,p,false)))
            .child(row().w_full().gap(6.)
                .child(position_button(p,"hud-position-use-current","Use observed / saved X/Y",false,read.observed.or(read.saved).is_some())
                    .on_press(|s:&mut State| {
                        let r=s.hud_lifecycle.position_readback(std::time::Instant::now());
                        if let Some(pos)=r.observed.or(r.saved) {s.hud_position_panel.use_coordinates(pos);}
                    }))
                .child(position_button(p,"hud-position-apply","Apply X/Y",false,editable && s.hud_position_panel.coordinates().is_some())
                    .on_press(|s:&mut State|if let Some((x,y))=s.hud_position_panel.coordinates() {
                        let result=s.set_hud_absolute_pixels(x,y);
                        s.hud_position_panel.feedback=Some(result);
                    })));
        let mut steps=row().w_full().gap(5.).center_y().child(label("Nudge step",12.,600.,TEXT));
        for step in [1,5,20] {
            steps=steps.child(position_button(p,format!("hud-step-{step}"),format!("{step} px"),s.hud_position_panel.step==step,true)
                .on_press(move|s:&mut State|s.hud_position_panel.step=step));
        }
        let mut arrows=row().w_full().gap(5.);
        for (key,title,dx,dy) in [("left","Left",-1,0),("up","Up",0,-1),("down","Down",0,1),("right","Right",1,0)] {
            arrows=arrows.child(position_button(p,format!("hud-nudge-{key}"),title,false,editable)
                .on_press(move|s:&mut State|{
                    let (dx,dy)=s.hud_position_panel.delta(dx,dy);
                    let result=s.nudge_hud_pixels(dx,dy);
                    s.hud_position_panel.feedback=Some(result);
                }));
        }
        card=card.child(details.child(steps).child(arrows)
            .child(label("Voice: Move HUD top center; move HUD five pixels left; reset HUD position.",11.,400.,MUTED).wrap()));
    }
    if let Some(feedback)=&s.hud_position_panel.feedback {
        card=card.child(label(feedback,11.,600.,p.secondary).wrap());
    }
    card
}
#[cfg(test)]
mod hud_position_panel_tests {
    use super::*;
    #[test]
    fn signed_coordinates_and_step_intents_are_exact() {
        let mut p=HudPositionPanel::default();
        assert_eq!(p.coordinates(),None);
        p.use_coordinates((-1920,143));
        assert_eq!(p.coordinates(),Some((-1920,143)));
        assert_eq!(p.delta(-1,0),(-1,0));
        p.step=5;assert_eq!(p.delta(0,-1),(0,-5));
        p.step=20;assert_eq!(p.delta(1,0),(20,0));
        p.x=rune::TextEdit::new("2147483648");assert_eq!(p.coordinates(),None);
        p.x=rune::TextEdit::new("5.5");assert_eq!(p.coordinates(),None);
    }
    #[test]
    fn actual_headless_panel_selects_anchor_and_step_without_device_or_native_capture() {
        let mut rt=rune::Runtime::new(State::default(),
            |s:&State,_:&mut rune::Cx<State>|hud_position(s,crate::palette::THEMES[0]),
            (800.,780.),rune::Env::new(true,1.));
        rt.frame(0.);
        for anchor in crate::hud_native::HudPlacementAnchor::ALL {
            assert!(rt.find(&format!("hud-anchor-{}",anchor.id())).is_some());
        }
        assert!(rt.find("hud-position-advanced").is_some());
        assert!(rt.find("hud-position-reset").is_some());
        assert!(rt.find("hud-coordinate-x").is_none());
        assert!(rt.find("hud-nudge-left").is_none());
        let prefs=rt.state.experience.prefs.clone();
        rt.click("hud-position-advanced");rt.frame(0.1);
        assert!(rt.find("hud-coordinate-x").is_some());
        assert_eq!(rt.state.experience.prefs,prefs,"disclosure is presentation-only");
        let initial=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("hud-nudge-left")).unwrap();
        assert!(initial.disabled);
        rt.click("hud-step-20");rt.frame(0.2);
        assert_eq!(rt.state.hud_position_panel.delta(-1,0),(-20,0));
        rt.click("hud-anchor-bottom_center");rt.frame(0.4);
        assert_eq!(rt.state.hud_lifecycle.placement().anchor,crate::hud_native::HudPlacementAnchor::BottomCenter);
        assert_eq!(rt.state.bridge.pending_count(),0,"placement must not be a physical device command");
        rt.click("hud-position-advanced");rt.frame(0.5);
        assert!(rt.find("hud-coordinate-x").is_none());
        assert_eq!(rt.state.hud_position_panel.delta(-1,0),(-20,0));
        assert_eq!(rt.state.hud_lifecycle.placement().anchor,crate::hud_native::HudPlacementAnchor::BottomCenter);
        rt.click("hud-position-reset");rt.frame(0.6);
        assert_eq!(rt.state.hud_lifecycle.placement(),crate::hud_native::HudPlacement::default());
    }
}


#[cfg(test)]
mod accessible_slider_tests {
    use super::*;
    use rune::{Cx, Env, Runtime};

    fn key(rt: &mut Runtime<State>, key: Key) {
        rt.key(KeyEvent { key, mods: Mods::NONE });
        rt.frame(0.1);
    }

    #[test]
    fn opacity_sliders_accept_keyboard_and_final_release_without_device_actions() {
        let mut rt = Runtime::new(State::default(), |s: &State, _: &mut Cx<State>|
            view(crate::palette::THEMES[0], &s.opacity_model, 340., false),
            (340., 340.), Env::new(true, 1.));
        rt.frame(0.);
        rt.focus_by_role("slider", "Window opacity");
        key(&mut rt, Key::Left);
        assert!((rt.state.opacity_model.value(true) - 0.99).abs() < 0.001);
        key(&mut rt, Key::Home);
        assert_eq!(rt.state.opacity_model.value(true), MIN_OPACITY);
        key(&mut rt, Key::End);
        assert_eq!(rt.state.opacity_model.value(true), 1.);
        // A final pointer-up can arrive at a different position without a
        // separate pointer-move event; commit that position, not pointer-down.
        let [x, y, w, h] = rt.elements().into_iter().find(|e|
            e.key.as_deref()==Some("opacity-window-slider")).unwrap().rect;
        rt.pointer_down(x + w*0.2, y + h/2.);
        rt.frame(0.2);
        rt.cancel_pointer();
        rt.frame(0.2);
        assert_eq!(rt.state.opacity_model.value(true), 1., "cancel rolls back the preview");
        rt.pointer_down(x + w*0.2, y + h/2.);
        rt.frame(0.2);
        rt.pointer_up(x + w*0.8, y + h/2.);
        rt.frame(0.3);
        assert!((rt.state.opacity_model.value(true) - 0.87).abs() < 0.001);
        assert!(!rt.state.opacity_model.is_dragging(true));
        rt.focus_by_role("slider", "HUD opacity");
        key(&mut rt, Key::Down);
        assert!((rt.state.opacity_model.value(false) - 0.99).abs() < 0.001);
        assert!((rt.state.opacity_model.value(true) - 0.87).abs() < 0.001);
        assert_eq!(rt.state.opacity_model.confirmed(true), 1.);
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }

    #[test]
    fn workspace_sliders_use_existing_scale_bounds_and_ordered_spacing_values() {
        let mut rt=Runtime::new(State::default(),|s:&State,_:&mut Cx<State>|workspace(s,crate::palette::THEMES[0]),
            (320.,340.),Env::new(true,1.));rt.frame(0.);
        rt.focus_by_role("slider","Interface scale");
        key(&mut rt,Key::Home);
        assert_eq!(rt.state.experience.workspace_scale_percent(),25);
        key(&mut rt,Key::Right);
        assert_eq!(rt.state.experience.workspace_scale_percent(),30);
        key(&mut rt,Key::End);
        assert_eq!(rt.state.experience.workspace_scale_percent(),250);
        rt.click("appearance-scale-reset");rt.frame(0.2);
        assert_eq!(rt.state.experience.workspace_scale_percent(),100);
        rt.focus_by_role("slider","Workspace spacing");
        key(&mut rt,Key::Home);
        assert_eq!(rt.state.experience.setting("spacing"),1);
        key(&mut rt,Key::Right);
        assert_eq!(rt.state.experience.setting("spacing"),2);
        key(&mut rt,Key::End);
        assert_eq!(rt.state.experience.setting("spacing"),0);
        let saved=rt.state.experience.prefs.clone();
        rt.update(|s,_|s.experience.begin_layout());rt.frame(0.3);
        key(&mut rt,Key::Home);
        assert_eq!(rt.state.experience.setting("spacing"),1);
        rt.update(|s,_|s.experience.finish_layout(false,false));rt.frame(0.4);
        assert_eq!(rt.state.experience.prefs,saved);
        assert_eq!(rt.state.bridge.pending_count(),0);
    }

    #[test]
    fn atmospheric_and_hud_material_keyboard_settings_are_independent() {
        let mut rt = Runtime::new(State::default(), |s: &State, _: &mut Cx<State>|
            col().w_full().gap(8.)
                .child(atmosphere(crate::palette::THEMES[0], &s.experience, 360.))
                .child(hud_material(s, crate::palette::THEMES[0], 360.)),
            (360., 720.), Env::new(true, 1.));
        rt.frame(0.);
        rt.focus_by_role("slider", "Atmosphere intensity");
        key(&mut rt, Key::End);
        assert_eq!(rt.state.experience.setting("atmosphere"), 200);
        key(&mut rt, Key::Down);
        assert_eq!(rt.state.experience.setting("atmosphere"), 199);
        let prior = rt.state.hud_glass;
        rt.focus_by_role("slider", "HUD tint");
        key(&mut rt, Key::Home);
        assert_eq!(rt.state.hud_glass.tint, 0);
        assert_eq!(rt.state.hud_glass.reflection, prior.reflection);
        rt.focus_by_role("slider", "HUD reflection");
        key(&mut rt, Key::End);
        key(&mut rt, Key::Left);
        assert_eq!(rt.state.hud_glass.reflection, 99);
        assert_eq!(rt.state.hud_glass.tint, 0);
        assert_eq!(rt.state.hud_glass.native_blur_requested, prior.native_blur_requested);
        assert_eq!(rt.state.experience.setting("atmosphere"), 199);
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}

#[cfg(test)]
mod glass_sample_tests {
    use super::*;
    use rune::{Env,Runtime};

    #[test]
    fn navigation_sample_follows_actual_material_selection_without_device_actions() {
        let mut rt=Runtime::new(State::default(),
            |s:&State,_:&mut rune::Cx<State>| material(s,crate::palette::THEMES[0]),
            (480.,520.),Env::new(true,1.));
        rt.frame(0.);
        let sample_label=|rt:&Runtime<State>| {
            let sample=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("navigation-glass-sample")).expect("sample exists");
            assert_eq!(sample.role,"img");assert!(!sample.focusable);
            sample.label.expect("sample describes material")
        };
        rt.focus_by_role("slider","Glass tint");
        for (i,(key,name)) in [(Key::Home,"Clear"),(Key::Right,"Smoked"),(Key::Right,"Dark")].into_iter().enumerate() {
            rt.key(KeyEvent{key,mods:Mods::NONE});rt.frame(0.1+i as f64*0.1);
            assert_eq!(rt.state.glass.0[1],i as u8);
            assert!(sample_label(&rt).contains(name));
        }
        rt.focus_by_role("slider","Reflections");
        rt.key(KeyEvent{key:Key::Home,mods:Mods::NONE});rt.frame(0.5);
        assert!(sample_label(&rt).contains("Matte"));
        rt.key(KeyEvent{key:Key::End,mods:Mods::NONE});rt.frame(0.6);
        assert!(sample_label(&rt).contains("Gloss"));
        let [x,y,w,h]=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("glass-blur-slider")).unwrap().rect;
        rt.pointer_down(x+w*0.9,y+h/2.);rt.frame(0.7);
        assert!(sample_label(&rt).contains("26 pixel blur"));
        rt.cancel_pointer();rt.frame(0.7);
        assert_eq!(rt.state.glass.0[0],crate::glass_surface_candidate::Glass::DEFAULT.0[0]);
        rt.pointer_down(x+w*0.9,y+h/2.);rt.pointer_up(x+w*0.9,y+h/2.);rt.frame(0.7);
        assert!(sample_label(&rt).contains("26 pixel blur"));
        rt.click("glass-reset");rt.frame(0.8);
        assert_eq!(rt.state.glass,crate::glass_surface_candidate::Glass::DEFAULT);
        assert!(sample_label(&rt).contains("Smoked"));
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
}

#[cfg(test)]
mod toast_style_tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn toast_style_select_reset_roundtrip_is_global_and_local_only() {
        let mut rt = Runtime::new(State::default(),
            |s: &State, _: &mut rune::Cx<State>| toast_style(s, crate::palette::THEMES[0]),
            (480., 300.), Env::new(true, 1.));
        rt.frame(0.);
        assert_eq!(rt.state.experience.toast_style(), 0);
        for style in [1, 2] {
            rt.click(&format!("toast-style-{style}"));
            rt.frame(0.2);
            assert_eq!(rt.state.experience.toast_style(), style);
            let bytes = serde_json::to_vec(&rt.state.experience.prefs).unwrap();
            rt.state.experience.prefs = serde_json::from_slice(&bytes).unwrap();
            rt.state.experience.key = "device:fixture".into();
            assert_eq!(rt.state.experience.toast_style(), style);
        }
        rt.click("toast-style-reset");
        rt.frame(0.4);
        assert_eq!(rt.state.experience.toast_style(), 0);
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("toast-style-reset") && e.disabled));
        rt.state.experience.prefs["default"]["toast_style"] = serde_json::json!(99);
        assert_eq!(rt.state.experience.toast_style(), 0);
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
