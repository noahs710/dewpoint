use crate::bound_pages::PageFeedback;
use crate::State;
use crate::dashboard_view_model::{DeckView, DeviceView};
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill, tile};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{Drag, El, Phase, ScrollSpec, Shape, Tx, col, el, row};

use crate::control_intents::{ControlAction, Denied, SetpointDraft, Step, TARGET_MAX_F, TARGET_MIN_F};
use crate::core_bridge::PendingDevice;
use crate::engine_session::SessionMode;
use crate::physical_control_render::{RenderControl, TargetEdit, now_ms};

/// Calculated only from the same render snapshot used by the cards and gauge.
/// The on_press closure carries this captured key; the shell rechecks current
/// mode/snapshot and sends only the exact PhysicalControlScope.
#[derive(Clone)]
pub struct DashboardControls {
    expected: RenderControl,
    mode: Option<SessionMode>,
    live_launch: bool,
    closed: bool,
    now: u64,
    pending: bool,
    state_pending: bool,
    pending_device: Option<PendingDevice>,
    /// Local draft is never applied on render or editing. A stale draft is
    /// displayed as unavailable with explicit Reset available.
    draft: Option<SetpointDraft>,
    existing_draft: Option<SetpointDraft>,
}
impl DashboardControls {
    pub fn capture(
        mode: Option<SessionMode>,
        live_launch: bool,
        closed: bool,
        s: &Snapshot,
        pending: bool,
        draft: Option<&SetpointDraft>,
    ) -> Option<Self> {
        let expected = RenderControl::capture(mode, live_launch, closed, s)?;
        let now = now_ms();
        let validated = expected
            .edit_target(
                mode,
                live_launch,
                closed,
                s,
                now,
                pending,
                draft,
                draft
                    .map(|d| TargetEdit::Preset(d.value_f()))
                    .unwrap_or(TargetEdit::Current),
            )
            .ok();
        Some(Self {
            expected,
            mode,
            live_launch,
            closed,
            now,
            pending,
            state_pending: false,
            pending_device: None,
            draft: validated,
            existing_draft: draft.cloned(),
        })
    }
    pub(crate) fn with_pending_device(mut self, pending: Option<PendingDevice>) -> Self {
        self.pending_device = pending;
        self
    }
    fn with_display_state(mut self, s: &Snapshot, m: &DeckView) -> Self {
        self.state_pending = m.state_pending(s);
        self
    }
    fn allows(&self, s: &Snapshot, action: ControlAction) -> bool {
        self.denial(s, action).is_none()
    }
    fn denial(&self, s: &Snapshot, action: ControlAction) -> Option<Denied> {
        if self.state_pending && action != ControlAction::Stop {
            return Some(Denied::Busy);
        }
        self.expected.plan(
            self.mode,
            self.live_launch,
            self.closed,
            s,
            self.now,
            self.pending,
            action,
        ).err()
    }
    fn allows_edit(&self, s: &Snapshot, edit: TargetEdit) -> bool {
        if self.state_pending {
            return false;
        }
        self.expected
            .edit_target(
                self.mode,
                self.live_launch,
                self.closed,
                s,
                self.now,
                self.pending,
                self.existing_draft.as_ref(),
                edit,
            )
            .is_ok()
    }
}
/// Choose black/white foreground with the greater sRGB luminance contrast.
pub(crate) fn button_ink(rgb: u32) -> u32 {
    let linear = |v: u32| {
        let c = v as f64 / 255.;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * linear((rgb >> 16) & 255)
        + 0.7152 * linear((rgb >> 8) & 255) + 0.0722 * linear(rgb & 255);
    if (l + 0.05) / 0.05 >= 1.05 / (l + 0.05) { 0x000000 } else { 0xffffff }
}
fn control_button(
    p: Palette,
    s: &Snapshot,
    controls: Option<&DashboardControls>,
    key: &str,
    title: &str,
    accent: bool,
    action: ControlAction,
) -> El {
    let intent = match &action {
        ControlAction::Start => PendingDevice::Start,
        ControlAction::StartTimed(_) => PendingDevice::StartTimed,
        ControlAction::Stop => PendingDevice::Stop,
        ControlAction::Boost => PendingDevice::Boost,
        ControlAction::SelectSlot(slot) => PendingDevice::SelectSlot(*slot),
        ControlAction::AdjustTemp(step) => PendingDevice::Temp(*step == Step::Plus),
        ControlAction::AdjustTime(step) => PendingDevice::Time(*step == Step::Plus),
        ControlAction::ApplyTarget(_) => PendingDevice::ApplyTarget,
    };
    if controls.is_some_and(|g| g.pending_device == Some(intent)) {
        return pending_button(p, title).key(key);
    }
    let Some(g) = controls.filter(|g| g.allows(s, action.clone())) else {
        return disabled_button(p, title, accent).key(key);
    };
    let expected = g.expected.clone();
    let stop = action == ControlAction::Stop;
    let role_color = if stop { 0xff6b7d } else { p.primary };
    let prominent = accent || stop;
    el().key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .grow(1.0)
        .h(40.0)
        .min_h(40.0)
        .radius(11.0)
        .center()
        .fill(if prominent { c(role_color) } else { ca(p.chrome_surface(), 0.88) })
        .linear_gradient(2.35, [
            (0.,ca(0xffffff,if prominent {0.13}else{0.11})),
            (0.55,ca(0xffffff,0.00)),
            (1.,ca(0x000000,if prominent {0.035}else{0.13})),
        ])
        .border(1.0, ca(if prominent { role_color } else { p.pearl() }, 0.30))
        .with_feedback(if prominent { role_color } else { p.primary }, true)
        .on_press(move |s: &mut State| s.request_physical_control(expected.clone(), action.clone()))
        .child(label(
            title,
            13.0,
            600.0,
            if prominent { button_ink(role_color) } else { TEXT },
        ))
}
fn draft_chip(
    p: Palette,
    s: &Snapshot,
    controls: Option<&DashboardControls>,
    title: &str,
    edit: TargetEdit,
) -> El {
    let key = match edit {
        TargetEdit::Minus => "physical-target-minus".into(),
        TargetEdit::Plus => "physical-target-plus".into(),
        TargetEdit::Preset(value) => format!("physical-target-preset-{value:.0}"),
        TargetEdit::Current => "physical-target-current".into(),
        TargetEdit::Reset => "physical-target-reset".into(),
    };
    let available = controls.filter(|g| g.allows_edit(s, edit));
    let enabled = available.is_some();
    let semantic_label = match edit {
        TargetEdit::Minus => "Lower draft target by five degrees Fahrenheit".into(),
        TargetEdit::Plus => "Raise draft target by five degrees Fahrenheit".into(),
        TargetEdit::Preset(value) => format!("Set draft target to {value:.0} degrees Fahrenheit"),
        TargetEdit::Current => "Use current target".into(),
        TargetEdit::Reset => "Reset draft target".into(),
    };
    let button=el().key(key).role("button").label(semantic_label)
        .h(32.).min_h(32.).min_w(40.).px(10.).radius(10.).center()
        .aria_disabled(!enabled).disabled(!enabled).focusable(enabled)
        .fill(ca(p.chrome_surface(),0.75))
        .border(1.,ca(p.pearl(),if enabled {0.24}else{0.09}))
        .child(label(title,12.,600.,if enabled {TEXT}else{DIM}));
    if let Some(g)=available {
        let expected=g.expected.clone();
        button.with_feedback(p.primary, true)
            .on_press(move |s:&mut State| s.edit_physical_target(expected.clone(),edit))
    } else { button }
}

fn target_slider_value(x: f32, width: f32) -> Option<f64> {
    if !x.is_finite() || !width.is_finite() || width <= 0.0 {
        return None;
    }
    let fraction = (f64::from(x) / f64::from(width)).clamp(0.0, 1.0);
    Some((TARGET_MIN_F + fraction * (TARGET_MAX_F - TARGET_MIN_F)).round())
}

fn target_slider_surface<S: 'static>(
    p: Palette,
    setting: Option<f64>,
    enabled: bool,
    on_edit: impl Fn(&mut S, TargetEdit) + Clone + 'static,
) -> El {
    let f = setting.filter(|v| v.is_finite())
        .map(|v| ((v - TARGET_MIN_F) / (TARGET_MAX_F - TARGET_MIN_F)).clamp(0.0, 1.0) as f32)
        .unwrap_or(0.0);
    let color = if enabled { p.primary } else { DIM };
    let mut track = row().w_full().center_y();
    if f > 0.0 {
        track = track.child(el().h(5.0).radius(3.0).grow(f).fill(c(color)));
    }
    track = track.child(el().size(18.0, 18.0).radius(9.0)
        .fill(c(if enabled { TEXT } else { DIM }))
        .border(1.0, ca(color, 0.65)));
    if f < 1.0 {
        track = track.child(el().h(5.0).radius(3.0).grow(1.0 - f).fill(ca(p.tint, 0.20)));
    }
    let slider = el().key("physical-target-slider")
        .role("slider")
        .label("Draft target temperature")
        .help("Drag or use arrow keys to adjust the local draft by 5°F; Home and End select its bounds. Apply commits the draft.")
        .w_full()
        .h(30.0)
        .min_h(30.0)
        .center_y()
        .aria_disabled(!enabled)
        .child(track);
    if !enabled {
        return slider.disabled(true);
    }
    let keyboard_edit = on_edit.clone();
    slider.focusable(true).with_slider_feedback(color, true)
        .on_key(move |state: &mut S, event: &rune::KeyEvent, tx: &mut Tx| {
            if event.mods != rune::Mods::NONE { return false; }
            let edit = match &event.key {
                rune::Key::Left | rune::Key::Down => TargetEdit::Minus,
                rune::Key::Right | rune::Key::Up => TargetEdit::Plus,
                rune::Key::Home => TargetEdit::Preset(TARGET_MIN_F),
                rune::Key::End => TargetEdit::Preset(TARGET_MAX_F),
                _ => return false,
            };
            keyboard_edit(state, edit);
            tx.instant();
            true
        })
        .on_drag(move |state: &mut S, drag: &mut Drag, tx: &mut Tx| {
            if matches!(drag.phase, Phase::Down | Phase::Move | Phase::Up)
                && !drag.cancelled()
            {
                if let Some(v) = target_slider_value(drag.x, drag.w) {
                    on_edit(state, TargetEdit::Preset(v));
                    tx.instant();
                }
            }
        })
}

fn target_slider(p: Palette, s: &Snapshot, controls: Option<&DashboardControls>, setting: Option<f64>) -> El {
    let expected = controls.filter(|g|
        g.draft.as_ref().is_some_and(|d| g.allows_edit(s, TargetEdit::Preset(d.value_f()))))
        .map(|g| g.expected.clone());
    target_slider_surface::<State>(p, setting, expected.is_some(), move |state, edit| {
        if let Some(expected) = &expected {
            state.edit_physical_target(expected.clone(), edit);
        }
    })
}
fn apply_target(p: Palette, s: &Snapshot, controls: Option<&DashboardControls>) -> El {
    if controls.is_some_and(|g| g.pending_device == Some(PendingDevice::ApplyTarget)) {
        return pending_button(p, "Applying target").key("physical-target-apply");
    }
    if let Some(d) = controls.and_then(|g| g.draft.as_ref()) {
        return control_button(
            p,
            s,
            controls,
            "physical-target-apply",
            "Apply to active profile",
            true,
            ControlAction::ApplyTarget(d.clone()),
        );
    }
    disabled_button(p, "Apply to active profile", true).key("physical-target-apply")
}

fn inset(p: Palette) -> El {
    col()
        .radius(12.0)
        .fill(ca(p.base, 0.46))
        .border(1.0, ca(0xffffff, 0.06))
}
fn disabled_button(p: Palette, text: &str, accent: bool) -> El {
    el().role("button")
        .label(text)
        .aria_disabled(true)
        .disabled(true)
        .grow(1.0)
        .h(40.0)
        .min_h(40.0)
        .radius(11.0)
        .center()
        .fill(if accent {
            ca(p.primary, 0.045)
        } else {
            ca(p.tint, 0.06)
        })
        .border(1.0, ca(p.tint, 0.13))
        .child(label(text, 13.0, 600.0, DIM))
}
fn pending_button(p: Palette, text: &str) -> El {
    el().role("button")
        .label(format!("{text} requested; awaiting response"))
        .aria_disabled(true).disabled(true)
        .grow(1.0).h(40.0).min_h(40.0).radius(11.0).center()
        .fill(ca(p.secondary, 0.10))
        .border(1.0, ca(p.secondary, 0.40))
        .child(label(format!("{text}…"), 13.0, 650.0, p.secondary))
}
fn heading(_p: Palette, title: &str, trailing: &str) -> El {
    row().w_full().min_w(0.0).gap(8.0)
        .center_y()
        .justify_between()
        .child(label(title, 16.0, 650.0, TEXT).min_w(0.0).wrap())
        .child(label(trailing, 12.0, 500.0, MUTED).min_w(0.0).shrink().wrap_anywhere())
}
/// Dial marks are 400–640 F for Puffco, so below/above-range values
/// saturate at the corresponding end without inventing a different scale.
fn dial_fraction(value:Option<f64>)->Option<f32> {
    value.filter(|v|v.is_finite()).map(|v|((v.clamp(400.,640.)-400.)/240.)as f32)
}
/// Enlarge the focal reading on spacious cards without scaling controls into
/// billboard-sized targets. A narrow view can still fit the complete dial.
fn gauge_diameter(card_width: f32) -> f32 {
    let usable=(card_width-32.).max(80.);
    (usable*0.57).clamp(210.,330.).min(usable)
}
fn gauge(p: Palette, raw: Option<f64>, temperature: Option<f64>, subtitle: &str, target:Option<f64>, carta: bool, heating: bool, card_width: f32) -> El {
    let diameter = gauge_diameter(card_width);
    let scale = diameter/248.;
    let arc = |start: f32, end: f32, radius: f32| -> Vec<[f32; 2]> {
        (0..=48)
            .map(|i| {
                let a = std::f32::consts::PI * (start + (end - start) * i as f32 / 48.0);
                [124.0 + radius * a.cos(), 124.0 + radius * a.sin()]
            })
            .collect()
    };
    // The measured value is content, the dial is only a secondary cue.
    // No stacked glass, shadow, or decorative pulse competes for attention.
    let mut shape = Shape::new().stroke(arc(0.77, 2.23, 103.), 8., ca(0xffffff, 0.10));
    if !carta {
        if let Some(fraction)=dial_fraction(temperature).filter(|f|*f>0.) {
            shape=shape.stroke(arc(0.77,0.77+1.46*fraction,103.),8.,c(p.primary));
        }
        if let Some(f)=dial_fraction(target) {
            let a=std::f32::consts::PI*(0.77+1.46*f);
            shape=shape.stroke(vec![[124.+96.*a.cos(),124.+96.*a.sin()],[124.+110.*a.cos(),124.+110.*a.sin()]],2.,c(p.secondary));
        }
    }
    let cooling = temperature.filter(|v|v.is_finite()&&*v>90.&& !heating && !carta)
        .map(|v|((v-90.)/550.).clamp(0.,1.) as f32);
    el().key("dashboard-gauge").w_full().h(diameter+12.).center()
        .help(raw.map_or_else(||"No fresh accepted temperature".into(),
            |v|if carta {format!("Latest accepted CARTA reading: {v} F.")}
                else {format!("Latest accepted sensor reading: {v} F. Display easing only; no predicted temperature.")}))
        .child(
        el().key("dashboard-gauge-dial").size(diameter, 240.*scale)
            .center()
            .child(
                el().absolute(0.0, 0.0)
                    .size(diameter, diameter)
                    .shape(shape.view_box(248.0, 248.0)),
            )
            .child(
                el()
                    .absolute(0.,0.).size(diameter,diameter)
                    .key("dashboard-cooling-ring")
                    .opacity(if cooling.is_some() { 1.0 } else { 0.0 })
                    .shape(Shape::new().stroke(arc(0.77, 0.77 + 1.46 * cooling.unwrap_or(0.), 122.), 2.0, ca(crate::mix(0x6ad7ff, p.primary, 0.35), 0.9)).view_box(248.0, 248.0)),
            )
            .child(
                el().size(178.*scale, 178.*scale)
                    .radius(89.*scale).center()
                    .child(
                        col()
                            .gap(5.0)
                            .center()
                            .child(label(if carta { "Atomizer" } else { "Chamber" }, 13.0, 600.0, MUTED))
                            .child(
                                row().key("chamber-temperature-display")
                                    .gap(7.0)
                                    .center_y()
                                    .child(mono(
                                        temperature
                                            .map(|v| format!("{v:.0}"))
                                            .unwrap_or_else(|| "--".into()),
                                        (50.*scale).clamp(36.,66.),
                                        TEXT,
                                    ))
                                    .child(label("\u{00b0}F", (18.*scale).clamp(14.,23.), 600.0, MUTED)),
                            )
                            .child(label(target.map_or_else(||subtitle.to_owned(),|t|format!("{} {t:.0}°F",if heating{"Target"}else{"Profile"})), 12.0, 600.0, p.secondary)),
                    ),
            )
            .child(
                el().absolute(0.0, 228.*scale).w(diameter).child(
                    row()
                        .w_full()
                        .child(mono(if carta { "" } else { "400°F" }, 11.0, MUTED))
                        .child(el().grow(1.0))
                        .child(mono(if carta { "" } else { "640°F" }, 11.0, MUTED)),
                ),
            ),
    )
}
fn profile(p: Palette, slot: u32, title: &str, range: &str, accent: u32, highlight: bool, width: f32) -> El {
    let detail_size = if width < 196.0 { 13.0 } else { 15.0 };
    let name=label(title,14.,600.,TEXT).key(format!("dashboard-slot-name-{slot}"))
        .w_full().min_w(0.).wrap_anywhere().max_lines(1);
    // Routine short ASCII names fit without a tooltip masking the following
    // temperature row. Retain help for potentially truncated or wide names.
    let name=if !title.is_ascii() || title.chars().count() as f32*8.5 > (width-24.).max(0.){name.help(title)}else{name};
    col()
        // Profile tiles are content; selection is expressed in text and border,
        // and callbacks/feedback remain controlled by the admission decision.
        .key(format!("dashboard-slot-{slot}"))
        // Explicit equal tile budgets; text must not enlarge the parent.
        .w(width).min_w(0.0).max_w(width)
        .min_h(87.0)
        .padding(12.0)
        .gap(6.0)
        .radius(10.0)
        .fill(if highlight {
            ca(p.primary, 0.09)
        } else {
            ca(p.base, 0.35)
        })
        .border(
            1.0,
            ca(
                if highlight { p.primary } else { p.tint },
                if highlight { 0.64 } else { 0.10 },
            ),
        )
        .child(
            row().w_full().min_w(0.0)
                .center_y()
                .justify_between()
                .child(label(if highlight { format!("Slot {slot} \u{00b7} Active") } else { format!("Slot {slot}") },
                    10.5, 600.0, if highlight { p.primary } else { MUTED })
                    .key(format!("dashboard-slot-selection-{slot}")).min_w(0.0).wrap())
                .child(el().size(9.0, 9.0).radius(4.5).fill(c(accent)).border(1., ca(TEXT,0.20))),
        )
        .child(name)
        // Keep every value, including the XL suffix, visible. Let the detail
        // wrap instead of shrinking/overflowing the neighboring slot.
        .child(mono(range, detail_size, if highlight { p.primary } else { TEXT })
            .key(format!("dashboard-slot-detail-{slot}")).w_full().min_w(0.0).wrap_anywhere())
}
fn stat(p: Palette, icon: &str, key: &str, val: &str) -> El {
    col().grow(1.0).min_w(0.).radius(8.).fill(ca(p.base, 0.24)).padding(10.).child(
        row().w_full().min_w(0.)
            .gap(8.0)
            .center_y()
            .child(tile(icon, MUTED, 23.0))
            .child(
                col().grow(1.).min_w(0.)
                    .gap(3.0)
                    .child(label(key, 11.0, 500.0, MUTED).min_w(0.).wrap())
                    .child(label(val, 13.5, 600.0, TEXT).min_w(0.).wrap()),
            ),
    )
}
fn fresh_puffco(s: &Snapshot, m: &DeckView) -> bool {
    matches!(&m.device, DeviceView::Puffco { .. })
        && s.connection.status == ConnStatus::Connected
        && s.carta.is_none()
        && s.device.is_some()
        && !s.live.stale
        && s.live.updated_ms > 0
}
fn active_profile<'a>(
    s: &'a Snapshot,
    m: &DeckView,
) -> Option<&'a dewpoint_core::profile::Profile> {
    if !fresh_puffco(s, m) {
        return None;
    }
    let slot = s.active_slot?;
    let mut it = s.profiles.iter().filter(|p| p.slot == slot);
    let p = it.next()?;
    it.next().is_none().then_some(p)
}
fn number(value: Option<f64>, unit: &str) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{v:.0}{unit}"))
        .unwrap_or_else(|| "--".into())
}
fn device_status(s: &Snapshot, m: &DeckView) -> (String, String, Option<f64>, Option<f64>) {
    match &m.device {
        DeviceView::Disconnected { last_family } => (
            "DISCONNECTED".into(),
            format!("No {} connected", last_family.label()),
            None,
            None,
        ),
        DeviceView::Connecting => (
            "CONNECTING".into(),
            "Waiting for verified telemetry".into(),
            None,
            None,
        ),
        DeviceView::Error(message) => (
            "CONNECTION ERROR".into(),
            if message.is_empty() {
                "Device unavailable".into()
            } else {
                message.clone()
            },
            None,
            None,
        ),
        DeviceView::Puffco {
            name,
            temperature_f,
            battery_pct,
            demo,
            ..
        } => {
            let fresh = fresh_puffco(s, m);
            let status = if s.live.stale {
                "PUFFCO / STALE DATA".into()
            } else if !fresh {
                "PUFFCO / AWAITING DATA".into()
            } else if *demo {
                "SIMULATOR".into()
            } else {
                m.operating_state(s).label().to_ascii_uppercase()
            };
            (
                status,
                if name.is_empty() {
                    "Puffco".into()
                } else {
                    name.clone()
                },
                if fresh { *temperature_f } else { None },
                if fresh { *battery_pct } else { None },
            )
        }
        DeviceView::CartaReadOnly {
            name,
            connected,
            sample,
        } => {
            let status = if !connected {
                "CARTA DISCONNECTED"
            } else if s.carta.as_ref().is_some_and(|c| c.stale) {
                "CARTA / STALE DATA"
            } else if sample.is_some() {
                "CARTA / READ ONLY"
            } else {
                "CARTA / AWAITING DATA"
            };
            (
                status.into(),
                name.clone(),
                if *connected && s.carta.as_ref().is_some_and(|c| !c.stale) {
                    sample
                        .as_ref()
                        .and_then(|v| v.current_temp_f)
                        .map(f64::from)
                } else {
                    None
                },
                if *connected && s.carta.as_ref().is_some_and(|c| !c.stale) {
                    sample.as_ref().and_then(|v| v.reported_battery_percent()).map(f64::from)
                } else {
                    None
                },
            )
        }
    }
}
fn progress(p: Palette, fraction: f64, color: u32) -> El {
    let f = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let mut r = row().w_full().h(5.0).radius(3.0).fill(ca(p.tint, 0.12));
    if f > 0.0 {
        r = r.child(el().grow(f).h_full().radius(3.0).fill(c(color)));
    }
    if f < 1.0 {
        r = r.child(el().grow(1.0 - f).h_full());
    }
    r
}
fn verified_trace(s: &Snapshot, m: &DeckView) -> bool {
    fresh_puffco(s, m)
        && s.trace.len() >= 2
        && s.trace.iter().all(|v| {
            v.t.is_finite() && v.t >= 0.0 && v.target_f.is_finite() && v.actual_f.is_finite()
        })
        && s.trace.windows(2).all(|v| v[0].t <= v[1].t)
        && s.trace.last().is_some_and(|v| v.t > 0.0)
}
fn chart_height(viewport: (f32, f32), plot_width: f32, active: bool, plot: u64, verified: bool) -> f32 {
    if !verified {
        // An absent/stale trace is a status, not a giant empty graph. Preserve
        // the user's height preference but keep this placeholder compact.
        return match plot { 1 => 100., 2 => 180., 3 => 220., _ => 140. };
    }
    let height=(viewport.1 - if active {660.} else {610.})
        .max(plot_width/3.5).max(170.);
    match plot {1 => 140.,2 => height*1.35,3 => height*1.75,_ => height}
}
fn trace_chart(p: Palette, s: &Snapshot, m: &DeckView, size: (f32, f32)) -> El {
    // Draw in the plot's logical point dimensions. A fixed view box stretched
    // into a wide full-screen card compresses the meaningful vertical variation.
    let (w, h) = size;
    let left = 35.0;
    let right = (w - 10.0).max(left + 1.0);
    let top = 14.0;
    let bottom = (h - 12.0).max(top + 1.0);
    let mut grid = Shape::new();
    for i in 0..=4 {
        let y = top + (bottom - top) * i as f32 / 4.0;
        grid = grid.stroke(vec![[left, y], [right, y]], 0.6, ca(p.tint, 0.14));
    }
    for i in 0..=5 {
        let x = left + (right - left) * i as f32 / 5.0;
        grid = grid.stroke(vec![[x, top], [x, bottom]], 0.6, ca(p.tint, 0.14));
    }
    let valid = verified_trace(s,m);
    if valid {
        let end = s.trace.last().map(|v| v.t).unwrap_or(1.0);
        let lo = s
            .trace
            .iter()
            .fold(0.0_f64, |v, p| v.min(p.actual_f.min(p.target_f)));
        let hi = s
            .trace
            .iter()
            .fold(650.0_f64, |v, p| v.max(p.actual_f.max(p.target_f)));
        let sample = |target: bool| -> Vec<[f32; 2]> {
            let step = (s.trace.len() / 1024).max(1);
            let draw = |v: &dewpoint_core::scoring::TracePoint| {
                [
                    left + (right - left) * (v.t / end) as f32,
                    bottom
                        - (bottom - top) * ((if target { v.target_f } else { v.actual_f }) - lo) as f32
                            / (hi - lo) as f32,
                ]
            };
            let mut pts = s.trace.iter().step_by(step).map(draw).collect::<Vec<_>>();
            if let Some(last) = s.trace.last() {
                let last = draw(last);
                if pts.last() != Some(&last) {
                    pts.push(last);
                }
            }
            pts
        };
        grid =
            grid.stroke(sample(true), 1.4, c(p.primary))
                .stroke(sample(false), 1.8, c(p.secondary));
    }
    // Keep the plot in normal layout flow. An absolute child of the centered
    // chart can resolve relative to a scrolled ancestor and shift left of the
    // panel. Its shape and no-data overlay share one measured plot rectangle.
    let plot = if valid {
        el().key("dashboard-trace-plot").size(w,h).center().shape(grid.view_box(w,h))
    } else {
        el().key("dashboard-trace-plot").size(w,h).center()
            .child(col().gap(6.).center()
                .child(label("No verified trace available",13.,600.,TEXT))
                .child(label("A measured trace appears when available.",11.5,450.,MUTED).wrap()))
    };
    inset(p).key("dashboard-trace-chart").w_full().h(h).min_h(h).center().child(plot)
}
fn daily_card(p: Palette, m: &DeckView, width: f32) -> El {
    use crate::dashboard_view_model::DailyAction;
    let d = &m.daily;
    let present = !d.id.is_empty();
    if d.retired && !d.completed {
        return panel(p).key("dashboard-daily-challenge").w_full().min_w(0.)
            .padding(14.).gap(9.).border(1.,ca(p.secondary,0.18))
            .child(row().w_full().min_w(0.).gap(8.).center_y().flex_wrap()
                .child(label("LEGACY CHALLENGES",11.,700.,MUTED).grow(1.).min_w(0.).wrap())
                .child(pill("RETIRED",p.secondary).key("dashboard-daily-status")))
            .child(label("Legacy challenges retired",16.,600.,TEXT).w_full().min_w(0.).wrap())
            .child(label("New recordings show measured telemetry only. Previously earned XP is retained.",11.,400.,MUTED).w_full().min_w(0.).wrap().key("dashboard-daily-description"));
    }
    if present && d.dismissed {
        // Minimized challenges live in the sidebar under Manage Puffco instead of
        // taking a full-width dashboard card.
        return el();
    }
    let title = if present {
        d.title.as_str()
    } else {
        "No challenge loaded"
    };
    let desc = if !present {
        "No saved daily state available"
    } else if d.dismissed {
        "Completed challenge dismissed"
    } else {
        d.description.as_str()
    };
    let status = if !present {
        "UNAVAILABLE"
    } else if d.dismissed {
        "DISMISSED"
    } else if d.completed {
        if d.retired { "HISTORICALLY EARNED" } else { "COMPLETED" }
    } else {
        "IN PROGRESS"
    };
    let pct = if d.goal > 0.0 {
        d.progress / d.goal
    } else {
        0.0
    };
    let progress_value = if present {
        format!("{:.0} / {:.0} {}", d.progress, d.goal, d.unit)
    } else {
        "-- / --".into()
    };
    let compact = width < 520.0;
    let streak = pill(if present { if d.retired { format!("Legacy {} day streak",d.streak) } else { format!("{} day streak", d.streak) } } else { "No data".into() },p.secondary)
        .key("dashboard-daily-streak");
    let mut header = row().w_full().min_w(0.0).gap(10.0).center_y()
        .child(tile("+",p.secondary,38.0))
        .child(col().grow(1.0).min_w(0.0).gap(5.0)
            .child(label(if d.retired { "LEGACY CHALLENGE" } else { "DAILY CHALLENGE" },11.0,700.0,p.secondary).w_full().min_w(0.0).wrap_anywhere())
            .child(label(title,16.0,600.0,TEXT).w_full().min_w(0.0).wrap_anywhere())
            .child(label(desc,11.0,400.0,MUTED).w_full().min_w(0.0).wrap_anywhere().key("dashboard-daily-description")));
    // When the description and badge do not comfortably fit in one row,
    // preserve both using a separate aligned row; never intrude into the
    // hardware column.
    let mut card = panel(p).key("dashboard-daily-challenge").w_full().min_w(0.0)
        .padding(14.0).gap(9.0).border(1.0,ca(p.secondary,0.30));
    if compact {
        card = card.child(header).child(row().w_full().min_w(0.0).justify_end().child(streak));
    } else {
        header = header.child(streak);
        card = card.child(header);
    }
    if !d.retired {
    card = card.child(progress(p,pct,p.secondary))
        .child(row().w_full().min_w(0.0).gap(6.0).center_y().flex_wrap().justify_between()
            .child(mono(progress_value,11.0,DIM).min_w(0.0).shrink().wrap_anywhere().key("dashboard-daily-progress-text"))
            .child(pill(status,p.secondary).key("dashboard-daily-status")));
    } else {
        card=card.child(row().w_full().min_w(0.).justify_end().child(pill(status,p.secondary).key("dashboard-daily-status")));
    }
    if present && d.completed {
        let mut actions = row().gap(6.0).min_w(0.0).flex_wrap();
        for (action, title) in [
            (DailyAction::Reroll, "Reroll"),
            (DailyAction::Dismiss, "Dismiss"),
            (DailyAction::Show, "Show"),
        ] {
            if m.daily_action(action).is_some() {
                let date = d.date.clone();
                let id = d.id.clone();
                let round = d.round;
                let dismissed = d.dismissed;
                actions = actions.child(
                    pill(title, p.primary)
                        .key(format!("daily-{title}"))
                        .role("button")
                        .label(title)
                        .focusable(true)
                        .with_feedback(p.primary, true)
                        .on_press(move |state: &mut State| {
                            if state.bridge.pending_count() != 0 {
                                return;
                            }
                            let snap = state.bridge.snapshot();
                            let latest = DeckView::from_snapshot(
                                &snap,
                                &state.bridge.temperature_display(),
                                std::time::Instant::now(),
                            );
                            // A click on an older challenge card must not claim or dismiss a replacement round.
                            if latest.daily.date != date
                                || latest.daily.id != id
                                || latest.daily.round != round
                                || latest.daily.dismissed != dismissed
                            {
                                return;
                            }
                            if let Some(op) = latest.daily_action(action) {
                                state.submit_daily_action(op);
                            }
                        }),
                );
            }
        }
        card = card.child(
            row().w_full().min_w(0.0).gap(6.0).flex_wrap().center_y()
                .justify_between()
                .child(label(
                    if d.retired {format!("Previously earned {} XP",d.earned_xp_today)}else{format!("{} XP earned today", d.earned_xp_today)},
                    11.0,
                    500.0,
                    MUTED,
                ).min_w(0.0).shrink().wrap_anywhere())
                .child(actions),
        );
    }
    card
}
/// Start and Stop are mutually exclusive when the snapshot proves idle, but
/// an uncertain/transitioning/pending device must retain scoped emergency Stop.
fn session_action_visibility(s: &Snapshot, m: &DeckView, controls: Option<&DashboardControls>, heating: bool) -> (bool, bool) {
    use dewpoint_core::fields::OpState;
    let now = controls.map_or_else(now_ms, |g| g.now);
    let pending = controls.is_some_and(|g| g.pending || g.pending_device.is_some());
    let confirmed_idle = !heating && !pending && !m.state_pending(s) && !s.session.curve_run
        && fresh_puffco(s, m)
        && now.checked_sub(s.live.updated_ms).is_some_and(|age| age <= crate::control_intents::MAX_TELEMETRY_AGE_MS)
        && matches!(s.live.state, OpState::Idle | OpState::TempSelect)
        && matches!(m.operating_state(s), OpState::Idle | OpState::TempSelect);
    (confirmed_idle, !confirmed_idle)
}
fn session_status_color(s: &Snapshot, m: &DeckView, heating: bool, starting: bool) -> u32 {
    use dewpoint_core::fields::OpState;
    if s.live.stale || m.state_pending(s) || !fresh_puffco(s,m) || heating || starting {
        return 0xffd36e;
    }
    match m.operating_state(s) {
        OpState::Idle | OpState::TempSelect => 0x76d7a3,
        _ => MUTED,
    }
}
fn left(p: Palette, s: &Snapshot, m: &DeckView, controls: Option<&DashboardControls>, viewport: (f32, f32), plot: u64) -> El {
    let (status, name, temperature, _) = device_status(s, m);
    let heating = m.operating_state(s).is_heating() || s.live.heating
        || s.live.state.is_heating() || s.session.active || s.curve_run.is_some();
    let starting = controls.is_some_and(|g| matches!(g.pending_device, Some(PendingDevice::Start | PendingDevice::StartTimed)));
    let state_pending = m.state_pending(s);
    let (show_start, show_stop) = session_action_visibility(s, m, controls, heating);
    let blocked = controls
        .filter(|_| (!heating && !starting) || state_pending)
        .and_then(|g| g.denial(s, ControlAction::Start));
    let subtitle = if temperature.is_some() {
        "Live reading"
    } else {
        "Waiting for data"
    };
    // Chamber/status and daily cards are intrinsically sized. Give the trace
    // both a height budget and a width-dependent minimum so a fullscreen/21:9
    // window cannot turn it into a thin strip. In compact windows the existing
    // outer scroll keeps controls accessible.
    let plot_w = (viewport.0 - 32.0).max(50.0);
    let chart_h = chart_height(viewport,plot_w,s.session.active,plot,verified_trace(s,m));
    let control_width = (viewport.0-34.).clamp(1.,560.);
    let mut left = col().key("dashboard-left")
        .gap(12.0)
        .child(
            panel(p)
                .padding(16.0)
                .gap(10.0)
                .child(
                    row().w_full().min_w(0.).gap(12.).flex_wrap()
                        .center_y()
                        .child(col().grow(1.).min_w(0.).gap(3.)
                            .child(label("Temperature", 17., 650., TEXT))
                            .child(label(name, 13., 500., MUTED).min_w(0.0).wrap_anywhere()))
                        .child(row().key("dashboard-session-state").role("status")
                            .gap(6.).center_y().min_h(26.).px(9.).radius(10.)
                            .fill(ca(p.chrome_surface(),0.78)).border(1.,ca(p.pearl(),0.14))
                            .child(el().size(7.,7.).radius(3.5).fill(c(session_status_color(s,m,heating,starting))))
                            .child(label(status,11.5,650.,session_status_color(s,m,heating,starting)))),
                )
                .child(gauge(p,temperature,temperature.and(m.displayed_temperature()),subtitle,temperature.and_then(|_|if state_pending {None} else if s.live.heating {Some(s.live.target_f)} else if heating {None} else {active_profile(s,m).map(|a|a.temp_f)}).filter(|v|*v>0.),false,heating,viewport.0))
                .child(row().w_full().center()
                    .child(col().key("dashboard-control-cluster").w(control_width).min_w(0.).gap(10.)
                    .child({
                        let mut actions = row().w_full().min_w(0.).gap(8.);
                        if show_start {
                            actions = actions.child(control_button(p, s, controls, "physical-start", "Start Session", true, ControlAction::Start));
                        }
                        // Start and immediate Stop occupy a predictable leading
                        // position; secondary Boost follows the primary action.
                        if show_stop {
                            actions = actions.child(control_button(p, s, controls, "physical-stop", "Stop", false, ControlAction::Stop));
                        }
                        if heating && !state_pending {
                            actions = actions.child(control_button(p, s, controls, "physical-boost", "Boost", false, ControlAction::Boost));
                        }
                        actions
                    })
                .child(if let Some(reason) = blocked {
                    let message = reason.reason();
                    label(&message, 12.0, 600.0, p.secondary)
                        .key("physical-start-reason").role("status").label(message).w_full().min_w(0.0).wrap_anywhere()
                } else if s.session.active && controls.is_some() {
                    row()
                        .gap(6.0)
                        .child(control_button(
                            p,
                            s,
                            controls,
                            "physical-temp-down",
                            "−10°F",
                            false,
                            ControlAction::AdjustTemp(Step::Minus),
                        ))
                        .child(control_button(
                            p,
                            s,
                            controls,
                            "physical-temp-up",
                            "+10°F",
                            false,
                            ControlAction::AdjustTemp(Step::Plus),
                        ))
                        .child(control_button(
                            p,
                            s,
                            controls,
                            "physical-time-down",
                            "−10s",
                            false,
                            ControlAction::AdjustTime(Step::Minus),
                        ))
                        .child(control_button(
                            p,
                            s,
                            controls,
                            "physical-time-up",
                            "+10s",
                            false,
                            ControlAction::AdjustTime(Step::Plus),
                        ))
                } else {
                    el().h(0.0)
                })
                .child(if let Some(a)=active_profile(s,m) {
                    let color=(u32::from(a.color.r)<<16)|(u32::from(a.color.g)<<8)|u32::from(a.color.b);
                    let mut info=row().key("current-profile").w_full().center_y().gap(8.).flex_wrap()
                        .padding(10.).radius(9.).fill(ca(p.base,0.28)).border(1.,ca(0xffffff,0.055))
                        .child(el().size(12.,12.).radius(6.).fill(c(color)).border(1.,ca(TEXT,0.6)))
                        .child(col().grow(1.).min_w(96.).gap(3.)
                            .child(label(format!("Current profile  \u{00b7}  Slot {}",a.slot+1),12.,500.,MUTED))
                            .child(label(&a.name,15.,650.,TEXT).w_full().wrap_anywhere()))
                        .child(mono(format!("{:.0}°F",a.temp_f),16.,p.primary))
                        .child(mono(format!("{:.0}s",a.duration_s),15.,TEXT));
                    if !profile_xl_suffix(s,a).is_empty(){info=info.child(pill("XL",p.secondary));}
                    info
                } else {label("Waiting for your device to report its current profile.",12.,500.,MUTED).wrap()}))),
        );
    if !m.daily.dismissed {
        left = left.child(daily_card(p, m, viewport.0));
    }
    left.child(
            panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(
                    p,
                    "Session heat curve",
                    if s.session.active && fresh_puffco(s, m) {
                        "Live trace"
                    } else {
                        "Session trace"
                    },
                ))
                .child(row().w_full().gap(14.).flex_wrap().center_y()
                    .child(row().center_y().gap(5.).child(el().size(12.,2.).fill(c(p.primary))).child(label("Target",11.5,500.,MUTED)))
                    .child(row().center_y().gap(5.).child(el().size(12.,2.).fill(c(p.secondary))).child(label("Measured",11.5,500.,MUTED))))
                .child(trace_chart(p, s, m, (plot_w, chart_h))),
        )
}
fn profile_xl_suffix(s: &Snapshot, profile: &dewpoint_core::profile::Profile) -> &'static str {
    use dewpoint_core::fields::{Family, PEAK_XL_INTENSITY};
    if s.device.as_ref().is_some_and(|d| d.family == Family::Peak)
        && profile.intensity == PEAK_XL_INTENSITY
    {
        " / XL"
    } else {
        ""
    }
}
fn flash_card(
    p: Palette,
    s: &Snapshot,
    m: &DeckView,
    slot: u8,
    controls: Option<&DashboardControls>,
    width: f32,
) -> El {
    let data = if fresh_puffco(s, m) {
        let mut it = s.profiles.iter().filter(|p| p.slot == slot);
        let found = it.next();
        if it.next().is_none() { found } else { None }
    } else {
        None
    };
    let card = match data {
        Some(v) => profile(
            p,
            slot as u32 + 1,
            &v.name,
            &format!("{:.0}F / {:.0}s{}", v.temp_f, v.duration_s, profile_xl_suffix(s, v)),
            (u32::from(v.color.r) << 16) | (u32::from(v.color.g) << 8) | u32::from(v.color.b),
            s.active_slot == Some(slot),
            width,
        ),
        None => profile(p, slot as u32 + 1, "Unavailable", "--", DIM, false, width),
    };
    if controls.is_some_and(|g| g.pending_device == Some(PendingDevice::SelectSlot(slot))) {
        return card
            .key(format!("physical-slot-{slot}"))
            .role("button")
            .label(format!("Selecting flash slot {}; awaiting response", slot + 1))
            .aria_disabled(true).disabled(true)
            .border(2.0, ca(p.secondary, 0.85))
            .child(label("SELECTING…", 10.0, 650.0, p.secondary));
    }
    if let Some(g) = controls {
        if let Some(reason) = g.denial(s, ControlAction::SelectSlot(slot)) {
            if reason == Denied::Unchanged {
                return card;
            }
            let message = reason.reason();
            return card.key(format!("blocked-slot-{slot}"))
                .role("button").aria_disabled(true).disabled(true)
                .label(format!("Slot {} unavailable. {message}", slot + 1))
                .help(message);
        }
        let expected = g.expected.clone();
        return card
            .key(format!("physical-slot-{slot}"))
            .role("button")
            .label(format!("Select flash slot {}", slot + 1))
            .focusable(true)
            .checked(s.active_slot == Some(slot))
            .with_feedback(p.primary, true)
            .on_press(move |s: &mut State| {
                s.request_physical_control(expected.clone(), ControlAction::SelectSlot(slot))
            });
    }
    card
}
fn flash_profiles_grid(p: Palette, s: &Snapshot, m: &DeckView, controls: Option<&DashboardControls>, right_w: f32) -> El {
    const PAD: f32 = 15.0;
    const GAP: f32 = 8.0;
    // Match panel padding; allow a single-column fallback if even compact
    // two-column tiles would have less than 126pt of usable width.
    let inner = (right_w - 2.0 * PAD - 2.0).max(1.0);
    let two_columns = inner >= 260.0;
    let tile_w = if two_columns { (inner - GAP) / 2.0 } else { inner };
    let mut grid = panel(p).key("dashboard-flash-profiles")
        .w_full().min_w(0.0).padding(PAD).gap(9.0)
        .child(heading(p,"Flash profiles",if fresh_puffco(s,m) { "Reported slots" } else { "Unavailable" }));
    if two_columns {
        for first in [0,2] {
            grid = grid.child(row().w_full().min_w(0.0).gap(GAP)
                .child(flash_card(p,s,m,first,controls,tile_w))
                .child(flash_card(p,s,m,first+1,controls,tile_w)));
        }
    } else {
        for slot in 0..4 { grid = grid.child(flash_card(p,s,m,slot,controls,tile_w)); }
    }
    grid
}
#[derive(Debug)]
pub(crate) struct ModuleDrag {
    id:usize,
    original:Vec<usize>,
    group:Vec<usize>,
    rects:[Option<[f32;4]>;4],
    grab_y:f32,
    press_y:f32,
    scroll_delta:f32,
    offset_y:f32,
}
impl ModuleDrag {
    fn new(id:usize,original:Vec<usize>,group:Vec<usize>,rects:[Option<[f32;4]>;4],pointer_y:f32)->Option<Self>{
        if !pointer_y.is_finite() || !group.contains(&id) || group.iter().any(|&i|rects[i].is_none_or(|r| !r.iter().all(|v|v.is_finite()) || r[3]<=0.)){return None;}
        let grab_y=pointer_y-rects[id]?[1];
        Some(Self{id,original,group,rects,grab_y,press_y:pointer_y,scroll_delta:0.,offset_y:0.})
    }
    fn update(&mut self,pointer_y:f32,current:&[usize],latest:&[Option<[f32;4]>;4],zoom:f32)->Vec<usize>{
        if !pointer_y.is_finite(){return current.to_vec();}
        let base=self.rects[self.group[0]].unwrap();
        let own=self.rects[self.id].unwrap();
        let current_group:Vec<_>=current.iter().copied().filter(|i|self.group.contains(i)).collect();
        // After moving cards, the previous frame's measurements may still describe
        // the old order. Only a coherent current layout can contribute scroll offset.
        if current_group.len()==self.group.len() && current_group.iter().all(|&i|latest[i].is_some_and(|r|r[1].is_finite()))
            && current_group.windows(2).all(|ij|latest[ij[0]].unwrap()[1]<latest[ij[1]].unwrap()[1]) {
            self.scroll_delta=latest[current_group[0]].unwrap()[1]-base[1];
        }
        let desired_top=pointer_y-self.grab_y;
        let center=desired_top+own[3]/2.-self.scroll_delta;
        // Use fixed original neighbor centers, not cumulative Move event deltas.
        // Reverse movement retraces the same boundaries and never repeatedly flips.
        let mut next_group:Vec<_>=self.group.iter().copied().filter(|i|*i!=self.id).collect();
        let target=next_group.partition_point(|&i|{
            let r=self.rects[i].unwrap();r[1]+r[3]/2.<center
        });
        next_group.insert(target,self.id);
        let gap=self.group.get(1).map_or(0.,|&i|(self.rects[i].unwrap()[1]-base[1]-base[3]).max(0.));
        let target_top=base[1]+self.scroll_delta+next_group[..target].iter().map(|&i|self.rects[i].unwrap()[3]+gap).sum::<f32>();
        self.offset_y=(desired_top-target_top)/zoom.max(0.25);
        let mut next=next_group.into_iter();
        self.original.iter().map(|i|if self.group.contains(i){next.next().unwrap()}else{*i}).collect()
    }
}
fn move_module_drag(s:&mut State,id:usize,hidden_only:bool,d:&mut Drag,tx:&mut Tx){
    if s.experience.layout.is_none(){return;}
    let x=&mut s.experience;
    if d.phase==Phase::Down {
        let order=crate::studio::order(x);
        let group:Vec<_>=order.iter().copied().filter(|&i|(x.setting(crate::layout_editor::MODULES[i].0)==3)==hidden_only).collect();
        // Entering edit mode may paint before its layout observers deliver.
        // On the first press ask Rune for the actual mounted keyed frames,
        // rather than rejecting that gesture or using an unmeasured estimate.
        let pointer_y=d.window_point()[1];
        // The previous layout observations may already cover the complete current
        // group; in that case initialise synchronously, even for batched input.
        let rects=x.dashboard_module_rects;
        if group.windows(2).all(|ij|rects[ij[0]].zip(rects[ij[1]]).is_some_and(|(a,b)|a[1]<b[1])) {
            if let Some(drag)=ModuleDrag::new(id,order.clone(),group.clone(),rects,pointer_y) {
                x.dashboard_drag=Some(drag);
                x.moving_card=Some(id);
                return;
            }
        }
        let measures=std::rc::Rc::new(std::cell::RefCell::new((group.len(),[None;4])));
        for &i in &group{
            let measures=measures.clone();let original=order.clone();let members=group.clone();
            tx.read_layout(if hidden_only{format!("hidden-card-{i}")}else{format!("dashboard-module-{i}")},move|s:&mut State,rect,_|{
                let mut ready=measures.borrow_mut();
                ready.1[i]=rect;ready.0-=1;
                if ready.0==0 && s.experience.layout.is_some(){
                    s.experience.dashboard_module_rects=ready.1;
                    s.experience.dashboard_drag=ModuleDrag::new(id,original,members,ready.1,pointer_y);
                    s.experience.moving_card=s.experience.dashboard_drag.as_ref().map(|drag|drag.id);
                }
            });
        }
        return;
    }
    let Some(mut drag)=x.dashboard_drag.take().filter(|drag|drag.id==id) else{return;};
    if d.phase==Phase::Up && d.cancelled(){
        x.preview_layout("order",serde_json::json!(drag.original));
        x.moving_card=None;
        tx.animated();
        tx.motion_curve(rune::Curve::tween(0.18,rune::Easing::EASE_OUT));
        return;
    }
    let order=crate::studio::order(x);
    // A click with no real travel must not shift a card even when the pointer
    // is slightly off-center. After movement the full card follows the grab.
    if d.dy.abs()>=4. || drag.offset_y!=0. || order!=drag.original {
        let next=drag.update(drag.press_y+d.dy,&order,&x.dashboard_module_rects,x.zoom());
        if next!=order{x.preview_layout("order",serde_json::json!(next));}
    }
    if d.phase==Phase::Up{x.moving_card=None;}else{x.dashboard_drag=Some(drag);}
    tx.animated();
    tx.motion_curve(rune::Curve::tween(0.18,rune::Easing::EASE_OUT));
}
fn draggable_module_surface(mut section:El,x:&crate::experience::Experience,id:usize)->El {
    if x.layout.is_none(){return section;}
    section=section.on_layout_tx(move|s:&mut State,rect,tx|{
        s.experience.dashboard_module_rects[id]=Some(rect);
        tx.live_only();
    });
    if let Some(drag)=x.dashboard_drag.as_ref().filter(|drag|drag.id==id){
        // Keep only the held card's offset instant. Keyed surrounding cards
        // keep their short frame tween as the draft order changes live.
        section.offset(0.,drag.offset_y).offset_motion(rune::Anim::INSTANT)
            .frame_motion(rune::Anim::INSTANT).paint_order(2)
    }else{
        section.offset_motion(rune::Curve::tween(0.18,rune::Easing::EASE_OUT))
            .frame_motion(rune::Curve::tween(0.18,rune::Easing::EASE_OUT))
    }
}
fn reorder_module(s: &mut State, id: usize, dir: i32, hidden_only: bool) {
    let ids = crate::studio::order(&s.experience);
    let Some(index) = ids.iter().position(|v| *v == id) else { return };
    let fields = ["profiles_size", "target_size", "battery_size", "lights_size"];
    let matches_tray = |s: &State, candidate: usize| {
        let hidden = s.experience.setting(fields[ids[candidate]]) == 3;
        if hidden_only { hidden } else { !hidden }
    };
    let dest = if dir < 0 {
        (0..index).rev().find(|i| matches_tray(s, *i))
    } else {
        (index + 1..ids.len()).find(|i| matches_tray(s, *i))
    };
    if let Some(to) = dest {
        let mut ids = ids;
        ids.swap(index, to);
        if s.experience.layout.is_some() {
            s.experience.preview_layout("order", serde_json::json!(ids));
        } else {
            s.experience.set("order", serde_json::json!(ids), s.live_launch);
        }
    }
}
fn hidden_tray(p: Palette, x: &crate::experience::Experience) -> Option<El> {
    let sizes = ["profiles_size", "target_size", "battery_size", "lights_size"];
    let modules = ["Profiles", "Target", "Battery", "Lights"];
    let hidden: Vec<usize> = crate::studio::order(x).into_iter().filter(|id| x.setting(sizes[*id]) == 3).collect();
    if hidden.is_empty() { return None; }
    let mut tray = panel(p)
        .key("dashboard-hidden-cards")
        .w_full()
        .padding(12.)
        .gap(8.)
        .child(heading(p, "HIDDEN CARDS", "Drag to reorder or show a card"));
    for id in hidden {
        let module = modules[id];
        let field = sizes[id];
        let dragging = x.moving_card == Some(id);
        let mut item=row().key(format!("hidden-card-{id}")).w_full().gap(6.).center_y().flex_wrap().no_window_drag()
            .child(crate::experience::chip(p, if dragging { "Release to place" } else { "Drag to reorder" })
                .key(format!("hidden-drag-{id}"))
                .label(format!("Drag hidden {module} card"))
                .on_drag(move |s: &mut State, d: &mut rune::Drag, tx: &mut rune::Tx| {
                    if s.experience.layout.is_some(){move_module_drag(s,id,true,d,tx);}else{
                        s.experience.moving_card = (d.phase != rune::Phase::Up).then_some(id);
                        if d.phase == rune::Phase::Up && !d.cancelled() && d.dy.abs() >= 16. {
                            reorder_module(s, id, if d.dy > 0. { 1 } else { -1 }, true);
                        }
                    }
                }))
            .child(label(module, 12., 650., TEXT).grow(1.).min_w(70.))
            .child(crate::experience::chip(p, "Move up").key(format!("hidden-up-{id}")).label(format!("Move hidden {module} up"))
                .on_press(move |s: &mut State| reorder_module(s, id, -1, true)))
            .child(crate::experience::chip(p, "Move down").key(format!("hidden-down-{id}")).label(format!("Move hidden {module} down"))
                .on_press(move |s: &mut State| reorder_module(s, id, 1, true)))
            .child(crate::experience::chip(p, "Show").key(format!("dashboard-show-{id}")).label(format!("Show {module} card"))
                .on_press(move |s: &mut State| {
                    if s.experience.layout.is_some() {
                        s.experience.preview_layout(field, serde_json::json!(0));
                    } else {
                        s.experience.set(field, serde_json::json!(0), s.live_launch);
                    }
                }));
        item=draggable_module_surface(item,x,id);
        tray=tray.child(item);
    }
    Some(tray)
}
fn right(p: Palette, s: &Snapshot, m: &DeckView, controls: Option<&DashboardControls>, right_w: f32,x:&crate::experience::Experience) -> El {
    let editing=x.layout.is_some();
    // No profile/target mutation or slider gesture can compete with moving a
    // layout card; final emergency Stop remains on the separate left control.
    let controls=if editing{None}else{controls};
    let ready = fresh_puffco(s, m);
    let active = active_profile(s, m);
    let (_, _, _, battery) = device_status(s, m);
    let dev = if ready { s.device.as_ref() } else { None };
    let chamber = dev.map(|d| d.chamber.label()).unwrap_or("--");
    let dabs = dev
        .map(|d| d.dabs_total.to_string())
        .unwrap_or_else(|| "--".into());
    let odom = dev
        .map(|d| format!("{} cycles", d.odom_cycles))
        .unwrap_or_else(|| "--".into());
    let fw = dev
        .and_then(|d| (!d.fw.is_empty()).then_some(d.fw.as_str()))
        .unwrap_or("--");
    let setting = controls
        .and_then(|g| g.draft.as_ref().map(SetpointDraft::value_f))
        .or_else(|| active.map(|v| v.temp_f));
    let title = "Target setpoint";
    let active_name = active
        .map(|v| v.name.as_str())
        .unwrap_or("No active flash profile");
    let light = if ready {
        if s.lantern.active {
            format!(
                "{} active",
                s.lantern.kind.map(|k| k.name()).unwrap_or("Lighting")
            )
        } else {
            "No active device lighting".into()
        }
    } else {
        "Device lighting unavailable".into()
    };
    let sizes = ["profiles_size", "target_size", "battery_size", "lights_size"];
    let order = crate::studio::order(x);
    let mut stack = col().gap(12.);
    if let Some(pin) = crate::studio::pin(s, x) {
        stack = stack.child(label(pin, 12., 600., p.primary).wrap());
    }
    for id in order {
        let mode = x.setting(sizes[id]);
        if mode == 3 { continue; }
        let card = match id {
            0 => flash_profiles_grid(p, s, m, controls, right_w),
            1 => panel(p)
                .padding(15.0)
                .gap(12.0)
                .child(heading(p, title, active_name))
                .child(row().w_full().center().child(
                    col().key("dashboard-setpoint-cluster").w((right_w-32.).clamp(1.,560.)).min_w(0.).gap(12.)
                .child(
                    row()
                        .center_y()
                        .justify_between()
                        .child(mono(number(setting, "\u{00b0}F"), 32.0, TEXT))
                        .child(
                            row()
                                .gap(5.0)
                                .child(draft_chip(p, s, controls, "-5", TargetEdit::Minus))
                                .child(draft_chip(p, s, controls, "+5", TargetEdit::Plus)),
                        ),
                )
                .child(target_slider(p, s, controls, setting))
                .child(row().w_full().justify_between()
                    .child(label(format!("{TARGET_MIN_F:.0}\u{00b0}F"),11.,500.,MUTED))
                    .child(label(format!("{TARGET_MAX_F:.0}\u{00b0}F"),11.,500.,MUTED)))
                .child(
                    row().w_full().flex_wrap()
                        .gap(6.0)
                        .child(draft_chip(p, s, controls, "450", TargetEdit::Preset(450.)))
                        .child(draft_chip(p, s, controls, "485", TargetEdit::Preset(485.)))
                        .child(draft_chip(p, s, controls, "520", TargetEdit::Preset(520.)))
                        .child(draft_chip(p, s, controls, "Reset", TargetEdit::Reset)),
                )
                .child(row().w_full().h(40.).min_h(40.).child(apply_target(p,s,controls)))
                .child(label(
                    if controls.is_some() {
                        if s.reset_target_f.is_some() { "Reset restores the original setpoint. Select Apply to save." } else { "Edits stay local until Apply." }
                    } else if editing {
                        "Finish layout editing to use device controls."
                    } else {
                        "Physical controls require an explicit owned live session."
                    },
                    11.0,
                    400.0,
                    MUTED,
                ).min_w(0.).wrap()))),
            2 => panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(
                    p,
                    "Hardware and battery",
                    if ready {
                        "Device telemetry"
                    } else {
                        "Read-only / offline"
                    },
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(stat(p, "T", "Chamber", chamber))
                        .child(stat(p, "#", "Lifetime sessions", &dabs)),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(stat(p, "#", "Odometer", &odom))
                        .child(stat(p, "F", "Firmware", fw)),
                )
                .child(
                    row()
                        .justify_between()
                        .child(label("Battery level", 11.0, 500.0, MUTED))
                        .child(mono(number(battery, "%"), 11.0, DIM)),
                )
                .child(progress(p, battery.unwrap_or(0.0) / 100.0, p.secondary)),
            _ => panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(p, "Mood lights", "Device actions disabled"))
                .child(label(&light, 14.0, 600.0, MUTED)),
        };
        let sized = match mode {
            1 => card.py(9.).gap(6.),
            2 => card.py(24.).gap(16.),
            _ => card,
        };
        let mut section = col().w_full().gap(5.).key(format!("dashboard-module-{id}"));
        if x.layout.is_some() {
            let (field, module) = crate::layout_editor::MODULES[id];
            let size = ["Normal", "Small", "Large"][mode.min(2) as usize];
            let dragging = x.moving_card == Some(id);
            let handle = row().key(format!("module-controls-{id}")).w_full().gap(4.).center_y().flex_wrap().no_window_drag()
                .child(row().grow(1.).min_w(82.).h(32.).center_y().px(6.).gap(5.).radius(9.).no_window_drag()
                    .fill(ca(p.primary,if dragging{0.28}else{0.10})).hover_brightness(1.14)
                    .key(format!("dashboard-drag-{id}")).cursor(rune::Cursor::Grab).help("Drag to reorder")
                    .child(col().gap(3.).child(el().size(11.,2.).fill(c(p.primary))).child(el().size(11.,2.).fill(c(p.primary))))
                    .child(label(module,11.,600.,TEXT))
                    .on_drag(move|s:&mut State,d:&mut rune::Drag,tx:&mut rune::Tx|move_module_drag(s,id,false,d,tx)))
                .child(crate::experience::chip(p, "↑").key(format!("dashboard-up-{id}")).label(format!("Move {module} up")).on_press(move|s:&mut State|reorder_module(s,id,-1,false)))
                .child(crate::experience::chip(p, "↓").key(format!("dashboard-down-{id}")).label(format!("Move {module} down")).on_press(move|s:&mut State|reorder_module(s,id,1,false)))
                .child(crate::experience::chip(p,size).key(format!("dashboard-resize-{id}")).label(format!("Resize {module}: {size}")).on_press(move|s:&mut State|{
                    s.experience.preview_layout(field,serde_json::json!((mode.min(2)+1)%3));
                }))
                .child(crate::experience::chip(p,"Hide").key(format!("dashboard-hide-{id}")).on_press(move|s:&mut State|{
                    s.experience.preview_layout(field,serde_json::json!(3));
                }));
            section=section.child(handle);
            // The card body is a second grip in edit mode; its physical
            // controls are already disabled and the dedicated actions above
            // remain separate from this gesture.
            section=section.child(col().key(format!("dashboard-card-body-{id}")).w_full().cursor(rune::Cursor::Grab)
                .no_window_drag().on_drag(move|s:&mut State,d:&mut Drag,tx:&mut Tx|move_module_drag(s,id,false,d,tx)).child(sized));
        }else{section=section.child(sized);}
        stack = stack.child(draggable_module_surface(section,x,id));
    }
    stack
}
fn landing_feature(page: usize, title: &'static str, accent: u32) -> El {
    row().key(format!("landing-feature-{page}")).role("button").label(title)
        .focusable(true).grow(1.).min_w(0.).h(66.).radius(17.).px(14.).gap(12.).center_y()
        .fill(ca(0xffffff,0.055)).border(1.,ca(0xffffff,0.12))
        .with_feedback(accent,true).on_press(move |s: &mut State| s.page(page))
        .child(tile(crate::NAV[page].3,accent,34.))
        .child(label(title,13.,600.,TEXT).grow(1.).min_w(0.).wrap())
        .child(label("›",20.,500.,accent))
}
// Reserve room for the static reflective glass rim. Retain the existing
// width budget so responsive card geometry does not change with this style fix.
fn deck_hover_clearance(width:f32)->f32 {
    // Preserve the established conservative rim clearance even though panels
    // no longer expand on hover.
    (width*0.00075).ceil().max(2.)+2.
}
fn deck_inner_width(width:f32)->f32 { (width-2.*deck_hover_clearance(width)).max(2.) }
fn disconnected_landing(p:Palette,snap:&Snapshot,model:&DeckView,viewport_width:f32,x:&crate::experience::Experience,reduced:bool)->El {
    let gutter=deck_hover_clearance(viewport_width);
    let width=deck_inner_width(viewport_width);
    let busy=matches!(model.device,DeviceView::Connecting)||snap.scan.scanning;
    let small=width<800.;
    let expanded=x.pairing_help;
    let mut details=col().grow(1.).min_w(0.).gap(12.)
        .child(label(if busy {"BLUETOOTH  /  IN PROGRESS"} else if snap.carta.as_ref().is_some_and(|c|!c.connected) {"CARTA DISCONNECTED"} else {"BLUETOOTH"},11.,650.,p.secondary))
        .child(crate::optics::pairing_title(p,small,reduced || expanded || busy))
        .child(label("See live temperature and battery. CARTA devices support monitoring only.",13.5,450.,MUTED).wrap());
    if busy {
        let status = if snap.scan.scanning { "Looking for nearby Bluetooth LE devices..." }
            else if snap.connection.detail.trim().is_empty() { "Connecting over Bluetooth LE..." }
            else { snap.connection.detail.as_str() };
        details = details.child(label(status, 12.5, 500.0, p.primary).wrap());
    }
    if let DeviceView::Error(message) = &model.device {
        details = details.child(label("Connection failed", 12.5, 600.0, 0xff727a))
            .child(label(if message.trim().is_empty() { "The device could not be reached." } else { message.as_str() }, 12.0, 400.0, MUTED).wrap());
    }
    if let Some(error) = snap.scan.error.as_ref() {
        details = details.child(label("Scan issue", 12.5, 600.0, 0xff727a))
            .child(label(error, 12.0, 400.0, MUTED).wrap());
    }
    let button_text = if busy { "View device picker" } else { "Find my device" };
    details=details.child(row().gap(10.).center_y().flex_wrap().mt(6.)
        .child(row().key("dashboard-open-device-picker").role("button").label(button_text)
            .focusable(true).px(22.).h(44.).radius(22.).center().gap(8.)
            .fill(c(p.primary)).border(1.,ca(0xffffff,0.3)).cursor(rune::Cursor::Pointer)
            .focus_ring(2.,2.,c(p.primary)).hover_brightness(1.09).press_scale(0.966)
            .on_press(|s:&mut State|s.overlay(crate::navigation_model::Overlay::DevicePicker))
            .child(crate::icon("\u{E30C}",17.,0x0c1105,false))
            .child(label(button_text,13.,650.,0x0c1105)))
        .child(el().key("pairing-help").role("button").label("Pairing help").checked(expanded)
            .h(38.).px(12.).center().radius(14.).focusable(true).with_feedback(p.secondary,true)
            .on_press(|s:&mut State|s.experience.pairing_help=!s.experience.pairing_help)
            .child(label(if expanded{"Hide steps"}else{"Pairing help"},13.,550.,p.secondary))));
    let hero_content = if width < 510. {
        col().w_full().gap(14.).child(details)
    } else {
        row().w_full().center_y().gap(if small{12.}else{28.}).child(details)
            .child(crate::optics::signal(p,if small{148.}else{210.},busy,x.setting("ambient")==1))
    };
    let mut hero=panel(p).key("dashboard-pairing-card").w_full().padding(if small{18.}else{26.}).gap(16.)
        .child(hero_content);
    if expanded {
        let mut steps=col().key("pairing-steps").w_full().gap(10.).padding(16.).radius(16.).fill(ca(p.base,0.35));
        for (i,step) in ["Wake your CARTA or put your Puffco in pairing mode.","Close other device apps. Choose Find my device, then Scan.","Select Connect for Puffco or Monitor for CARTA."].into_iter().enumerate(){
            steps=steps.child(row().center_y().gap(12.).child(mono(format!("0{}",i+1),11.,p.secondary))
                .child(label(step,13.,500.,TEXT).grow(1.).wrap()));
        }
        hero=hero.child(steps);
    }
    let content_links=(if width < 510. { col() } else { row() }).w_full().gap(12.)
        .child(landing_feature(1,"Design a heat curve",p.iris))
        .child(landing_feature(4,"Review sessions",p.secondary));
    let mut content=col().key("dashboard-disconnected").w_full().grow(1.)
        .scroll(ScrollSpec::default()).py(4.).px(gutter).gap(14.).child(hero)
        .child(label("Available offline",14.,600.,TEXT).mt(5.))
        .child(content_links);
    if model.daily.completed && !model.daily.dismissed {
        content = content.child(daily_card(p, model, width));
    }
    content
}


fn carta_monitor(p: Palette, snap: &Snapshot, model: &DeckView, viewport_width: f32) -> El {
    let gutter=deck_hover_clearance(viewport_width);
    let width=deck_inner_width(viewport_width);
    let (status, _, temperature, _) = device_status(snap, model);
    let DeviceView::CartaReadOnly { connected, sample, .. } = &model.device else { return el() };
    let (title, hint) = if !connected {
        ("Disconnected", "Wake your CARTA, open Device and scan again.")
    } else if snap.carta.as_ref().is_some_and(|c| c.stale) {
        ("Status paused", "Keep your CARTA awake and close other device apps. If readings do not resume, disconnect and scan again.")
    } else if sample.is_none() {
        ("Waiting for status", "Bluetooth is connected. Readings appear after the first valid status packet.")
    } else {
        ("Live status", "Read only · Use your CARTA to change settings.")
    };
    let mut info = panel(p).w_full().padding(18.).gap(12.)
        .child(row().w_full().center_y().gap(8.).flex_wrap()
            .child(label(title, 23., 650., TEXT).role("status"))
            .child(pill("Monitor only", p.secondary).key("carta-monitor-mode")))
        .child(label(hint, 13., 450., MUTED).wrap());
    if let Some(v) = sample {
        let preset = v.preset_label();
        let setting = v.reported_setting_f().map(|f|format!("{f:.0}°F")).unwrap_or_else(||"Unavailable".into());
        let battery = v.battery_display();
        let time = format!("{}:{:02}", v.remaining_s / 60, v.remaining_s % 60);
        info = info.child(row().center_y().justify_between()
                .child(label(v.battery_label(), 14., 500., MUTED))
                .child(mono(battery, 22., if v.reported_battery_percent().is_some() { p.primary } else { MUTED })));
        if v.charging.is_none() {
            info=info.child(label(v.charging_label(),11.5,500.,MUTED).role("status"));
        }
        // A missing reading has no level bar; empty is reserved for a reported 0%.
        if let Some(level) = v.reported_battery_percent() {
            info = info.child(progress(p, f64::from(level) / 100., p.primary).key("carta-battery-progress"));
        }
        info = info.child(row().gap(8.)
                .child(stat(p, "°", "Reported setting", &setting))
                .child(stat(p, "#", "Selection", &preset)))
            .child(row().gap(8.)
                .child(stat(p, "◷", "Remaining", &time))
                .child(stat(p, "◎", "Atomizer", if v.atomizer_present { "Attached" } else { "Absent" })))
            .child(label("Clock sync is attempted on connection. Presets stay on your CARTA.", 11.5, 400., DIM).wrap());
    }
    let subtitle = match sample {
        Some(v) if !v.atomizer_present => "No atomizer",
        Some(_) if temperature.is_some() => "Live temperature",
        _ => "No reading",
    };
    let dial = panel(p).grow(1.).gap(12.).padding(16.)
        .child(row().center_y().child(pill(status, p.secondary)))
        .child(gauge(p,temperature,temperature,subtitle,None,true,false,if width<730. {width}else{(width-12.)*0.5}));
    let layout = (if width < 730. { col() } else { row() }).gap(12.).w_full()
        .child(dial).child(col().key("carta-monitor-info").grow(1.).min_w(0.).child(info));
    let mut monitor = col().key("carta-monitor").grow(1.).w_full().gap(12.).scroll(ScrollSpec::default()).py(4.).px(gutter)
        .child(layout);
    if !model.daily.dismissed {
        monitor = monitor.child(daily_card(p, model, width));
    }
    monitor
}

pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &DeckView,
    controls: Option<&DashboardControls>,
    viewport: (f32, f32),x:&crate::experience::Experience,reduced:bool,
) -> El {
    if matches!(model.device, DeviceView::CartaReadOnly { connected:true,.. }) {
        return carta_monitor(p, snap, model, viewport.0);
    }
    if matches!(model.device, DeviceView::Disconnected { .. } | DeviceView::Connecting | DeviceView::Error(_) | DeviceView::CartaReadOnly {connected:false,..}) {
        return disconnected_landing(p, snap, model, viewport.0,x,reduced);
    }
    // Fast paired telemetry may arrive while the full device snapshot is
    // still being assembled. Render it immediately but never mix it with
    // old control eligibility. All final dispatch guards remain unchanged.
    let gated_controls = controls.filter(|_| model.state_pending(snap))
        .cloned().map(|g| g.with_display_state(snap, model));
    let controls = gated_controls.as_ref().or(controls);
    let single_w = deck_inner_width(viewport.0);
    let available = (single_w - 12.0).max(2.0);
    let sizes = ["profiles_size", "target_size", "battery_size", "lights_size"];
    let has_right = crate::studio::order(x).into_iter().any(|id| x.setting(sizes[id]) != 3);
    let stacked = available < 720.0;
    let ratio = crate::layout_editor::split(x);
    let left_w = if stacked || !has_right {
        single_w
    } else {
        (available * ratio).clamp(370.0, available - 340.0)
    };
    let right_w = if stacked { single_w } else { available - left_w };
    let mut page = col().w_full().grow(1.0).scroll(ScrollSpec::default()).py(4.0).px(deck_hover_clearance(viewport.0)).gap(10.0);
    if x.layout.is_some(){page=page.scroll_drag_auto_scroll(rune::DragAutoScroll::new(42.,480.).on_pointer_drag(true));}
    if let Some(tray) = hidden_tray(p, x) { page = page.child(tray); }
    if stacked || !has_right {
        let mut column = col().w_full().gap(12.0)
            .child(left(p, snap, model, controls, (left_w, viewport.1), x.setting("plot")).w(left_w).min_w(0.0));
        if has_right {
            column = column.child(right(p, snap, model, controls, right_w, x).key("dashboard-right").w(right_w).min_w(0.0));
        }
        page.child(column)
    } else {
        page.child(row().w_full().gap(12.0)
            .child(left(p, snap, model, controls, (left_w, viewport.1), x.setting("plot")).w(left_w).min_w(0.0))
            .child(right(p, snap, model, controls, right_w, x).key("dashboard-right").w(right_w).min_w(0.0)))
    }
}
/// Device-free capture of exactly the nested Flash Profiles surface in both
/// resting and hovered frames. Never connects or reads any user data.
#[cfg(feature = "devtools")]
pub(crate) fn profile_hover_fixture(s: &mut State, hovered:bool) {
    use dewpoint_core::{fields::{Family, OpState}, snapshot::DeviceInfo};
    let mut snap = Snapshot::default();
    snap.connection.status = ConnStatus::Connected;
    snap.device = Some(DeviceInfo { name: "Synthetic Peak".into(), serial: "SYNTHETIC-PROFILE-HOVER".into(), family: Family::Peak, is_demo: true, ..Default::default() });
    snap.active_slot = Some(0);
    snap.live.state = OpState::Idle;
    snap.live.updated_ms = now_ms();
    snap.live.battery_pct = 80.;
    snap.live.temp_display_epoch = Some(1);
    for (i, profile) in snap.profiles.iter_mut().enumerate() {
        profile.name = ["Synthetic Flavor", "Synthetic Balanced", "Synthetic Strong", "Synthetic Vapor"][i].into();
        profile.temp_f = [500., 505., 510., 565.][i];
        profile.duration_s = [80., 60., 80., 110.][i];
    }
    *s = State::from_preview_snapshot(snap);
    s.glass = crate::glass_surface_candidate::Glass([2,1,2]);
    s.page(0);
    if hovered { rune::scene_hover("dashboard-slot-1"); }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::{State, core_bridge::ActionOutcome, view};
    use rune::Runtime;

    #[test]
    fn accent_foreground_selects_black_or_white_for_accessible_contrast() {
        assert_eq!(button_ink(0x000000), 0xffffff);
        assert_eq!(button_ink(0xffffff), 0x000000);
        assert_eq!(button_ink(0xff6b7d), 0x000000);
        assert_eq!(button_ink(0x4a1c56), 0xffffff);
    }

    #[test]
    fn flash_profile_selection_is_explicit_not_only_color() {
        fn render(_: &(), _: &mut rune::Cx<()>) -> El {
            let p=crate::palette::THEMES[0];
            col().gap(8.).child(profile(p,1,"Alpha","525F / 80s",0xdddddd,true,160.))
                .child(profile(p,2,"Beta","510F / 60s",0xdddddd,false,160.))
        }
        let mut rt=Runtime::new((),render,(220.,300.),rune::Env::new(true,1.));
        rt.frame(0.);
        let text=rt.elements().into_iter().filter_map(|e|e.text).collect::<Vec<_>>();
        assert!(text.iter().any(|t|t=="Slot 1 \u{00b7} Active"));
        assert!(text.iter().any(|t|t=="Slot 2"));
        assert!(!text.iter().any(|t|t=="Slot 2 \u{00b7} Active"));
    }

    #[test]
    fn confirmed_idle_only_renders_start_and_uncertain_or_heating_keeps_stop() {
        use dewpoint_core::{fields::{Family, OpState}, snapshot::DeviceInfo};
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.connection.device_id = Some("control-fixture".into());
        snap.device = Some(DeviceInfo { serial: "control-fixture".into(), family: Family::Peak, ..Default::default() });
        snap.live.state = OpState::Idle;
        snap.live.updated_ms = now_ms();
        snap.live.temp_display_epoch = Some(1);
        fn controls(s:&Snapshot)->Option<DashboardControls> {
            DashboardControls::capture(Some(SessionMode::CallerOwnedStore),true,false,s,false,None)
        }
        let show = |s: &Snapshot, gate: Option<&DashboardControls>, heating| {
            let model=DeckView::from_snapshot(s,&Default::default(),std::time::Instant::now());
            session_action_visibility(s,&model,gate,heating)
        };
        let gate = controls(&snap).unwrap();
        assert_eq!(show(&snap,Some(&gate),false),(true,false));
        let gate = gate.with_pending_device(Some(PendingDevice::Start));
        assert_eq!(show(&snap,Some(&gate),false),(false,true));
        snap.live.stale = true;
        assert_eq!(show(&snap,controls(&snap).as_ref(),false),(false,true));
        snap.live.stale = false;
        let mut age_gate = controls(&snap).unwrap();
        age_gate.now = snap.live.updated_ms + crate::control_intents::MAX_TELEMETRY_AGE_MS + 1;
        assert_eq!(show(&snap,Some(&age_gate),false),(false,true));
        snap.live.state = OpState::Unknown;
        assert_eq!(show(&snap,controls(&snap).as_ref(),false),(false,true));
        snap.live.state = OpState::Preheat;
        snap.live.heating = true;
        assert_eq!(show(&snap,controls(&snap).as_ref(),true),(false,true));
        snap.live.state = OpState::Idle;
        snap.live.heating = false;
        snap.session.active = true;
        assert_eq!(show(&snap,controls(&snap).as_ref(),true),(false,true));
    }
    #[test]
    fn nested_flash_profile_hover_keeps_each_card_after_parent_blur() {
        fn view(s:&State,_:&mut rune::Cx<State>)->El {
            let snap=s.bridge.snapshot();
            let model=DeckView::from_snapshot(&snap,&Default::default(),std::time::Instant::now());
            let palette=Palette { glass:crate::glass_surface_candidate::Glass([2,1,2]), ..crate::palette::THEMES[0] };
            col().size(530.,300.).padding(8.).child(flash_profiles_grid(palette,&snap,&model,None,498.))
        }
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(Default::default());
        snap.active_slot=Some(0);
        snap.live.updated_ms=now_ms();
        let mut rt=Runtime::new(State::from_preview_snapshot(snap),view,(530.,300.),rune::Env::new(true,1.));
        rt.frame(0.);
        // Glass material effects can reside in composited spatial layers,
        // where raw instance coordinates are not the screen rect. Ask the
        // runtime for actual visible surfaces painted above each tile.
        let outer="dashboard-flash-profiles";
        for round in 0..2 {
            for slot in 1..=4 {
                let key=format!("dashboard-slot-{slot}");
                let point=rt.find(&key).expect("profile tile");
                rt.pointer_move(point.0,point.1);
                rt.frame(0.3);
                for i in 1..=4 {
                    let tile=format!("dashboard-slot-{i}");
                    let elements=rt.elements();
                    let parent=elements.iter().find(|e|e.key.as_deref()==Some(outer)).expect(outer).visible;
                    let child=elements.iter().find(|e|e.key.as_deref()==Some(tile.as_str())).expect("tile").visible;
                    let cover=rt.drawn_above(&tile).iter().any(|surface|{
                        let r=surface.rect;
                        r[2]>=parent[2]-2. && r[3]>=parent[3]-2.
                            && r[0]<=child[0]+1. && r[1]<=child[1]+1.
                            && r[0]+r[2]>=child[0]+child[2]-1. && r[1]+r[3]>=child[1]+child[3]-1.
                    });
                    assert!(!cover,"round {round}, hover {slot}: parent glass cannot cover tile {i}");
                    let text=format!("dashboard-slot-name-{i}");
                    let label=rt.elements().into_iter().find(|e|e.key.as_deref()==Some(&text)).expect("slot text");
                    assert!(label.visible[2]>0. && label.visible[3]>0. && label.opacity>0.);
                }
            }
            rt.pointer_move(0.,0.);
            rt.frame(0.4);
        }
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
    #[test]
    fn pairing_card_hover_stays_inside_the_scroll_viewport_edges() {
        let mut state = State::default();
        state.page(0);
        let mut rt = Runtime::new(state, crate::view, (1180., 760.), rune::Env::new(true, 1.));
        rt.frame(0.);
        let get = |rt: &Runtime<State>, key: &str| rt.elements().into_iter()
            .find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("missing {key}"));
        let scroller = get(&rt, "dashboard-page");
        let card = get(&rt, "dashboard-pairing-card");
        let resting_rect = card.rect;
        assert!(card.rect[1] >= scroller.rect[1] + 3.9, "top hover clearance: {:?} / {:?}", card.rect, scroller.rect);
        let (x, y) = rt.find("dashboard-pairing-card").expect("pairing card");
        rt.pointer_move(x, y);
        rt.frame(0.2);
        let card = get(&rt, "dashboard-pairing-card");
        assert!((card.scale - 1.).abs() < 0.00001, "the passive card stays at rest: {card:?}");
        assert_eq!(card.rect, resting_rect, "pointer hover must not move the card");
        assert!(card.rect[1] >= scroller.rect[1] && card.rect[1] + card.rect[3] <= scroller.rect[1] + scroller.rect[3],
            "hovered card must stay within its scroll clip: {:?} / {:?}", card.rect, scroller.rect);
    }

    #[test]
    fn daily_hover_rim_stays_inside_scroll_clip_at_narrow_and_full_widths() {
        for (size, scale, connected) in [((720.,960.),1.25,true),((1180.,960.),1.,true),((1440.,960.),1.25,false)] {
            let mut snap=Snapshot::default();
            if connected {
                snap.connection.status=ConnStatus::Connected;
                snap.device=Some(Default::default());
                snap.live.updated_ms=now_ms();
            }
            snap.daily=dewpoint_core::daily::DailyInfo {
                id:"rim-fixture".into(),title:"Precision challenge".into(),description:"Keep daily card glass inside the scroll clip.".into(),
                progress:1.,goal:1.,unit:"sessions".into(),completed:true, ..Default::default()
            };
            let mut state=State::from_preview_snapshot(snap);
            state.page(0);
            let mut rt=Runtime::new(state,crate::view,size,rune::Env::new(true,scale));
            rt.frame(0.);
            let get=|rt:&Runtime<State>, key:&str|rt.elements().into_iter().find(|e|e.key.as_deref()==Some(key)).expect(key);
            let resting=get(&rt,"dashboard-daily-challenge");
            assert!(resting.visible[2]>0. && resting.visible[3]>8., "card not visible at {size:?}");
            let x=resting.visible[0]+resting.visible[2]/2.;
            let y=resting.visible[1]+resting.visible[3]/2.;
            rt.pointer_move(x,y);
            rt.frame(0.2);
            rt.frame(0.3);
            let card=get(&rt,"dashboard-daily-challenge");
            let page=get(&rt,"dashboard-page");
            assert!((card.scale-resting.scale).abs()<0.00001 && (card.scale-1.).abs()<0.00001,
                "passive daily card has no hover scaling: {size:?}");
            assert_eq!(card.rect, resting.rect, "passive daily card has stable geometry on hover: {size:?}");
            // Leave at least one logical pixel for the glass's reflective rim on
            // each horizontal edge, not merely a nonempty clipped rectangle.
            assert!(card.rect[0]>=page.visible[0]+1. && card.rect[0]+card.rect[2]<=page.visible[0]+page.visible[2]-1.,
                "hover rim crosses page clip at {size:?}: {:?} vs {:?}",card.rect,page.visible);
            assert!(card.visible[2]+0.5>=card.rect[2],"hover rim clipped at {size:?}");
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
    #[test]
    fn retired_incomplete_daily_has_no_progress_or_reward_controls() {
        let mut snap=Snapshot::default();
        snap.daily=dewpoint_core::daily::DailyInfo {retired:true,id:"retired".into(),title:"Old task".into(),description:"Old instructions".into(),progress:1.,goal:2.,..Default::default()};
        fn render(state:&State,cx:&mut rune::Cx<State>)->El {
            let snap=state.bridge.snapshot();
            let model=DeckView::from_snapshot(&snap,&Default::default(),std::time::Instant::now());
            let width=cx.window_size().0;
            daily_card(crate::palette::THEMES[0],&model,width).w(width)
        }
        for (width,scale) in [(310.,1.25),(650.,1.)] {
            let mut rt=Runtime::new(State::from_preview_snapshot(snap.clone()),render,(width,480.),rune::Env::new(true,scale));
            rt.frame(0.);
            let elements=rt.elements();
            assert!(elements.iter().any(|e|e.text.as_deref()==Some("RETIRED")));
            assert!(!elements.iter().any(|e|e.text.as_deref()==Some("IN PROGRESS")||e.text.as_deref()==Some("Old instructions")));
            for key in ["dashboard-daily-progress-text","daily-Reroll","daily-Dismiss","dashboard-daily-streak"] {
                assert!(!elements.iter().any(|e|e.key.as_deref()==Some(key)),"unexpected retired control {key}");
            }
        }
    }
    #[test]
    fn daily_badges_and_wrapped_copy_stay_inside_card_at_narrow_width_and_dpi() {
        let mut snap=Snapshot::default();
        snap.daily=dewpoint_core::daily::DailyInfo {
            id:"fixture".into(),title:"Precision challenge".into(),description:"Keep your dashboard card copy readable even when a longer challenge description spans multiple lines.".into(),
            progress:4.,goal:4.,unit:"sessions".into(),completed:true,can_reroll:true,streak:0,
            earned_xp_today:120, ..Default::default()
        };
        fn render(state:&State,cx:&mut rune::Cx<State>)->El {
            let snap=state.bridge.snapshot();
            let model=DeckView::from_snapshot(&snap,&Default::default(),std::time::Instant::now());
            let width=cx.window_size().0;
            daily_card(crate::palette::THEMES[0],&model,width).w(width)
        }
        for (width,scale) in [(310.,1.25),(490.,1.0),(490.,1.25),(650.,1.25)] {
            let mut rt=Runtime::new(State::from_preview_snapshot(snap.clone()),render,(width,620.),rune::Env::new(true,scale));
            rt.frame(0.0);
            let elements=rt.elements();
            let rect=|k:&str| elements.iter().find(|e|e.key.as_deref()==Some(k)).unwrap_or_else(||panic!("missing {k}")).rect;
            let outer=rect("dashboard-daily-challenge");
            for key in ["dashboard-daily-streak","dashboard-daily-description","dashboard-daily-status","dashboard-daily-progress-text","daily-Reroll","daily-Dismiss"] {
                let r=rect(key);
                assert!(r[0]>=outer[0] && r[0]+r[2]<=outer[0]+outer[2]+1.,"daily width overflow {key}, {width}/{scale}: {r:?} vs {outer:?}");
                assert!(r[1]>=outer[1] && r[1]+r[3]<=outer[1]+outer[3]+1.,"daily height overflow {key}, {width}/{scale}: {r:?} vs {outer:?}");
            }
            if width<520. { assert!(rect("dashboard-daily-streak")[1]>=rect("dashboard-daily-description")[1]+rect("dashboard-daily-description")[3]-1.); }
        }
    }

    #[test]
    fn flash_profiles_grid_contains_equal_width_xl_tiles_at_minimum_default_and_dpi() {
        use dewpoint_core::{fields::{Family,OpState},snapshot::DeviceInfo};
        let mut snap = Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(DeviceInfo {family:Family::Peak, name:"Fixture Peak".into(),..Default::default()});
        snap.active_slot=Some(0);
        snap.live.state=OpState::Idle;
        snap.live.updated_ms=now_ms();
        for (i,profile) in snap.profiles.iter_mut().enumerate() {
            profile.name=if i==3 { "ExtendedProfileNameWithoutAnySpaces".into() } else { format!("Profile {i}") };
            profile.temp_f=565.;
            profile.duration_s=110.;
            profile.intensity=if i>=2 {1.5} else {1.0};
        }
        fn render(state:&State,cx:&mut rune::Cx<State>)->El {
            let snap=state.bridge.snapshot();
            let model=DeckView::from_snapshot(&snap,&Default::default(),std::time::Instant::now());
            let width=cx.window_size().0;
            flash_profiles_grid(crate::palette::THEMES[0],&snap,&model,None,width).w(width)
        }
        for (width,scale,stacked) in [(240.,1.25,true),(382.,1.0,false),(382.,1.25,false),(496.,1.25,false)] {
            let mut rt=Runtime::new(State::from_preview_snapshot(snap.clone()),render,(width,700.),rune::Env::new(true,scale));
            rt.frame(0.0);
            let elems=rt.elements();
            let rect = |key:&str| elems.iter().find(|e|e.key.as_deref()==Some(key)).unwrap_or_else(||panic!("missing {key}")).rect;
            let outer=rect("dashboard-flash-profiles");
            let tiles=(1..=4).map(|n|rect(&format!("dashboard-slot-{n}"))).collect::<Vec<_>>();
            for (i,tile) in tiles.iter().enumerate() {
                assert!((tile[2]-tiles[0][2]).abs()<=1., "unequal slot widths at {width}/{scale}: {tiles:?}");
                assert!(tile[0]>=outer[0]+14. && tile[0]+tile[2]<=outer[0]+outer[2]-14., "tile outside parent at {width}/{scale}: {tile:?} vs {outer:?}");
                let detail=rect(&format!("dashboard-slot-detail-{}",i+1));
                assert!(detail[0]>=tile[0] && detail[0]+detail[2]<=tile[0]+tile[2]+1., "detail width at {width}/{scale}: {detail:?} vs {tile:?}");
                assert!(detail[1]>=tile[1] && detail[1]+detail[3]<=tile[1]+tile[3]+1., "detail height at {width}/{scale}: {detail:?} vs {tile:?}");
                let name=rect(&format!("dashboard-slot-name-{}",i+1));
                assert!(name[0]+name[2]<=tile[0]+tile[2]+1.);
            }
            assert_eq!((tiles[0][0]-tiles[1][0]).abs()<=1.,stacked);
            assert!(elems.iter().any(|e|e.key.as_deref()==Some("dashboard-slot-detail-4") && e.text.as_deref()==Some("565F / 110s / XL")));
        }
    }

    #[test]
    fn observed_peak_xl_dashboard_slot_has_label_and_can_select_without_authorizing_heat() {
        use dewpoint_core::{fields::{ChamberType, Family, OpState}, snapshot::{DeviceInfo, HeaterRawStatus}};
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture".into());
        s.device = Some(DeviceInfo {
            serial: "fixture".into(),
            family: Family::Peak,
            chamber: ChamberType::Unknown,
            ..Default::default()
        });
        s.active_slot = Some(0);
        s.profiles[1].intensity = 1.5;
        s.live.state = OpState::Idle;
        s.live.temp_display_epoch = Some(1);
        s.live.updated_ms = now_ms();
        s.live.temp_f = 75.94;
        s.live.heater_raw_f = Some(75.97);
        s.live.heater_raw_status = HeaterRawStatus::Measured;
        s.live.battery_pct = 100.0;
        let mode = Some(SessionMode::CallerOwnedStore);
        let gate = DashboardControls::capture(mode, true, false, &s, false, None).unwrap();
        assert!(gate.allows(&s, ControlAction::SelectSlot(1)));
        assert_eq!(profile_xl_suffix(&s, &s.profiles[1]), " / XL");
        assert_eq!(profile_xl_suffix(&s, &s.profiles[0]), "");
        fn render(state: &State, _: &mut rune::Cx<State>) -> El {
            let snap = state.bridge.snapshot();
            let model = DeckView::from_snapshot(&snap, &Default::default(), std::time::Instant::now());
            let gate = DashboardControls::capture(Some(SessionMode::CallerOwnedStore), true, false, &snap, false, None);
            super::view(crate::palette::THEMES[0], &snap, &model, gate.as_ref(), (980., 800.),&Default::default(),false)
        }
        let mut rt = Runtime::new(State::from_preview_snapshot(s.clone()), render,
            (980., 800.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        assert!(rt.find("physical-slot-1").is_some());
        assert!(rt.elements().into_iter().filter_map(|e| e.text).any(|t| t.ends_with(" / XL")));
        // No pointer or hardware action: only current pure UI admission.
        s.active_slot = Some(1);
        let gate = DashboardControls::capture(mode, true, false, &s, false, None).unwrap();
        assert!(!gate.allows(&s, ControlAction::Start));
        assert!(gate.allows(&s, ControlAction::Stop));
        s.device.as_mut().unwrap().family = Family::Proxy;
        assert_eq!(profile_xl_suffix(&s, &s.profiles[1]), "");
    }

    #[tokio::test]
    async fn proxy_dashboard_minimum_slot_round_trip_and_start_reason() {
        use dewpoint_core::{
            device::PuffcoDevice,
            fields::{ChamberType, Family, OpState},
            snapshot::DeviceInfo,
            virtual_dev::virtual_link,
        };
        // Represent one fresh synthetic sample per admission, independent of
        // virtual link waits, expensive Rune frames, and wall-clock scheduling.
        const FIXTURE_NOW: u64 = 10_000;
        let dev = PuffcoDevice::open(virtual_link(Family::Proxy, "Fixture")).await.unwrap();
        dev.write_leaf_f(0, "temp", 400.0).await.unwrap();
        dev.write_leaf_f(0, "time", 40.0).await.unwrap();
        dev.select_slot(1).await.unwrap();
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture".into());
        s.device = Some(DeviceInfo {
            serial: "fixture".into(),
            family: Family::Proxy,
            chamber: ChamberType::Toad,
            ..Default::default()
        });
        s.active_slot = Some(1);
        s.profiles = dev.read_profiles().await;
        s.live.state = OpState::Idle;
        s.live.temp_display_epoch = Some(1);
        s.live.updated_ms = FIXTURE_NOW;
        s.live.temp_f = 78.0;
        s.live.heater_raw_f = Some(78.0);
        s.live.heater_raw_status = dewpoint_core::snapshot::HeaterRawStatus::Measured;
        let mode = Some(SessionMode::CallerOwnedStore);
        for battery in [10.0, 11.0, 12.0] {
            s.live.battery_pct = battery;
            let mut gate = DashboardControls::capture(mode, true, false, &s, false, None).unwrap();
            gate.now = FIXTURE_NOW;
            assert!(gate.allows(&s, ControlAction::Stop));
            assert_eq!(gate.allows(&s, ControlAction::Start), battery >= 12.0);
            assert!(gate.allows(&s, ControlAction::SelectSlot(2)));
            assert!(gate.allows(&s, ControlAction::SelectSlot(0)), "first slot read as {:?}", s.profiles[0]);
            fn render(state: &State, _: &mut rune::Cx<State>) -> El {
                let snap = state.bridge.snapshot();
                let model = DeckView::from_snapshot(&snap, &Default::default(), std::time::Instant::now());
                let mut gate = DashboardControls::capture(Some(SessionMode::CallerOwnedStore), true, false, &snap, false, None);
                if let Some(gate)=&mut gate { gate.now = FIXTURE_NOW; }
                super::view(crate::palette::THEMES[0], &snap, &model, gate.as_ref(), (980., 800.),&Default::default(),false)
            }
            let mut rt = Runtime::new(State::from_preview_snapshot(s.clone()), render,
                (980., 800.), rune::Env::new(true, 1.));
            rt.frame(0.0);
            assert!(rt.find("physical-slot-0").is_some());
            let text = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" ");
            assert_eq!(text.contains("Start requires at least 12% battery"), battery < 12.0);
        }
        dev.select_slot(0).await.unwrap();
        s.active_slot = Some(0);
        s.profiles[0] = dev.read_profile_verified(0).await.unwrap();
        let mut gate = DashboardControls::capture(mode, true, false, &s, false, None).unwrap();
        gate.now = FIXTURE_NOW;
        assert!(gate.allows(&s, ControlAction::Start));
        gate.now = FIXTURE_NOW + crate::control_intents::MAX_TELEMETRY_AGE_MS + 1;
        assert_eq!(gate.denial(&s, ControlAction::Start), Some(Denied::StaleTelemetry));
        assert!(gate.allows(&s, ControlAction::Stop));
        gate.now = FIXTURE_NOW;
        s.live.stale = true;
        assert!(!gate.allows(&s, ControlAction::Start));
        assert!(gate.allows(&s, ControlAction::Stop));
    }

    #[test]
    fn early_warmup_blocks_old_idle_controls_but_keeps_stop_until_snapshot_catches_up() {
        use dewpoint_core::{fields::{ChamberType, Family, OpState}, snapshot::{DeviceInfo, HeaterRawStatus}};
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture".into());
        s.device = Some(DeviceInfo {
            serial: "fixture".into(), family: Family::Peak, chamber: ChamberType::Xl,
            ..Default::default()
        });
        s.active_slot = Some(0);
        s.live.state = OpState::Idle;
        s.live.temp_display_epoch = Some(1);
        s.live.updated_ms = now_ms();
        s.live.temp_f = 75.;
        s.live.heater_raw_f = Some(75.);
        s.live.heater_raw_status = HeaterRawStatus::Measured;
        s.live.battery_pct = 100.;
        let mut deck = DeckView::from_snapshot(&s, &Default::default(), std::time::Instant::now());
        let gate = DashboardControls::capture(Some(SessionMode::CallerOwnedStore), true, false, &s, false, None).unwrap();
        assert!(gate.allows(&s, ControlAction::Start));
        assert!(gate.allows(&s, ControlAction::SelectSlot(1)));
        assert!(gate.allows_edit(&s, TargetEdit::Plus));
        // Emulate the accepted display pair overtaking the committed snapshot.
        if let DeviceView::Puffco { state, .. } = &mut deck.device { *state = OpState::Preheat; }
        assert!(deck.state_pending(&s));
        let gate = gate.with_display_state(&s, &deck);
        assert_eq!(gate.denial(&s, ControlAction::SelectSlot(1)), Some(Denied::Busy));
        assert!(!gate.allows(&s, ControlAction::Start));
        assert!(!gate.allows_edit(&s, TargetEdit::Plus));
        assert!(gate.allows(&s, ControlAction::Stop));
        s.live.state = OpState::Preheat;
        assert!(!deck.state_pending(&s));
    }

    #[test]
    fn target_slider_pointer_updates_local_value_only_and_clamps_to_safe_range() {
        #[derive(Clone)]
        struct LocalDraft {
            value: f64,
            enabled: bool,
        }
        fn slider_view(s: &LocalDraft, _: &mut rune::Cx<LocalDraft>) -> El {
            col().size(240.0, 80.0).padding(20.0)
                .child(target_slider_surface(crate::palette::THEMES[0], Some(s.value), s.enabled,
                    |state: &mut LocalDraft, edit| {
                        state.value = match edit {
                            TargetEdit::Preset(value) => value,
                            TargetEdit::Minus => (state.value - 5.).max(TARGET_MIN_F),
                            TargetEdit::Plus => (state.value + 5.).min(TARGET_MAX_F),
                            _ => state.value,
                        };
                    }))
        }
        let mut rt = Runtime::new(LocalDraft { value: 480.0, enabled: true },
            slider_view, (240., 80.), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        // This is a genuine keyboard target, not only an AT slider role.
        // Stepping repeatedly uses the current draft, and bounds never dispatch Apply.
        rt.focus_by_role("slider", "Draft target temperature");
        for (key, expected) in [(rune::Key::Right, 485.), (rune::Key::Up, 490.),
            (rune::Key::Left, 485.), (rune::Key::End, TARGET_MAX_F),
            (rune::Key::Home, TARGET_MIN_F)] {
            rt.key(rune::KeyEvent { key, mods: rune::Mods::NONE });
            rt.frame(0.0);
            assert_eq!(rt.state.value, expected);
        }
        let (x, y) = rt.find("physical-target-slider").unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.value, 495.0);
        rt.pointer_move(x + 110.0, y);
        rt.frame(0.0);
        assert_eq!(rt.state.value, TARGET_MAX_F);
        rt.pointer_move(x - 110.0, y);
        rt.pointer_up(x - 110.0, y);
        rt.frame(0.0);
        assert_eq!(rt.state.value, TARGET_MIN_F);
        rt.update(|s, _| s.enabled = false);
        rt.frame(0.0);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert_eq!(rt.state.value, TARGET_MIN_F);
        assert!(rt.elements().iter().any(|e| e.key.as_deref()==Some("physical-target-slider") && e.disabled && !e.focusable));
        rt.key(rune::KeyEvent { key: rune::Key::End, mods: rune::Mods::NONE });
        rt.frame(0.0);
        assert_eq!(rt.state.value, TARGET_MIN_F);
        assert_eq!(target_slider_value(f32::NAN, 100.0), None);
        assert_eq!(target_slider_value(20.0, 0.0), None);
    }

    #[test]
    fn dismissed_daily_challenge_moves_to_sidebar_tab_under_manage_puffco() {
        for (size, narrow) in [((1180., 760.), false), ((720., 520.), true)] {
            let mut snap = Snapshot::default();
            snap.connection.status = ConnStatus::Connected;
            snap.device = Some(Default::default());
            snap.daily.id = "daily-compact".into();
            snap.daily.date = "2026-12-26".into();
            snap.daily.title = "Long Haul".into();
            snap.daily.description = "Complete a session lasting 60 seconds or longer.".into();
            snap.daily.completed = true;
            snap.daily.dismissed = true;
            snap.daily.streak = 1;
            snap.daily.goal = 1.0;
            snap.daily.progress = 1.0;
            let mut state = State::from_preview_snapshot(snap);
            state.page(0);
            let mut rt = Runtime::new(state, crate::view, size, rune::Env::new(true, 1.));
            rt.frame(0.);
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("missing {key} at {size:?}")).rect;
            assert_eq!(elements.iter().filter(|e| e.key.as_deref() == Some("dashboard-daily-challenge")).count(), 0, "minimized card must leave the dashboard at {size:?}");
            assert_eq!(elements.iter().filter(|e| e.key.as_deref() == Some("daily-Show")).count(), 0);
            let tab = rect("sidebar-daily-challenge");
            let manage = rect("open-device-picker");
            let sidebar = rect("sidebar");
            assert!(tab[1] >= manage[1] + manage[3] - 1., "daily tab sits under Manage Puffco at {size:?}: {tab:?} vs {manage:?}");
            assert!(tab[0] >= sidebar[0] - 1. && tab[0] + tab[2] <= sidebar[0] + sidebar[2] + 1., "daily tab inside sidebar at {size:?}: {tab:?} vs {sidebar:?}");
            if !narrow {
                let text = elements.iter().filter_map(|e| e.text.clone()).collect::<Vec<_>>().join(" | ");
                assert!(text.contains("Long Haul"), "{text}");
                assert!(!text.contains("DAILY CHALLENGE MINIMIZED"));
            }
            rt.update(|s, _| s.page(1));
            rt.frame(0.1);
            let (x, y) = rt.find("sidebar-daily-challenge").expect("daily tab");
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.1);
            assert_eq!(rt.state.page, 0, "daily tab opens Control Deck");
            assert!(rt.state.last_action.is_some());
            assert_eq!(rt.state.quiet_action, rt.state.last_action.as_ref().map(|r| r.id));
            assert_eq!(rt.state.bridge.pending_count(), 0);
        }
    }
    #[test]
    fn hidden_dashboard_cards_have_a_visible_tray_with_show_and_reorder() {
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.device = Some(Default::default());
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        state.experience.set("target_size", serde_json::json!(3), false);
        state.experience.set("lights_size", serde_json::json!(3), false);
        let mut rt = Runtime::new(state, crate::view, (1440., 900.), rune::Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("dashboard-hidden-cards").is_some());
        assert!(rt.find("dashboard-module-1").is_none());
        assert!(rt.find("hidden-drag-1").is_some());
        let (x, y) = rt.find("hidden-up-3").expect("hidden keyboard reorder");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        let order = crate::studio::order(&rt.state.experience);
        assert!(order.iter().position(|id| *id == 3) < order.iter().position(|id| *id == 1));
        let (x, y) = rt.find("dashboard-show-1").expect("show hidden card");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.2);
        assert_eq!(rt.state.experience.setting("target_size"), 0);
        assert!(rt.find("dashboard-module-1").is_some());
        assert!(rt.find("dashboard-hidden-cards").is_some(), "lights stays hidden");
    }

    #[test]
    fn dashboard_uses_full_width_without_right_cards_and_stacks_when_narrow() {
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.device = Some(Default::default());
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        for field in ["profiles_size", "target_size", "battery_size", "lights_size"] {
            state.experience.set(field, serde_json::json!(3), false);
        }
        let mut rt = Runtime::new(state, crate::view, (1080., 700.), rune::Env::new(true, 1.));
        rt.frame(0.);
        let els = rt.elements();
        let page = els.iter().find(|e| e.key.as_deref() == Some("dashboard-page")).unwrap().rect;
        let left = els.iter().find(|e| e.key.as_deref() == Some("dashboard-left")).unwrap().rect;
        assert!(els.iter().all(|e| e.key.as_deref() != Some("dashboard-right")), "no empty right column");
        assert!(left[2] > page[2] * 0.9, "left uses the freed width: left {left:?} page {page:?}");

        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.device = Some(Default::default());
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt = Runtime::new(state, crate::view, (700., 700.), rune::Env::new(true, 1.));
        rt.frame(0.);
        let els = rt.elements();
        let left = els.iter().find(|e| e.key.as_deref() == Some("dashboard-left")).unwrap().rect;
        let right = els.iter().find(|e| e.key.as_deref() == Some("dashboard-right")).unwrap().rect;
        assert!(right[1] >= left[1] + left[3] - 1., "narrow dashboards stack: left {left:?} right {right:?}");
        assert!((left[2] - right[2]).abs() < 2., "stacked columns share the width");
    }
    #[test]
    fn dashboard_drag_reorders_without_device_requests() {
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(Default::default());
        let mut state=State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt=Runtime::new(state,crate::view,(1440.,900.),rune::Env::new(true,1.));
        rt.frame(0.);
        assert!(rt.find("dashboard-drag-0").is_none());
        assert!(rt.find("dashboard-resize-0").is_none());
        assert!(rt.find("dashboard-hide-0").is_none());
        let (a,b)=rt.find("edit-layout").unwrap();
        rt.pointer_down(a,b);rt.pointer_up(a,b);rt.frame(0.25);rt.frame(0.25);
        let (x,y)=rt.find("dashboard-drag-0").unwrap();
        let original=rt.state.experience.prefs.clone();
        rt.pointer_down(x,y);
        rt.frame(0.0);
        // Derive the movement from the actual settled layout coordinates used
        // by the gesture, never from spring/presented or clipped hit rectangles.
        let drag=rt.state.experience.dashboard_drag.as_ref().expect("measured drag on press");
        let midpoint=|i:usize|{let r=drag.rects[i].expect("laid-out edit module");r[1]+r[3]/2.};
        let dy=midpoint(1)-midpoint(0)+8.;
        assert!(dy>4.,"distinct laid-out modules");
        rt.pointer_move(x,y+dy);
        rt.frame(0.1);
        assert_eq!(rt.state.experience.moving_card,Some(0));
        assert_eq!(crate::studio::order(&rt.state.experience),[1,0,2,3],"draft moves before release");
        rt.pointer_move(x,y+dy);
        rt.frame(0.1);
        assert_eq!(crate::studio::order(&rt.state.experience),[1,0,2,3],"stationary pointer never repeats reorder");
        rt.cancel_pointer();
        rt.frame(0.4);
        assert_eq!(crate::studio::order(&rt.state.experience),[0,1,2,3],"cancel restores original draft");
        let (x,y)=rt.find("dashboard-drag-0").unwrap();
        rt.pointer_down(x,y);rt.pointer_move(x,y+dy);rt.frame(0.1);
        rt.pointer_up(x,y+dy);rt.frame(0.4);
        assert_eq!(crate::studio::order(&rt.state.experience),[1,0,2,3]);
        assert_eq!(rt.state.experience.prefs,original,"drag does not persist layout before Apply");
        let (bx,by)=rt.find("dashboard-up-0").unwrap();
        rt.pointer_down(bx,by);rt.pointer_up(bx,by);rt.frame(0.3);
        assert_eq!(crate::studio::order(&rt.state.experience),[0,1,2,3]);
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
    #[test]
    fn measured_module_drag_crosses_multiple_cards_and_reverses_without_repeats() {
        let rects=[Some([0.,0.,100.,60.]),Some([0.,72.,100.,110.]),Some([0.,194.,100.,50.]),Some([0.,256.,100.,80.])];
        let mut drag=ModuleDrag::new(0,vec![0,1,2,3],vec![0,1,2,3],rects,8.).unwrap();
        assert_eq!(drag.update(130.,&[0,1,2,3],&rects,1.),vec![1,0,2,3]);
        assert_eq!(drag.update(276.,&[1,0,2,3],&rects,1.),vec![1,2,3,0]);
        assert_eq!(drag.update(276.,&[1,2,3,0],&rects,1.),vec![1,2,3,0]);
        assert_eq!(drag.update(8.,&[1,2,3,0],&rects,1.),vec![0,1,2,3]);
    }
    #[test]
    fn apply_and_target_presets_preserve_click_height_in_dashboard_column() {
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(Default::default());
        snap.live.updated_ms=now_ms();
        for size in [(1180.,760.),(1440.,900.),(3440.,1440.)] {
            let mut state=State::from_preview_snapshot(snap.clone());
            state.page(0);
            let mut rt=Runtime::new(state,view,size,rune::Env::new(true,1.));
            rt.frame(0.);
            let els=rt.elements();
            let get=|key:&str| els.iter().find(|e| !e.exiting&&e.key.as_deref()==Some(key)).expect(key);
            let apply=get("physical-target-apply");
            let preset=get("physical-target-preset-450");
            assert!(apply.rect[3]>=39., "{size:?}: Apply collapsed: {:?}",apply.rect);
            assert!(preset.rect[3]>=31., "{size:?}: preset collapsed: {:?}",preset.rect);
            assert!(apply.disabled && preset.disabled,"preview cannot apply or edit physical values");
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }

    #[test]
    fn ultrawide_controls_and_empty_trace_stay_compact_without_losing_keys() {
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(Default::default());
        snap.live.updated_ms=now_ms();
        let mut state=State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt=Runtime::new(state,view,(3440.,1440.),rune::Env::new(true,1.));
        rt.frame(0.);
        let els=rt.elements();
        let rect=|key:&str| els.iter().find(|e|!e.exiting&&e.key.as_deref()==Some(key)).expect(key).rect;
        for key in ["dashboard-control-cluster","dashboard-setpoint-cluster","physical-target-slider"] {
            assert!(rect(key)[2]<=561.,"unexpected width for {key}");
        }
        assert!(rect("dashboard-gauge-dial")[2]>=300.&&rect("dashboard-gauge-dial")[2]<=331.);
        assert!(rect("dashboard-trace-plot")[3]<=141.);
        assert!(els.iter().any(|e|e.text.as_deref()==Some("No verified trace available")));
        assert_eq!(rt.state.bridge.pending_count(),0);
        assert!(gauge_diameter(280.)<gauge_diameter(900.));
        assert_eq!(chart_height((1700.,1440.),1650.,false,3,false),220.);
        assert!(chart_height((1700.,1440.),1650.,false,0,true)>500.);
    }

    #[test]
    fn connected_fullscreen_trace_expands_without_horizontal_crop() {
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.device = Some(dewpoint_core::snapshot::DeviceInfo {
            name: "Synthetic unit".into(),
            ..Default::default()
        });
        snap.live.updated_ms=now_ms();
        snap.trace=vec![
            dewpoint_core::scoring::TracePoint{t:0.,actual_f:410.,target_f:485.},
            dewpoint_core::scoring::TracePoint{t:10.,actual_f:480.,target_f:485.},
        ];
        let mut plots = Vec::new();
        for (size, scale) in [((1180., 760.), 1.0), ((1440., 900.), 1.25), ((3440., 1440.), 1.0), ((1180., 1440.), 1.0)] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(0);
            let mut rt = Runtime::new(state, view, size, rune::Env::new(true, scale));
            rt.frame(0.0);
            // On short windows the trace is below the fold; exercise actual
            // scroll routing rather than demand all tall content fit at once.
            rt.update(|_, tx| tx.scroll_to_bottom_instant("dashboard-page"));
            rt.frame(0.0);
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).expect(key).rect;
            let plot = rect("dashboard-trace-plot");
            let chart = rect("dashboard-trace-chart");
            let page = rect("dashboard-page");
            let left = rect("dashboard-left");
            let right = rect("dashboard-right");
            assert!(plot.into_iter().all(f32::is_finite));
            assert!(plot[2] > 400.0 && plot[3] >= 169.0, "undersized plot {size:?}: {plot:?}");
            assert!(plot[0] >= left[0] && plot[0] + plot[2] <= left[0] + left[2] + 1.0, "trace outside card at {size:?}: plot={plot:?}, chart={chart:?}, left={left:?}, page={page:?}");
            assert!(plot[0] >= chart[0] - 1.0 && plot[0] + plot[2] <= chart[0] + chart[2] + 1.0, "trace outside chart at {size:?}: plot={plot:?}, chart={chart:?}");
            assert!(right[0] + right[2] <= page[0] + page[2] + 1.0, "right column clipped at {size:?}: right={right:?}, page={page:?}");
            assert!(plot[2] / plot[3] <= 3.6, "flattened trace at {size:?}: {plot:?}");
            assert_eq!(rt.state.bridge.pending_count(), 0);
            assert!(rt.state.last_action.is_none());
            plots.push(plot);
        }
        assert!(plots[2][2] > plots[1][2] * 2.0 && plots[2][3] > plots[1][3] * 2.0, "ultrawide should use available width and height: {plots:?}");
        assert!(plots[3][3] > plots[0][3] * 2.0, "tall window should use available height: {plots:?}");
    }

    #[test]
    fn connected_pages_follow_the_device_family() {
        for carta in [true, false] {
            let mut snap = if carta { crate::synthetic_fixture() } else { Snapshot::default() };
            snap.connection.status = ConnStatus::Connected;
            if !carta {
                snap.device = Some(dewpoint_core::snapshot::DeviceInfo {
                    name: "Test unit".into(),
                    ..Default::default()
                });
            }
            let mut rt = Runtime::new(State::from_preview_snapshot(snap), view, (1180., 760.), rune::Env::new(true, 1.));
            for page in 0..8 {
                rt.update(|s, _| s.page(page));
                rt.frame(0.0);
                let text = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" ").to_ascii_lowercase();
                assert!(!text.contains(if carta { "puffco" } else { "carta" }), "page {page}: {text}");
                if carta && page == 0 {
                    assert!(text.contains("73%") && text.contains("480°f") && text.contains("preset 1"));
                    assert!(rt.find("physical-start").is_none());
                    assert!(!text.contains("apply to active profile"));
                }
            }
        }
    }

    #[test]
    fn carta_silence_and_disconnect_hide_all_measurements() {
        for (connected, stale, expected) in [(true,false,"AWAITING DATA"),(true,true,"STALE DATA"),(false,true,"DISCONNECTED")] {
            let mut snap = crate::synthetic_fixture();
            let c = snap.carta.as_mut().unwrap();
            c.connected = connected;
            c.stale = stale;
            if !stale { c.sample = None; }
            let mut state = State::from_preview_snapshot(snap);
            state.page(0);
            let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.));
            rt.frame(0.0);
            let text = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" ");
            assert!(text.contains(expected), "{text}");
            assert!(!text.contains("73%") && !text.contains("480°F") && !text.contains("Preset 1"));
            assert!(!text.contains("Chamber"));
            if connected { assert!(text.contains("Atomizer") && text.contains("Monitor only")); }
            else {
                assert!(rt.find("dashboard-open-device-picker").is_some());
                assert!(rt.find("chamber-temperature-display").is_none());
            }
        }
    }

    #[test]
    fn carta_battery_unavailable_is_not_full_or_empty_and_has_no_level_bar() {
        for (level, expected) in [(Some(0), Some("0%")), (Some(100), Some("100%")), (None, None), (Some(101), None), (Some(255), None)] {
            let mut snap = crate::synthetic_fixture();
            snap.carta.as_mut().unwrap().sample.as_mut().unwrap().battery_percent = level;
            let mut state = State::from_preview_snapshot(snap);
            state.page(0);
            let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.));
            rt.frame(0.0);
            let texts = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>();
            assert!(texts.iter().any(|t| t == expected.unwrap_or("Unavailable")), "{level:?}: {texts:?}");
            assert_eq!(rt.find("carta-battery-progress").is_some(), expected.is_some());
            assert!(texts.iter().any(|t| t == "Live status"));
            assert!(texts.iter().any(|t| t == "Preset 1"));
            if expected.is_none() {
                assert!(!texts.iter().any(|t| matches!(t.as_str(), "0%"|"100%"|"101%"|"255%")));
            }
        }
    }

    #[test]
    fn carta_unknown_unit_hides_temperature_and_setting() {
        let mut snap = crate::synthetic_fixture();
        let sample = snap.carta.as_mut().unwrap().sample.as_mut().unwrap();
        sample.current_temp_f = None;
        sample.reported_setting_f = None;
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        let text = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" ");
        assert!(text.contains("Unavailable"), "{text}");
        assert!(text.contains("Atomizer") && text.contains("73%") && text.contains("Live status"), "{text}");
        assert!(!text.contains("480°F") && !text.contains("NaN"));
    }

    #[test]
    fn carta_read_only_dashboard_keeps_selection_and_unknown_charging_independent() {
        use dewpoint_core::snapshot::CartaSelection;
        for (selection,preset,selection_text) in [(CartaSelection::Manual,None,"Manual"),
            (CartaSelection::Standby,None,"Standby"),(CartaSelection::Unknown,None,"Unknown"),
            (CartaSelection::Preset,Some(2),"Preset 2"),(CartaSelection::Preset,Some(255),"Unknown")] {
            let mut snap=crate::synthetic_fixture();
            let v=snap.carta.as_mut().unwrap().sample.as_mut().unwrap();
            v.selection=selection;v.preset=preset;v.charging=None;v.reported_setting_f=None;
            let mut state=State::from_preview_snapshot(snap);state.page(0);
            let mut rt=Runtime::new(state,view,(1180.,760.),rune::Env::new(true,1.));rt.frame(0.);
            let text=rt.elements().into_iter().filter_map(|e|e.text).collect::<Vec<_>>();
            for expected in [selection_text,"Charge status unavailable","Monitor only","Unavailable","73%"] {
                assert!(text.iter().any(|t|t==expected),"missing {expected}: {text:?}");
            }
            assert!(!text.iter().any(|t|t=="Charging"||t=="Not charging"||t=="480°F"||t=="Preset 255"));
            assert!(rt.find("physical-start").is_none());
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
    #[test]
    fn disconnected_landing_routes_only_to_picker_and_local_feature_page() {
        let snap = Snapshot::default();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(0);
        let mut rt = Runtime::new(state, view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.find("dashboard-open-device-picker").is_some());
        assert!(rt.find("physical-start").is_none());
        let (x,y) = rt.find("dashboard-open-device-picker").expect("device picker CTA");
        rt.pointer_down(x,y); rt.pointer_up(x,y); rt.frame(0.0);
        assert_eq!(rt.state.navigation.overlay, crate::navigation_model::Overlay::DevicePicker);
        assert_eq!(rt.state.bridge.pending_count(),0);
        assert!(rt.state.last_action.is_none());
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt = Runtime::new(state, view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        let (x,y) = rt.find("landing-feature-1").expect("curves feature card");
        rt.pointer_down(x,y); rt.pointer_up(x,y); rt.frame(0.0);
        assert_eq!(rt.state.page,1);
        assert_eq!(rt.state.bridge.pending_count(),0);
        assert!(rt.state.last_action.is_none());
    }
    #[test]
    fn daily_action_click_is_preview_receipt_only() {
        let mut snap = Snapshot::default();
        snap.daily.id = "fixture-daily".into();
        snap.daily.date = "2026-12-26".into();
        snap.daily.title = "Fixture date challenge".into();
        snap.daily.completed = true;
        snap.daily.can_reroll = true;
        snap.daily.round = 1;
        snap.daily.goal = 1.0;
        snap.daily.progress = 1.0;
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(0);
        let mut rt = Runtime::new(state, view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        let (x, y) = rt.find("daily-Reroll").expect("reroll action visible");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        assert!(
            rt.state
                .last_action
                .as_ref()
                .is_some_and(|r| r.outcome == Ok(ActionOutcome::PreviewRecorded))
        );
        assert_eq!(rt.state.bridge.snapshot().daily, snap.daily);
    }
}

#[cfg(test)]
mod family_language_tests {
    use super::*;
    use dewpoint_core::fields::DeviceFamily;
    use rune::Runtime;
    use crate::State;

    #[test]
    fn disconnected_landing_includes_each_model_without_changing_the_remembered_family() {
        for family in [DeviceFamily::Peak,DeviceFamily::Proxy,DeviceFamily::Carta] {
            let mut snap=Snapshot::default();
            snap.settings.last_device_family=family;
            let mut state=State::from_preview_snapshot(snap);
            state.page(0);
            let mut rt=Runtime::new(state,crate::view,(720.,520.),rune::Env::new(true,1.));
            rt.frame(0.);
            for (i,name) in ["Peak Pro","Proxy","CARTA 2","CARTA Sport","Peak Pro"].into_iter().enumerate(){
                rt.frame(if i==0 {0.5} else {2.5});
                let els=rt.elements();
                let viewport=els.iter().find(|e|e.key.as_deref()==Some("model-window")).unwrap();
                let mut shown=els.iter().filter(|e|e.key.as_deref().is_some_and(|k|k.starts_with("model-name-")) && e.visible[3]>4.);
                let active=shown.next().expect("one model in view");
                assert_eq!(active.text.as_deref(),Some(name),"{family:?} {i}");
                assert!(shown.next().is_none());
                assert!(active.visible[2]+1.>=active.rect[2] && active.visible[3]>=viewport.rect[3]-10.);
                assert!(rt.find("dashboard-open-device-picker").is_some());
                assert!(rt.find("physical-start").is_none());
                assert_eq!(rt.state.bridge.snapshot().device_family(),family);
                assert_eq!(rt.state.bridge.pending_count(),0);
            }
        }
    }
    #[test]
    fn dial_uses_the_labelled_puffco_scale_and_never_fabricates_invalid_reading() {
        assert_eq!(dial_fraction(None),None);
        assert_eq!(dial_fraction(Some(f64::NAN)),None);
        assert_eq!(dial_fraction(Some(75.)),Some(0.));
        assert_eq!(dial_fraction(Some(400.)),Some(0.));
        assert_eq!(dial_fraction(Some(520.)),Some(0.5));
        assert_eq!(dial_fraction(Some(640.)),Some(1.));
        assert_eq!(dial_fraction(Some(900.)),Some(1.));
    }

}
