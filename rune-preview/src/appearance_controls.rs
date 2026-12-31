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
pub(crate) fn percent_key(event: &KeyEvent, current: u64, min: u64, max: u64) -> Option<u64> {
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

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub(crate) enum Tab {
    #[default]
    Themes,
    Glass,
    Workspace,
    Hud,
}

impl Tab {
    pub(crate) fn for_control(key:&str)->Self {
        match key {
            "appearance-toast-style" | "appearance-workspace-scale" | "settings-edit-layout" => Self::Workspace,
            "personalization" | "experience-adaptive" | "experience-hud_order" | "experience-bars" | "experience-mini" | "widget-temp" | "widget-score" | "hud-position-panel" | "hud-glass-tint-slider" | "hud-glass-reflection-slider" => Self::Hud,
            _ if key.starts_with("glass-") || key.starts_with("opacity-") => Self::Glass,
            _ => Self::Themes,
        }
    }
}

pub(crate) fn tabs(s:&State,p:Palette)->El {
    let mut bar=crate::settings_nav::tab_bar(p).key("appearance-tabs");
    for (tab,key,title) in [
        (Tab::Themes,"browse-theme-catalogue","Themes"),
        (Tab::Glass,"appearance-glass","Glass"),
        (Tab::Workspace,"appearance-workspace-tab","Workspace"),
        (Tab::Hud,"browse-hud-appearance","HUD")
    ] {
        let active=s.experience.appearance_tab==tab;
        bar=bar.child(crate::settings_nav::tab(p,title,active).min_w(0.).key(key)
            .on_press(move |s:&mut State,tx:&mut Tx|{
                s.experience.appearance_tab=tab;
                tx.scroll_to_instant("appearance-page",0.,0.);
                tx.instant();
            }));
    }
    bar
}

// Notification appearance is a global app preference, not a device profile.
impl Experience {
    pub(crate) fn toast_style(&self) -> u64 {
        self.prefs["default"]["toast_style"].as_u64().filter(|style| *style <= 2).unwrap_or(0)
    }

    fn set_toast_style(&mut self, style: u64, live: bool) {
        if style <= 2 {
            self.toast_preference_drag=None;
            self.prefs["default"]["toast_style"] = serde_json::json!(style);
            self.save(live);
        }
    }

    pub(crate) fn toast_options(&self) -> crate::action_feedback::ToastOptions {
        use crate::action_feedback::ToastOptions;
        let prefs = &self.prefs["default"];
        let defaults = ToastOptions::DEFAULT;
        let integer = |key: &str, min: u8, max: u8, default: u8| {
            prefs[key].as_u64().filter(|v| *v >= u64::from(min) && *v <= u64::from(max))
                .map(|v| v as u8).unwrap_or(default)
        };
        ToastOptions {
            style: self.toast_style(),
            advanced: prefs["toast_advanced"].as_bool().unwrap_or(defaults.advanced),
            placement: crate::action_feedback::ToastPlacement::from_pref(prefs["toast_placement"].as_u64().unwrap_or(0)),
            opacity: integer("toast_opacity",0,45,defaults.opacity),
            blur: integer("toast_blur",0,30,defaults.blur),
            reflection: integer("toast_reflection",0,100,defaults.reflection),
            width: integer("toast_width",0,100,defaults.width),
            duration: integer("toast_duration",2,15,defaults.duration),
            accent: prefs["toast_accent"].as_bool().unwrap_or(defaults.accent),
        }
    }

    pub(crate) fn island_options(&self) -> crate::action_feedback::ToastOptions {
        use crate::action_feedback::ToastOptions;
        // Existing installations used regular toast settings for the island.
        // Preserve that look by reading the old values until the first owned
        // island setting change freezes them into the independent scope.
        let fallback=self.toast_options();
        let prefs=&self.prefs["default"];
        let integer=|key:&str,min:u8,max:u8,default:u8|prefs[key].as_u64()
            .filter(|v|*v>=u64::from(min)&&*v<=u64::from(max)).map(|v|v as u8).unwrap_or(default);
        ToastOptions {
            style:prefs["island_style"].as_u64().filter(|v|*v<=2).unwrap_or(1),
            advanced:prefs["island_advanced"].as_bool().unwrap_or(fallback.advanced),
            opacity:integer("island_opacity",0,45,fallback.opacity),
            blur:integer("island_blur",0,30,fallback.blur),
            reflection:integer("island_reflection",0,100,fallback.reflection),
            width:integer("island_width",0,100,fallback.width),
            duration:integer("island_duration",2,15,fallback.duration),
            accent:prefs["island_accent"].as_bool().unwrap_or(fallback.accent),
            placement:fallback.placement,
        }
    }

    pub(crate) fn active_toast_options(&self) -> crate::action_feedback::ToastOptions {
        let regular=self.toast_options();
        if regular.placement==crate::action_feedback::ToastPlacement::DynamicIsland {self.island_options()} else {regular}
    }

    fn write_island_options(&mut self, options:crate::action_feedback::ToastOptions) {
        use serde_json::json;
        for (key,value) in [
            ("island_style",json!(options.style)),("island_advanced",json!(options.advanced)),
            ("island_opacity",json!(options.opacity)),("island_blur",json!(options.blur)),
            ("island_reflection",json!(options.reflection)),("island_width",json!(options.width)),
            ("island_duration",json!(options.duration)),("island_accent",json!(options.accent)),
        ] {self.prefs["default"][key]=value;}
    }

    fn toast_preview_options(&self) -> crate::action_feedback::ToastOptions {
        let mut opts=self.active_toast_options();
        if let Some((key,value))=self.toast_preference_drag {
            match key {
                "toast_opacity"|"island_opacity"=>opts.opacity=value, "toast_blur"|"island_blur"=>opts.blur=value,
                "toast_reflection"|"island_reflection"=>opts.reflection=value, "toast_width"|"island_width"=>opts.width=value,
                "toast_duration"|"island_duration"=>opts.duration=value, _=>{},
            }
        }
        opts
    }

    fn toast_preference_gesture(&mut self, key: &'static str, phase: Phase, cancelled: bool, next: Option<u8>, live: bool) {
        if cancelled { self.toast_preference_drag=None; return; }
        match phase {
            Phase::Down => self.toast_preference_drag=next.map(|v|(key,v)),
            Phase::Move if self.toast_preference_drag.is_some_and(|(k,_)|k==key) => {
                if let Some(v)=next {self.toast_preference_drag=Some((key,v));}
            }
            Phase::Up if self.toast_preference_drag.is_some_and(|(k,_)|k==key) => {
                self.toast_preference_drag=None;
                if let Some(v)=next {self.set_toast_pref(key,serde_json::json!(v),live);}
            }
            _=>{},
        }
    }

    fn set_toast_pref(&mut self, key: &'static str, value: serde_json::Value, live: bool) {
        self.toast_preference_drag=None;
        if self.prefs["default"][key] != value {
            // First island edit, entering, or leaving an older island session:
            // capture all effective options before modifying the shared prefs.
            if key.starts_with("island_") || (key=="toast_placement" &&
                (value.as_u64()==Some(6) || self.toast_options().placement==crate::action_feedback::ToastPlacement::DynamicIsland)) {
                let old=self.island_options();
                self.write_island_options(old);
            }
            self.prefs["default"][key] = value;
            self.save(live);
        }
    }

    fn reset_toasts(&mut self, live: bool) {
        self.toast_preference_drag=None;
        if self.toast_options().placement==crate::action_feedback::ToastPlacement::DynamicIsland {
            self.write_island_options(crate::action_feedback::ToastOptions {
                style:1,..crate::action_feedback::ToastOptions::DEFAULT
            });
        } else if let Some(scope) = self.prefs.get_mut("default").and_then(serde_json::Value::as_object_mut) {
            for key in ["toast_style", "toast_advanced", "toast_opacity", "toast_blur", "toast_reflection",
                "toast_width", "toast_duration", "toast_accent"] {scope.remove(key);}
        }
        self.save(live);
    }
}

#[derive(Clone, Copy)]
enum ToastAxis { Opacity, Blur, Reflection, Width, Duration }
impl ToastAxis {
    fn spec(self) -> (&'static str, &'static str, u8, u8, &'static str) {
        match self {
            Self::Opacity => ("toast_opacity","Surface opacity",0,45,"%"),
            Self::Blur => ("toast_blur","Backdrop blur",0,30," px"),
            Self::Reflection => ("toast_reflection","Edge reflections",0,100,"%"),
            Self::Width => ("toast_width","Extra width",0,100,"%"),
            Self::Duration => ("toast_duration","Display time",2,15," s"),
        }
    }
    fn value(self, options: crate::action_feedback::ToastOptions) -> u8 {
        match self {
            Self::Opacity => options.opacity, Self::Blur => options.blur,
            Self::Reflection => options.reflection, Self::Width => options.width,
            Self::Duration => options.duration,
        }
    }
}

fn toast_option_slider(s: &State, p: Palette, axis: ToastAxis) -> El {
    let (key, title, min, max, unit) = axis.spec();
    let island=s.experience.active_toast_options().placement==crate::action_feedback::ToastPlacement::DynamicIsland;
    let pref=if island {match axis {
        ToastAxis::Opacity=>"island_opacity",ToastAxis::Blur=>"island_blur",
        ToastAxis::Reflection=>"island_reflection",ToastAxis::Width=>"island_width",
        ToastAxis::Duration=>"island_duration",
    }} else {key};
    let value = axis.value(s.experience.toast_preview_options());
    let (header, slider) = appearance_slider(p,&format!("{}-slider",key.replace('_',"-")),title,
        &format!("{value}{unit}"), f32::from(value-min)/f32::from(max-min),
        "Drag to adjust; arrow keys adjust by one. Home and End select the bounds.");
    col().key(format!("toast-axis-{key}")).gap(2.).w_full()
        .child(header)
        .child(slider.on_key(move |s: &mut State,event: &KeyEvent,tx: &mut Tx| {
            let current = u64::from(axis.value(s.experience.active_toast_options()));
            let Some(next) = percent_key(event,current,u64::from(min),u64::from(max)) else { return false; };
            s.experience.set_toast_pref(pref,serde_json::json!(next),s.live_launch);
            tx.instant();
            true
        }).on_drag(move |s: &mut State,d: &mut Drag,tx: &mut Tx| {
            let value=drag_fraction(d).map(|f|min+(f*f32::from(max-min)).round() as u8);
            s.experience.toast_preference_gesture(pref,d.phase,d.cancelled(),value,s.live_launch);
            tx.instant();
        }))
}

pub(crate) fn toast_style(s: &State, p: Palette) -> El {
    let options = s.experience.active_toast_options();
    let selected = options.style;
    let island = options.placement == crate::action_feedback::ToastPlacement::DynamicIsland;
    let preview = s.experience.toast_preview_options();
    let changed = options != (crate::action_feedback::ToastOptions {
        style:if island {1}else{0}, placement:options.placement,..crate::action_feedback::ToastOptions::DEFAULT
    });
    let mut modes = row().w_full().min_w(0.).flex_wrap().gap(3.);
    for (advanced,title) in [(false,"Simple"),(true,"Advanced")] {
        let active = options.advanced == advanced;
        modes = modes.child(crate::interactive_feedback(
            crate::settings_nav::selection_face(el().key(if advanced {"toast-mode-advanced"} else {"toast-mode-simple"})
                .role("button").label(format!("Notification mode: {title}"))
                .checked(active).focusable(true).h(30.).px(12.).radius(7.).center()
                .child(label(title,12.,if active {650.} else {500.},TEXT)),p,active),p.primary,true)
            .on_press(move |s:&mut State| s.experience.set_toast_pref(if island {"island_advanced"}else{"toast_advanced"},serde_json::json!(advanced),s.live_launch)));
    }
    let mut styles = row().w_full().min_w(0.).flex_wrap().gap(3.);
    for (style, title) in [(0, "Compact"), (1, "Clear glass"), (2, "Solid")] {
        let active = selected == style;
        styles = styles.child(crate::interactive_feedback(
            crate::settings_nav::selection_face(el().key(format!("toast-style-{style}"))
                .role("button").label(format!("Toast style: {title}"))
                .checked(active).focusable(true).h(30.).px(12.).radius(7.).center()
                .child(label(title, 12., if active { 650. } else { 500. }, TEXT)),p,active),
            p.primary, true,
        ).on_press(move |s: &mut State| if island {s.experience.set_toast_pref("island_style",serde_json::json!(style),s.live_launch)} else {s.experience.set_toast_style(style,s.live_launch)}));
    }
    let mut positions = row().key("toast-placement").w_full().min_w(0.).flex_wrap().gap(3.);
    for placement in crate::action_feedback::ToastPlacement::ALL {
        let active = options.placement == placement;
        positions = positions.child(crate::interactive_feedback(
            crate::settings_nav::selection_face(el().key(format!("toast-placement-{}",placement as u8))
                .role("button").label(format!("Notification placement: {}",placement.title()))
                .checked(active).focusable(true).h(30.).px(12.).radius(7.).center()
                .child(label(placement.title(),12.,if active {650.} else {500.},TEXT)),p,active),p.primary,true)
            .on_press(move |s:&mut State| s.experience.set_toast_pref("toast_placement",serde_json::json!(placement as u8),s.live_launch)));
    }
    let mut card = panel(p).key("appearance-toast-style").w_full().padding(16.).gap(8.)
        .child(row().w_full().center_y().gap(6.)
            .child(label(if island {"Dynamic Island style"}else{"Toast style"}, 16., 600., TEXT).wrap())
            .child(el().grow(1.).min_w(0.))
            .child(crate::interactive_feedback(
                el().key("toast-style-reset").role("button").label("Reset notification appearance")
                    .focusable(changed).aria_disabled(!changed).disabled(!changed)
                    .h(30.).px(10.).radius(10.).center().fill(ca(0xffffff, 0.06))
                    .child(label("Reset", 11.5, 550., if !changed { DIM } else { p.secondary })),
                p.secondary, changed,
            ).on_press(|s: &mut State| s.experience.reset_toasts(s.live_launch))))
        // Keep the material choices near the top for existing compact windows
        // and the Settings search destination.
        .child(styles)
        .child(label("Notification mode",13.,600.,TEXT))
        .child(modes)
        .child(label(if options.advanced {
            "Detailed state and receipt number when available. Customize the appearance below."
        } else {
            "Short, everyday messages. Unconfirmed requests and errors remain visible."
        },11.,450.,MUTED).wrap())
        .child(label("Placement",13.,600.,TEXT))
        .child(positions)
        .child(label("Material preview",11.,550.,MUTED))
        .child(if island {crate::dynamic_island::sample(p,preview)} else {crate::action_feedback::toast_sample(p,preview)});
    if island {
        card=card.child(label("Dynamic Island expands inside the top toolbar without adding height. Its appearance and notification mode are saved separately from regular toasts.",11.,450.,MUTED)
            .key("toast-island-note").wrap());
    }
    if options.advanced {
        for axis in [ToastAxis::Opacity,ToastAxis::Blur,ToastAxis::Reflection,ToastAxis::Width,ToastAxis::Duration] {
            if selected == 2 && matches!(axis,ToastAxis::Opacity | ToastAxis::Blur | ToastAxis::Reflection) { continue; }
            card = card.child(toast_option_slider(s,p,axis));
        }
        let active = options.accent;
        card = card.child(crate::interactive_feedback(
            crate::settings_nav::selection_face(row().key("toast-accent-toggle").role("button")
                .label("Notification status marker").checked(active).focusable(true)
                .h(30.).px(10.).radius(7.).center_y().gap(5.)
                .child(label("Status marker",12.,550.,TEXT)).child(el().grow(1.))
                .child(label(if active {"On"} else {"Off"},12.,550.,MUTED)),
                p,active),p.primary,true)
            .on_press(move |s:&mut State| s.experience.set_toast_pref(if island {"island_accent"}else{"toast_accent"},serde_json::json!(!active),s.live_launch)))
            .child(label("Warnings stay visible for at least 7 seconds. Pending requests stay until resolved.",11.,450.,MUTED).key("toast-timing-note").wrap());
    }
    card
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
pub(crate) fn reset_theme(s:&mut State) {
    s.select_theme(0);
    let x=&mut s.experience;
    x.accent=None;
    if let Some(profile)=x.prefs.get_mut(&x.key).and_then(serde_json::Value::as_object_mut) {
        for field in ["accent","ambient","atmosphere","density","gradient","look","reward"] {
            profile.remove(field);
        }
    }
    x.save(s.live_launch);
    set_glass(s,crate::glass_surface_candidate::Glass::DEFAULT);
    set_hud_glass(s,crate::glass_surface_candidate::HudGlass::DEFAULT);
}

pub(crate) fn set_glass(s: &mut State, glass: crate::glass_surface_candidate::Glass) {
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
    let tint=material_label(s.glass,1);
    let light=material_label(s.glass,2);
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

fn material_label(glass: crate::glass_surface_candidate::Glass, axis: usize) -> String {
    match (axis,glass.level(axis)) {
        (0,_) => format!("{} px",glass.value(axis)),
        (1,Some(i)) => ["Clear","Smoked","Dark"][i as usize].into(),
        (2,Some(i)) => ["Matte","Satin","Gloss"][i as usize].into(),
        _ => format!("{}%",glass.value(axis)),
    }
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
                .child(label("Glass and refraction", 16., 650., TEXT))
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
                            .fill(p.inset_surface()),
                        p.secondary,
                        true,
                    )
                    .on_press(|s: &mut State| {
                        set_glass(s, crate::glass_surface_candidate::Glass::DEFAULT)
                    })
                    .child(label("Reset glass", 11., 600., p.secondary)),
                ),
        );
    for (axis, (key, title)) in [
        ("blur", "Backdrop blur"), ("tint", "Glass tint"), ("light", "Reflections"), ("refraction","Refraction"),
    ].into_iter().enumerate() {
        let max = crate::glass_surface_candidate::Glass::MAX[axis];
        let current = s.glass.value(axis);
        let label = if axis == 0 { format!("{current} px") } else { format!("{current}%") };
        let (header,slider)=appearance_slider(p,&format!("glass-{key}-slider"),title,&label,
            f32::from(current)/f32::from(max),"Arrow keys adjust by one. Home and End select the limits.");
        card=card.child(header).child(slider
            .on_key(move |s:&mut State,event:&KeyEvent,tx:&mut Tx| {
                let current = u64::from(s.glass.value(axis));
                let Some(next)=percent_key(event,current,0,u64::from(max)) else {return false;};
                if s.glass_drag_start.is_none() && next!=current {
                    set_glass(s,s.glass.with_value(axis,next as u8)); tx.instant();
                }
                true
            })
            .on_drag(move |s:&mut State,d:&mut Drag,tx:&mut Tx| {
                let value=drag_fraction(d).map(|v|(v*f32::from(max)).round() as u8);
                match d.phase {
                    Phase::Down if value.is_some() => { s.glass_drag_start=Some((axis,s.glass)); s.glass=s.glass.with_value(axis,value.unwrap()); }
                    Phase::Move if s.glass_drag_start.is_some_and(|(a,_)|a==axis) => {
                        if let Some(value)=value { s.glass=s.glass.with_value(axis,value); }
                    }
                    Phase::Up if s.glass_drag_start.is_some_and(|(a,_)|a==axis) => {
                        let (_,start)=s.glass_drag_start.take().unwrap();
                        if d.cancelled() || value.is_none() {s.glass=start;}
                        else {set_glass(s,s.glass.with_value(axis,value.unwrap()));}
                    }
                    _=>return,
                }
                tx.instant();
            }));
    }
    let unlocked_materials: Vec<usize> = (0..crate::unlockables::MATERIALS.len())
        .filter(|&i| crate::unlockables::is_unlocked(&s.experience, &format!("material-{i}")))
        .collect();
    if !unlocked_materials.is_empty() {
        let mut mats = row().w_full().min_w(0.).gap(6.).flex_wrap();
        for i in unlocked_materials {
            let v = crate::unlockables::MATERIALS[i].1;
            mats = mats.child(crate::experience::chip(p, crate::unlockables::MATERIALS[i].0)
                .key(format!("material-unlock-{i}"))
                .on_press(move |state: &mut State| {
                    let glass = crate::glass_surface_candidate::Glass::DEFAULT
                        .with_value(0, v[0]).with_value(1, v[1]).with_value(2, v[2]).with_value(3, v[3]);
                    set_glass(state, glass);
                }));
        }
        card = card.child(label("Unlocked materials — tap to apply", 11.5, 500., MUTED)).child(mats);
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

#[derive(Clone, Copy)]
pub(crate) struct PreferenceRange {
    field: &'static str,
    min: u64,
    max: u64,
    presets: [u64;3],
}

impl PreferenceRange {
    pub const TEMP: Self = Self { field:"temp", min:26, max:38, presets:[34,26,38] };
    pub const SCORE: Self = Self { field:"score", min:90, max:108, presets:[100,90,108] };
    pub const SPACING: Self = Self { field:"spacing", min:8, max:18, presets:[18,8,12] };
    const SCALE: Self = Self { field:"scale", min:crate::layout_editor::WORKSPACE_SCALE_MIN,
        max:crate::layout_editor::WORKSPACE_SCALE_MAX, presets:[100;3] };

    pub fn value(self, x:&Experience) -> u64 {
        let raw=x.setting(self.field);
        if (self.min..=self.max).contains(&raw) { raw }
        else { self.presets.get(raw as usize).copied().unwrap_or(self.presets[0]) }
    }

    fn encode(self,value:u64) -> serde_json::Value {
        let level=self.presets.iter().position(|v| *v==value).filter(|_|self.field!="scale");
        serde_json::json!(level.map_or(value,|i|i as u64))
    }

    pub fn slider(self, p:Palette, x:&Experience, key:&str, title:&str, unit:&str) -> El {
        let current=self.value(x);
        let (header,track)=appearance_slider(p,key,title,&format!("{current}{unit}"),
            (current-self.min) as f32/(self.max-self.min) as f32,
            &format!("{} to {}{unit}. Arrow keys adjust by one. Home and End select the limits.",self.min,self.max));
        col().gap(3.).w_full().min_w(0.).child(header).child(track
            .on_key(move |s:&mut State,event:&KeyEvent,tx:&mut Tx| {
                if matches!(self.field, "temp" | "score") { s.hud_edit_preview(tx); }
                let current=self.value(&s.experience);
                let Some(next)=percent_key(event,current,self.min,self.max) else{return false;};
                if next!=current && s.experience.inline_preference_drag.is_none(){
                    set_workspace_value(s,self.field,self.encode(next)); tx.instant();
                }
                true
            })
            .on_drag(move |s:&mut State,d:&mut Drag,tx:&mut Tx| {
                if matches!(self.field, "temp" | "score") && d.phase == Phase::Down { s.hud_edit_preview(tx); }
                let value=drag_fraction(d).map(|f|self.encode(self.min+(f*(self.max-self.min) as f32).round() as u64));
                workspace_drag(s,self.field,d,value); tx.instant();
            }))
    }
}

pub(crate) fn workspace(s:&State,p:Palette)->El {
    let x=&s.experience;
    panel(p).key("appearance-workspace").w_full().min_w(0.).padding(16.).gap(7.)
        .child(row().w_full().center_y().gap(6.).flex_wrap()
            .child(label("Workspace",16.,650.,TEXT)).child(el().grow(1.).min_w(0.))
            .child(crate::interactive_feedback(el().key("appearance-scale-reset").role("button").label("Reset interface scale")
                .h(26.).radius(8.).px(8.).center().focusable(true).fill(p.inset_surface()),p.secondary,true)
                .on_press(|s:&mut State|s.experience.reset_workspace_scale(s.live_launch))
                .child(label("Reset scale",11.,600.,p.secondary))))
        .child(PreferenceRange::SCALE.slider(p,x,"appearance-workspace-scale","Interface scale","%"))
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
        ).on_press(move |s: &mut State, tx: &mut Tx| { s.hud_edit_preview(tx); let next=s.hud_glass.with_style(glass); set_hud_glass(s,next); })
            .child(label(name, 12., if active {650.}else{550.}, TEXT).wrap()));
    }
    let mut card = panel(p).key("hud-glass-material").w_full().padding(16.).gap(8.)
        .child(label("Floating HUD glass", 16., 600., TEXT))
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
                    s.hud_edit_preview(tx);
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
                            s.hud_edit_preview(tx);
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
                "Windows blur unavailable."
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
                .fill(ca(0xffffff,if requested {0.14} else {0.035}))
                .border(1.,ca(0xffffff,if requested {0.42} else {0.12})),
            p.secondary,native_available)
            .on_press(move |s:&mut State| {
                if native_available {
                    let next=HudGlass {native_blur_requested:!s.hud_glass.native_blur_requested,..s.hud_glass};
                    set_hud_glass(s,next);
                }
            })
            .child(label(if !native_available {"Unavailable"} else if requested {"Requested"} else {"Off"},
                11.,600.,if requested && native_available {p.secondary} else {MUTED}))))
        .child(label("Simulated glass when Windows blur is unavailable.", 10.5, 400., DIM).wrap());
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
        .child(label("Drag the HUD to switch monitors.",11.,400.,MUTED).wrap())
        .child(label(format!("Placement: {}",requested.anchor.label()),12.,600.,TEXT).wrap())
        .child(mono(readback,12.,p.secondary).wrap());
    let mut grid=col().w_full().gap(5.);
    for anchors in HudPlacementAnchor::ALL.chunks(3) {
        let mut line=row().w_full().gap(5.);
        for &anchor in anchors {
            line=line.child(position_button(p,format!("hud-anchor-{}",anchor.id()),anchor.label(),requested.anchor==anchor,true)
                .on_press(move|s:&mut State,tx:&mut Tx|{
                    s.hud_edit_preview(tx);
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
    fn workspace_scale_slider_uses_existing_scale_bounds() {
        let mut rt=Runtime::new(State::default(),|s:&State,_:&mut Cx<State>|workspace(s,crate::palette::THEMES[0]),
            (320.,340.),Env::new(true,1.));rt.frame(0.);
        rt.focus_by_role("slider","Interface scale");
        key(&mut rt,Key::Home);
        assert_eq!(rt.state.experience.workspace_scale_percent(),25);
        key(&mut rt,Key::Right);
        assert_eq!(rt.state.experience.workspace_scale_percent(),26);
        key(&mut rt,Key::End);
        assert_eq!(rt.state.experience.workspace_scale_percent(),250);
        rt.click("appearance-scale-reset");rt.frame(0.2);
        assert_eq!(rt.state.experience.workspace_scale_percent(),100);
        let saved=rt.state.experience.prefs.clone();
        rt.update(|s,_|s.experience.begin_layout());rt.frame(0.3);
        rt.focus_by_role("slider","Interface scale");
        key(&mut rt,Key::Home);
        assert_eq!(rt.state.experience.workspace_scale_percent(),25);
        rt.update(|s,_|s.experience.finish_layout(false,false));rt.frame(0.4);
        assert_eq!(rt.state.experience.prefs,saved);
        assert_eq!(rt.state.bridge.pending_count(),0);
    }

    #[test]
    fn hud_material_keyboard_settings_are_independent() {
        let mut rt = Runtime::new(State::default(), |s: &State, _: &mut Cx<State>|
            hud_material(s, crate::palette::THEMES[0], 360.),
            (360., 720.), Env::new(true, 1.));
        rt.frame(0.);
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
        assert_eq!(rt.state.experience.setting("atmosphere"), 100);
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
        for (i,(key,name)) in [(Key::Home,"Clear"),(Key::Right,"1%"),(Key::End,"100%")].into_iter().enumerate() {
            rt.key(KeyEvent{key,mods:Mods::NONE});rt.frame(0.1+i as f64*0.1);
            assert_eq!((rt.state.glass.tint()*100.).round() as u8,[0,1,100][i]);
            assert!(sample_label(&rt).contains(name));
        }
        rt.focus_by_role("slider","Reflections");
        rt.key(KeyEvent{key:Key::Home,mods:Mods::NONE});rt.frame(0.5);
        assert!(sample_label(&rt).contains("Matte"));
        rt.key(KeyEvent{key:Key::End,mods:Mods::NONE});rt.frame(0.6);
        assert!(sample_label(&rt).contains("Gloss"));
        let [x,y,w,h]=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("glass-blur-slider")).unwrap().rect;
        rt.pointer_down(x+w*0.9,y+h/2.);rt.frame(0.7);
        assert!(sample_label(&rt).contains("23 pixel blur"));
        rt.cancel_pointer();rt.frame(0.7);
        assert_eq!(rt.state.glass.sigma(),crate::glass_surface_candidate::Glass::DEFAULT.sigma());
        rt.pointer_down(x+w*0.9,y+h/2.);rt.pointer_up(x+w*0.9,y+h/2.);rt.frame(0.7);
        assert!(sample_label(&rt).contains("23 pixel blur"));
        rt.click("glass-reset");rt.frame(0.8);
        assert_eq!(rt.state.glass,crate::glass_surface_candidate::Glass::DEFAULT);
        assert!(sample_label(&rt).contains("Clear"));
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
}

#[cfg(test)]
mod toast_style_tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn advanced_toasts_options_are_global_bounded_and_reset_without_clobbering_other_preferences() {
        let mut rt = Runtime::new(State::default(),
            |s: &State, _: &mut rune::Cx<State>| toast_style(s, crate::palette::THEMES[0]),
            (480., 1040.), Env::new(true,1.));
        rt.frame(0.);
        assert!(rt.find("toast-preview").is_some());
        assert!(rt.find("toast-opacity-slider").is_none());
        rt.click("toast-placement-5");
        rt.frame(0.1);
        assert_eq!(rt.state.experience.toast_options().placement,crate::action_feedback::ToastPlacement::BottomRight);
        rt.click("toast-mode-advanced");
        rt.frame(0.2);
        assert!(rt.state.experience.toast_options().advanced);
        assert!(rt.find("toast-opacity-slider").is_some());
        rt.click("toast-style-2");
        rt.frame(0.21);
        assert!(rt.find("toast-opacity-slider").is_none());
        rt.click("toast-placement-6");
        rt.frame(0.22);
        assert!(rt.find("toast-opacity-slider").is_some(),"Island defaults to clear even when regular style is solid");
        assert_eq!(rt.state.experience.island_options().style,1);
        assert_eq!(rt.state.experience.toast_options().style,2);
        assert!(rt.find("toast-island-note").is_some());
        rt.click("toast-style-2");
        rt.frame(0.23);
        assert_eq!(rt.state.experience.island_options().style,2);
        assert!(rt.find("toast-opacity-slider").is_none());
        rt.click("toast-style-1");
        rt.frame(0.24);
        rt.click("toast-opacity-slider");
        rt.key(rune::KeyEvent { key: rune::Key::Home, mods: rune::Mods::NONE });
        rt.frame(0.3);
        assert_eq!(rt.state.experience.island_options().opacity, 0);
        rt.click("toast-duration-slider");
        rt.key(rune::KeyEvent { key: rune::Key::End, mods: rune::Mods::NONE });
        rt.frame(0.4);
        assert_eq!(rt.state.experience.island_options().duration,15);
        rt.click("toast-accent-toggle");
        rt.frame(0.5);
        assert!(!rt.state.experience.island_options().accent);
        rt.click("toast-mode-simple");
        rt.frame(0.6);
        assert!(!rt.state.experience.island_options().advanced);
        assert_eq!(rt.state.experience.island_options().duration,15);
        let old = rt.state.experience.island_options();
        let old_regular = rt.state.experience.toast_options();
        assert_eq!(old_regular.opacity,12);
        assert_eq!(old_regular.duration,4);
        assert!(old_regular.advanced && old_regular.accent);
        let bytes=serde_json::to_vec(&rt.state.experience.prefs).unwrap();
        rt.state.experience.prefs = serde_json::from_slice(&bytes).unwrap();
        rt.state.experience.key="device:fixture".into();
        assert_eq!(rt.state.experience.island_options(),old);
        rt.state.experience.prefs["default"]["unrelated"]=serde_json::json!("retained");
        rt.click("toast-style-reset");
        rt.frame(0.7);
        assert_eq!(rt.state.experience.island_options(),crate::action_feedback::ToastOptions {
            style:1,placement:crate::action_feedback::ToastPlacement::DynamicIsland,..crate::action_feedback::ToastOptions::DEFAULT
        });
        assert_eq!(rt.state.experience.toast_options(),old_regular);
        rt.click("toast-placement-0");
        rt.frame(0.8);
        rt.click("toast-style-reset");
        rt.frame(0.9);
        assert_eq!(rt.state.experience.toast_options(),crate::action_feedback::ToastOptions::DEFAULT);
        assert_eq!(rt.state.experience.prefs["default"]["unrelated"],"retained");
        rt.state.experience.prefs["default"]["toast_opacity"]=serde_json::json!(999);
        rt.state.experience.prefs["default"]["toast_duration"]=serde_json::json!("long");
        assert_eq!(rt.state.experience.toast_options(),crate::action_feedback::ToastOptions::DEFAULT);
        assert_eq!(rt.state.bridge.pending_count(),0);
    }

    #[test]
    fn island_toast_fallback_freezes_shared_legacy_settings_and_stays_independent() {
        use crate::action_feedback::{ToastOptions,ToastPlacement};
        let mut x=State::default().experience;
        x.prefs["default"]=serde_json::json!({"toast_placement":6,"toast_style":2,
            "toast_advanced":true,"toast_opacity":25,"toast_width":75,"toast_duration":12,"toast_accent":false});
        let migrated=x.island_options();
        assert_eq!(x.active_toast_options(),migrated);
        assert_eq!(migrated.style,1);
        assert_eq!(migrated.opacity,25);
        assert_eq!(migrated.width,75);
        assert_eq!(migrated.duration,12);
        assert!(migrated.advanced && !migrated.accent);
        let before=x.prefs.clone();
        x.toast_preference_gesture("island_width",Phase::Down,false,Some(33),false);
        x.toast_preference_gesture("island_width",Phase::Move,false,Some(44),false);
        assert_eq!(x.toast_preview_options().width,44);
        assert_eq!(x.prefs,before);
        x.toast_preference_gesture("island_width",Phase::Up,false,Some(50),false);
        assert_eq!(x.island_options().width,50);
        assert_eq!(x.toast_options().width,75);
        assert_eq!(x.prefs["default"]["island_opacity"],25);
        x.set_toast_pref("toast_placement",serde_json::json!(0),false);
        x.set_toast_pref("toast_opacity",serde_json::json!(0),false);
        x.set_toast_pref("toast_duration",serde_json::json!(4),false);
        assert_eq!(x.active_toast_options().opacity,0);
        assert_eq!(x.island_options().opacity,25);
        assert_eq!(x.island_options().duration,12);
        x.set_toast_pref("toast_placement",serde_json::json!(6),false);
        x.reset_toasts(false);
        assert_eq!(x.active_toast_options(),ToastOptions {style:1,placement:ToastPlacement::DynamicIsland,..ToastOptions::DEFAULT});
        assert_eq!(x.toast_options().style,2);
        assert_eq!(x.toast_options().opacity,0);
        assert_eq!(x.toast_options().width,75);
    }

    #[test]
    fn toast_drag_preview_is_live_and_never_persists_before_release() {
        let mut x=State::default().experience;
        let saved=x.prefs.clone();
        x.toast_preference_gesture("toast_opacity",Phase::Down,false,Some(30),false);
        x.toast_preference_gesture("toast_opacity",Phase::Move,false,Some(35),false);
        assert_eq!(x.toast_preview_options().opacity,35);
        assert_eq!(x.toast_options().opacity,12);
        assert_eq!(x.prefs,saved);
        x.toast_preference_gesture("toast_opacity",Phase::Up,true,Some(40),false);
        assert_eq!(x.toast_preview_options().opacity,12);
        assert_eq!(x.prefs,saved);
        x.toast_preference_gesture("toast_opacity",Phase::Down,false,Some(30),false);
        x.toast_preference_gesture("toast_opacity",Phase::Up,false,Some(40),false);
        assert_eq!(x.toast_options().opacity,40);
        assert_eq!(x.toast_preview_options().opacity,40);
    }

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
