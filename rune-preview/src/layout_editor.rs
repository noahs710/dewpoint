use crate::{
    MUTED, Palette, State, TEXT, c, ca,
    experience::{Experience, chip},
    label,
};
use rune::{El, ScrollSpec, col, el, row};
use serde_json::{Value, json};

pub const WORKSPACE_SCALE_MIN: u64 = 25;
pub const WORKSPACE_SCALE_MAX: u64 = 250;
pub const WORKSPACE_SCALE_DEFAULT: u64 = 100;
const WORKSPACE_SCALE_STEP: u64 = 1;

fn normalized_scale(value: &Value) -> u64 {
    value.as_u64()
        .filter(|n| (WORKSPACE_SCALE_MIN..=WORKSPACE_SCALE_MAX).contains(n))
        .unwrap_or(WORKSPACE_SCALE_DEFAULT)
}

pub const MODULES: [(&str, &str); 4] = [
    ("profiles_size", "Profiles"),
    ("target_size", "Target"),
    ("battery_size", "Battery"),
    ("lights_size", "Lights"),
];
const ARRANGEMENTS: [(&str, &str, &[&str]); 8] = [
    (
        "split",
        "Columns",
        &["Classic", "Equal", "Wide dial", "Wide cards"],
    ),
    ("curve_layout", "Library", &["Normal", "Slim", "Wide"]),
    ("profile_layout", "Slots", &["Auto", "Stacked"]),
    (
        "light_layout",
        "Lighting",
        &["Classic", "Equal", "Wide effects"],
    ),
    (
        "history_layout",
        "History",
        &["Classic", "Wide list", "Wide replay"],
    ),
    (
        "award_layout",
        "Badges",
        &["Three across", "Two across", "One across"],
    ),
    ("settings_layout", "Panels", &["Auto", "Stacked"]),
    ("theme_layout", "Swatches", &["Auto", "Large", "Full width"]),
];

pub fn arrangement(x: &Experience, page: usize) -> usize {
    ARRANGEMENTS.get(page).map_or(0, |(field, _, items)| {
        (x.setting(field) as usize).min(items.len() - 1)
    })
}
pub fn split(x: &Experience) -> f32 {
    match x.setting("column_percent") {
        n @ 40..=65 => n as f32 / 100.,
        _ => match arrangement(x, 0) {
            1 => 0.5,
            2 => 0.62,
            3 => 0.45,
            _ => 1.28 / 2.28,
        },
    }
}

fn deck_preview(p: Palette, x: &Experience) -> El {
    let ratio = split(x);
    let mut cards = col().gap(3.).grow(1. - ratio).h_full();
    for id in crate::studio::order(x) {
        let size = x.setting(MODULES[id].0);
        if size == 3 {
            continue;
        }
        cards = cards.child(
            el().radius(4.)
                .w_full()
                .grow(match size {
                    1 => 0.6,
                    2 => 1.6,
                    _ => 1.,
                })
                .fill(ca(
                    p.secondary,
                    if x.moving_card == Some(id) {
                        0.92
                    } else {
                        0.42
                    },
                )),
        );
    }
    let plot_height = match x.setting("plot") {
        1 => 7.,
        2 => 15.,
        3 => 21.,
        _ => 11.,
    };
    row()
        .key("layout-divider")
        .role("slider")
        .label("Control Deck column width")
        .focusable(true)
        .help("Drag or use the arrow keys to resize columns")
        .on_key(|s:&mut State, event:&rune::KeyEvent, tx:&mut rune::Tx| {
            let current=(split(&s.experience)*100.).round() as u64;
            let Some(next)=crate::appearance_controls::percent_key(event,current,40,65) else { return false; };
            s.experience.preview_layout("column_percent",json!(next));
            tx.instant();
            true
        })
        .w_full()
        .h(66.)
        .gap(4.)
        .padding(5.)
        .radius(10.)
        .fill(ca(p.base, 0.35))
        .border(1., ca(0xffffff, 0.10))
        .no_window_drag()
        .child(
            col()
                .grow(ratio)
                .h_full()
                .gap(3.)
                .child(
                    el().grow(1.)
                        .w_full()
                        .radius(5.)
                        .center()
                        .fill(ca(p.primary, 0.15))
                        .child(label(format!("{:.0}%", ratio * 100.), 12., 600., TEXT)),
                )
                .child(
                    el().w_full()
                        .h(plot_height)
                        .radius(4.)
                        .fill(ca(p.primary, 0.38)),
                ),
        )
        .child(el().h_full().w(4.).radius(2.).fill(c(p.primary)))
        .child(cards)
        .on_drag(|s: &mut State, d: &mut rune::Drag, tx: &mut rune::Tx| {
            if !d.cancelled() && d.w > 0. && d.x.is_finite() {
                let percent = (100. * d.x / d.w).round().clamp(40., 65.) as u64;
                s.experience
                    .preview_layout("column_percent", json!(percent));
                tx.instant();
            }
        })
}
const FIELDS: [&str; 10] = [
    "column_percent",
    "scale",
    "spacing",
    "split",
    "plot",
    "order",
    "profiles_size",
    "target_size",
    "battery_size",
    "lights_size",
];

impl Experience {
    pub fn layout_value(&self, field: &str) -> &Value {
        if field=="hud_order" && self.profile()[field].is_null() && self.profile()["order"].is_u64() {
            return &self.profile()["order"];
        }
        if let Some((key,name,value)) = &self.inline_preference_drag && key == &self.key && *name == field { return value; }
        self.layout
            .as_ref()
            .and_then(|v| v.get(field))
            .unwrap_or(&self.profile()[field])
    }
    pub fn preview_layout(&mut self, field: &str, value: Value) {
        if let Some(layout) = &mut self.layout {
            layout[field] = if field == "scale" { json!(normalized_scale(&value)) } else { value };
        }
    }
    pub fn finish_layout(&mut self, save: bool, live: bool) {
        self.moving_card = None;
        self.dashboard_drag = None;
        self.dashboard_module_rects = [None;4];
        self.inline_preference_drag = None;
        if let Some(Value::Object(values)) = self.layout.take()
            && save
        {
            if values.contains_key("order") && self.profile()["hud_order"].is_null() && self.profile()["order"].is_u64() {
                self.prefs[&self.key]["hud_order"]=self.profile()["order"].clone();
            }
            for (field, value) in values {
                let value = if field == "scale" { json!(normalized_scale(&value)) } else { value };
                self.prefs[&self.key][field] = value;
            }
            self.save(live);
        }
    }
    pub fn begin_layout(&mut self) {
        self.layout.get_or_insert_with(|| json!({}));
    }
    pub fn workspace_scale_percent(&self) -> u64 {
        normalized_scale(self.layout_value("scale"))
    }
    pub fn zoom(&self) -> f32 {
        self.workspace_scale_percent() as f32 / 100.
    }
    pub fn reset_workspace_scale(&mut self, live: bool) {
        let reset = json!(WORKSPACE_SCALE_DEFAULT);
        if self.layout.is_some() {
            self.preview_layout("scale", reset);
        } else {
            self.set("scale", reset, live);
        }
    }
    pub fn gutter(&self) -> f32 {
        crate::appearance_controls::PreferenceRange::SPACING.value(self) as f32
    }
}

pub fn enter(p: Palette, key: &'static str) -> El {
    chip(p, "Edit layout")
        .key(key)
        .help("Customize the workspace · Ctrl E")
        .on_press(|s: &mut State| s.experience.begin_layout())
}

fn option(p: Palette, x: &Experience, field: &'static str, name: &str, choices: &[&str]) -> El {
    let current = (x.setting(field) as usize).min(choices.len() - 1);
    let next = (current + 1) % choices.len();
    let control = chip(p, format!("{}  \u{203a}", choices[current]))
        .key(format!("layout-{field}"))
        .label(format!("{name}: {}. Choose next option", choices[current]))
        .help(format!("Available: {}", choices.join(", ")))
        .on_press(move |s: &mut State| {
            if field == "split" {
                s.experience.preview_layout("column_percent", json!(0));
            }
            s.experience.preview_layout(field, json!(next));
        });
    row().w_full().min_w(0.).center_y().gap(6.)
        .child(label(name.to_owned(), 12., 500., TEXT).grow(1.).min_w(0.).wrap())
        .child(control)
}

pub fn inspector(s: &State, p: Palette, nav: El) -> El {
    let x = &s.experience;
    let scale = x.workspace_scale_percent();
    let heading = |name: &str| col().w_full().gap(6.).pt(7.)
        .child(el().h(1.).w_full().fill(ca(0xffffff,0.09)))
        .child(label(name.to_owned(), 13., 650., TEXT));
    let mut tools = col()
        .gap(7.)
        .w_full()
        .scroll(ScrollSpec::default())
        .grow(1.)
        .min_h(0.)
        .child(heading("Workspace"))
        .child(label("Interface scale",12.,500.,MUTED))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    chip(p, "−")
                        .key("layout-smaller")
                        .label("Shrink interface")
                        .disabled(scale <= WORKSPACE_SCALE_MIN)
                        .aria_disabled(scale <= WORKSPACE_SCALE_MIN)
                        .focusable(scale > WORKSPACE_SCALE_MIN)
                        .on_press(|s: &mut State| {
                            let scale = s.experience.workspace_scale_percent();
                            s.experience.preview_layout("scale", json!(scale.saturating_sub(WORKSPACE_SCALE_STEP).max(WORKSPACE_SCALE_MIN)))
                        }),
                )
                .child(chip(p, format!("{scale}%"))
                    .key("layout-reset-scale")
                    .label(format!("Workspace scale {scale}%; reset to 100%"))
                    .help("Reset workspace scale to 100% (Ctrl+0)")
                    .on_press(|s: &mut State| s.experience.reset_workspace_scale(false)))
                .child(
                    chip(p, "+")
                        .key("layout-larger")
                        .label("Enlarge interface")
                        .disabled(scale >= WORKSPACE_SCALE_MAX)
                        .aria_disabled(scale >= WORKSPACE_SCALE_MAX)
                        .focusable(scale < WORKSPACE_SCALE_MAX)
                        .on_press(|s: &mut State| {
                            let scale = s.experience.workspace_scale_percent();
                            s.experience.preview_layout("scale", json!((scale + WORKSPACE_SCALE_STEP).min(WORKSPACE_SCALE_MAX)))
                        }),
                ),
        )
        .child(crate::appearance_controls::PreferenceRange::SPACING.slider(p,x,"layout-spacing","Spacing"," px"));
    let page = s.page.min(ARRANGEMENTS.len() - 1);
    let (key, name, options) = ARRANGEMENTS[page];
    tools = tools
        .child(heading(crate::NAV[page].1))
        .child(option(p, x, key, name, options));
    if s.page == 0 {
        tools = tools
            .child(deck_preview(p, x))
            .child(label("Drag the divider to resize columns.", 11., 500., MUTED).wrap())
            .child(option(
                p,
                x,
                "plot",
                "Chart",
                &["Auto", "Short", "Tall", "Expanded"],
            ));
        for (field, name) in MODULES {
            if x.setting(field) == 3 {
                tools = tools.child(
                    chip(p, format!("Show {name}"))
                        .key(format!("show-{field}"))
                        .on_press(move |s: &mut State| {
                            s.experience.preview_layout(field, json!(0))
                        }),
                );
            }
        }
    }
    tools = tools
        .child(
            chip(p, "Restore defaults")
                .key("layout-defaults")
                .on_press(|s: &mut State| {
                    for field in FIELDS
                        .into_iter()
                        .chain(ARRANGEMENTS.iter().skip(1).map(|v| v.0))
                    {
                        s.experience.preview_layout(
                            field,
                            if field == "order" {
                                json!([0, 1, 2, 3])
                            } else if field == "scale" {
                                json!(100)
                            } else {
                                json!(0)
                            },
                        )
                    }
                }),
        )
        .child(heading("Preview a page"))
        .child(nav);
    crate::glass_surface_candidate::chrome(p)
        .key("layout-editor")
        .w(220.)
        .h_full()
        .padding(12.)
        .gap(10.)
        .child(label("Customize layout", 18., 650., TEXT).wrap())
        .child(
            row()
                .gap(6.)
                .w_full()
                .child(
                    crate::interactive_feedback(
                        el().h(32.).grow(1.).radius(9.).center()
                            .role("button").label("Save layout").focusable(true)
                            .fill(c(p.primary))
                            .child(label("Save",12.,650.,crate::bound_pages::dashboard::button_ink(p.primary))),
                        p.primary, true)
                        .key("layout-save")
                        .on_press(|s: &mut State| s.experience.finish_layout(true, s.live_launch)),
                )
                .child(
                    chip(p, "Cancel")
                        .grow(1.)
                        .key("layout-cancel")
                        .on_press(|s: &mut State| s.experience.finish_layout(false, s.live_launch)),
                ),
        )
        .child(tools)
        .child(label("Preview · Esc to cancel", 11., 500., MUTED))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::{ConnStatus, Snapshot};
    use rune::{Env, Runtime};

    fn click(rt: &mut Runtime<State>, key: &str, time: &mut f64) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        *time += 0.1;
        rt.frame(*time);
    }

    #[test]
    fn workspace_scale_bounds_default_and_saved_json_roundtrip() {
        let mut state = State::from_preview_snapshot(Snapshot::default());
        let x = &mut state.experience;
        assert_eq!(x.zoom(), 1.0);
        for (value, zoom) in [(25, 0.25), (250, 2.5)] {
            x.begin_layout();
            x.preview_layout("scale", json!(value));
            assert_eq!(x.zoom(), zoom);
            x.finish_layout(true, false);
            let serialized = serde_json::to_vec(&x.prefs).unwrap();
            let loaded: Value = serde_json::from_slice(&serialized).unwrap();
            assert_eq!(loaded[&x.key]["scale"], json!(value));
            x.prefs = loaded;
            assert_eq!(x.zoom(), zoom);
        }
        x.begin_layout();
        x.reset_workspace_scale(false);
        assert_eq!(x.zoom(), 1.0);
        x.finish_layout(false, false);
        assert_eq!(x.zoom(), 2.5);
        x.reset_workspace_scale(false);
        assert_eq!(x.zoom(), 1.0);
        for invalid in [json!(0), json!(24), json!(251), json!(-1), json!("250"), json!(25.5), Value::Null] {
            x.prefs[&x.key]["scale"] = invalid.clone();
            assert_eq!(x.zoom(), 1.0);
            x.begin_layout();
            x.preview_layout("scale", invalid);
            assert_eq!(x.zoom(), 1.0);
            x.finish_layout(false, false);
        }
    }

    #[test]
    fn zoom_extremes_keep_real_workspace_scroll_and_reset_reachable() {
        for size in [(720., 520.), (1440., 900.)] {
            let mut rt = rune::App::new(crate::AppSpec {
                on_key: Some(crate::on_key),
                ..crate::AppSpec::new("Workspace zoom fixture", size, State::default, crate::view)
            }).headless_runtime(size, Env::new(true, 1.));
            rt.frame(0.);
            rt.update(|s, _| {
                s.experience.begin_layout();
                s.experience.preview_layout("scale", json!(250));
            });
            rt.frame(0.2);
            rt.frame(0.4);
            assert_eq!(rt.zoom(), 2.5);
            let elements = rt.elements();
            let canvas = elements.iter().find(|e| e.key.as_deref() == Some("workspace-scroll")).expect("scrollable minimum canvas");
            assert_eq!(canvas.scroll_axes, [true, true]);
            let save = elements.iter().find(|e| e.key.as_deref() == Some("layout-save")).unwrap();
            assert!(save.visible[2] > 0. && save.visible[3] > 0., "save still visible at {size:?}");
            assert!(elements.iter().any(|e| e.key.as_deref() == Some("layout-larger") && e.disabled));
            rt.key(rune::KeyEvent { key: rune::Key::Command('0'), mods: rune::Mods { cmd: true, ..Default::default() } });
            rt.frame(0.6);
            rt.frame(0.8);
            assert_eq!(rt.zoom(), 1.0);
            assert!(rt.state.experience.layout.is_some(), "reset is a draft within editor");
            assert!(rt.find("workspace-scroll").is_none());
            rt.update(|s, _| s.experience.preview_layout("scale", json!(25)));
            rt.frame(1.0);
            rt.frame(1.2);
            assert_eq!(rt.zoom(), 0.25);
            assert!(rt.find("workspace-scroll").is_none());
            assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("layout-smaller") && e.disabled));
            rt.click("layout-larger");
            rt.frame(1.4);
            assert_eq!(rt.state.experience.workspace_scale_percent(), 26);
            assert_eq!(rt.state.bridge.pending_count(), 0);
        }
    }

    #[test]
    fn layout_defaults_leave_appearance_alone() {
        let mut state = State::default();
        state.page(0);
        for (field,value) in [("atmosphere",145),("gradient",2),("ambient",1)] {
            state.experience.set(field,json!(value),false);
        }
        let mut rt=Runtime::new(state,crate::view,(1440.,900.),Env::new(true,1.));
        rt.frame(0.);
        let mut time=0.;
        for key in ["edit-layout","layout-defaults","layout-save"] {
            click(&mut rt,key,&mut time);
            assert!(rt.find("layout-atmosphere-slider").is_none());
        }
        assert_eq!(rt.state.experience.setting("atmosphere"),145);
        assert_eq!(rt.state.experience.setting("gradient"),2);
        assert_eq!(rt.state.experience.setting("ambient"),1);
    }

    #[test]
    fn editor_previews_without_writing_and_can_save_or_cancel_on_any_page() {
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.device = Some(Default::default());
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt = Runtime::new(state, crate::view, (1440., 900.), Env::new(true, 1.));
        rt.frame(0.);
        let mut time = 0.;
        let mut click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            time += 0.1;
            rt.frame(time);
        };
        let initial = rt.state.experience.prefs.clone();
        assert!(rt.find("layout-editor").is_none());
        assert!(rt.find("layout-save").is_none());
        assert!(rt.find("layout-atmosphere-slider").is_none());
        assert!(rt.find("dashboard-hide-0").is_none());
        click(&mut rt, "edit-layout");
        assert!(rt.find("layout-editor").is_some());
        let (dx, dy) = rt.find("layout-divider").unwrap();
        rt.pointer_down(dx, dy);
        rt.pointer_move(dx + 20., dy);
        rt.pointer_up(dx + 20., dy);
        rt.frame(0.15);
        assert!(split(&rt.state.experience) > 0.55);
        click(&mut rt, "dashboard-resize-0");
        assert_eq!(rt.state.experience.setting("profiles_size"), 1);
        click(&mut rt, "dashboard-hide-0");
        assert!(rt.find("dashboard-drag-0").is_none());
        click(&mut rt, "show-profiles_size");
        click(&mut rt, "layout-larger");
        assert_eq!(rt.state.experience.zoom(), 1.01);
        assert_eq!(rt.state.experience.prefs, initial);
        click(&mut rt, "layout-cancel");
        assert!(rt.state.experience.layout.is_none());
        assert_eq!(rt.state.experience.zoom(), 1.);
        click(&mut rt, "edit-layout");
        rt.focus_by_role("slider","Spacing");
        rt.key(rune::KeyEvent{key:rune::Key::Home,mods:rune::Mods::NONE});
        click(&mut rt, "layout-save");
        assert_eq!(rt.state.experience.setting("spacing"), 1);
        assert!(rt.find("dashboard-hide-0").is_none());
        click(&mut rt, "edit-layout");
        for (page, (key, _, _)) in ARRANGEMENTS.iter().enumerate() {
            rt.update(|s, _| s.page(page));
            rt.frame(2. + page as f64);
            assert!(rt.find(&format!("layout-{key}")).is_some(), "{key}");
            rt.update(|s, _| s.experience.preview_layout(key, json!(1)));
            rt.frame(2.1 + page as f64);
            assert_eq!(arrangement(&rt.state.experience, page), 1);
        }
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
