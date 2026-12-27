use crate::bound_pages::PageFeedback;
use crate::State;
use crate::dashboard_view_model::{DeckView, DeviceView};
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill, tile};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{El, ScrollSpec, Shape, col, el, row};

use crate::control_intents::{ControlAction, SetpointDraft, Step};
use crate::engine_session::SessionMode;
use crate::physical_control_render::{RenderControl, TargetEdit, now_ms};

/// Calculated only from the same render snapshot used by the cards and gauge.
/// The on_press closure carries this captured key; the shell rechecks current
/// mode/snapshot and sends only the exact PhysicalControlScope.
pub struct DashboardControls {
    expected: RenderControl,
    mode: Option<SessionMode>,
    live_launch: bool,
    closed: bool,
    now: u64,
    pending: bool,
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
                    .unwrap_or(TargetEdit::Reset),
            )
            .ok();
        Some(Self {
            expected,
            mode,
            live_launch,
            closed,
            now,
            pending,
            draft: validated,
            existing_draft: draft.cloned(),
        })
    }
    fn allows(&self, s: &Snapshot, action: ControlAction) -> bool {
        self.expected.permits(
            self.mode,
            self.live_launch,
            self.closed,
            s,
            self.now,
            self.pending,
            action,
        )
    }
    fn allows_edit(&self, s: &Snapshot, edit: TargetEdit) -> bool {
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
fn control_button(
    p: Palette,
    s: &Snapshot,
    controls: Option<&DashboardControls>,
    key: &str,
    title: &str,
    accent: bool,
    action: ControlAction,
) -> El {
    let Some(g) = controls.filter(|g| g.allows(s, action.clone())) else {
        return disabled_button(p, title, accent).key(key);
    };
    let expected = g.expected.clone();
    el().key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .grow(1.0)
        .h(40.0)
        .radius(20.0)
        .center()
        .fill(if accent {
            c(p.primary)
        } else {
            ca(p.tint, 0.10)
        })
        .border(1.0, ca(if accent { p.primary } else { p.tint }, 0.30))
        .with_feedback(if accent { 0xffffff } else { p.primary }, true)
        .on_press(move |s: &mut State| s.request_physical_control(expected.clone(), action.clone()))
        .child(label(
            title,
            13.0,
            600.0,
            if accent { 0x0c1105 } else { TEXT },
        ))
}
fn draft_chip(
    p: Palette,
    s: &Snapshot,
    controls: Option<&DashboardControls>,
    title: &str,
    edit: TargetEdit,
) -> El {
    let Some(g) = controls.filter(|g| g.allows_edit(s, edit)) else {
        return pill(title, DIM).disabled(true);
    };
    let expected = g.expected.clone();
    pill(title, p.primary)
        .role("button")
        .label(title)
        .focusable(true)
        .with_feedback(p.primary, true)
        .on_press(move |s: &mut State| s.edit_physical_target(expected.clone(), edit))
}
fn apply_target(p: Palette, s: &Snapshot, controls: Option<&DashboardControls>) -> El {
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
        .radius(14.0)
        .fill(ca(p.base, 0.68))
        .border(1.0, ca(p.tint, 0.08))
}
fn disabled_button(p: Palette, text: &str, accent: bool) -> El {
    el().role("button")
        .label(text)
        .aria_disabled(true)
        .disabled(true)
        .grow(1.0)
        .h(40.0)
        .radius(20.0)
        .center()
        .fill(if accent {
            ca(p.primary, 0.045)
        } else {
            ca(p.tint, 0.06)
        })
        .border(1.0, ca(p.tint, 0.13))
        .child(label(text, 13.0, 600.0, DIM))
}
fn heading(_p: Palette, title: &str, trailing: &str) -> El {
    row()
        .w_full()
        .center_y()
        .justify_between()
        .child(label(title, 11.0, 700.0, MUTED))
        .child(label(trailing, 11.0, 500.0, DIM))
}
fn gauge(p: Palette, temperature: Option<f64>, subtitle: &str, carta: bool) -> El {
    let arc = |start: f32, end: f32, radius: f32| -> Vec<[f32; 2]> {
        (0..=48)
            .map(|i| {
                let a = std::f32::consts::PI * (start + (end - start) * i as f32 / 48.0);
                [124.0 + radius * a.cos(), 124.0 + radius * a.sin()]
            })
            .collect()
    };
    let mut shape = Shape::new().stroke(arc(0.77, 2.23, 108.0), 8.0, ca(p.tint, 0.20));
    for i in 0..=24 {
        let a = std::f32::consts::PI * (0.77 + 1.46 * (i as f32 / 24.0));
        let a1 = if i % 4 == 0 { 90.0 } else { 94.0 };
        let a2 = 100.0;
        shape = shape.stroke(
            vec![
                [124.0 + a1 * a.cos(), 124.0 + a1 * a.sin()],
                [124.0 + a2 * a.cos(), 124.0 + a2 * a.sin()],
            ],
            if i % 4 == 0 { 1.5 } else { 0.75 },
            ca(p.tint, if i % 4 == 0 { 0.65 } else { 0.28 }),
        );
    }
    el().w_full().h(260.0).center().child(
        el().size(248.0, 240.0)
            .center()
            .child(
                el().absolute(0.0, 0.0)
                    .size(248.0, 248.0)
                    .shape(shape.view_box(248.0, 248.0)),
            )
            .child(
                el().size(178.0, 178.0)
                    .radius(89.0).center()
                    .fill(ca(p.base, 0.23))
                    .linear_gradient(2.4, [(0., ca(0xffffff, 0.20)), (0.35, ca(p.tint, 0.035)), (1., ca(p.secondary, 0.12))])
                    .border_linear_gradient(1., 2.3, [(0., ca(0xffffff, 0.56)), (0.45, ca(p.tint, 0.035)), (1., ca(p.secondary, 0.44))])
                    .shadow(6., 16., ca(0x040710, 0.18))
                    .child(
                        col()
                            .gap(5.0)
                            .center()
                            .child(label(if carta { "ATOMIZER" } else { "CHAMBER" }, 11.0, 700.0, MUTED))
                            .child(
                                row()
                                    .gap(7.0)
                                    .center_y()
                                    .child(mono(
                                        temperature
                                            .map(|v| format!("{v:.0}"))
                                            .unwrap_or_else(|| "--".into()),
                                        48.0,
                                        TEXT,
                                    ))
                                    .child(label("°F", 18.0, 600.0, MUTED)),
                            )
                            .child(label(subtitle, 12.0, 500.0, p.primary)),
                    ),
            )
            .child(
                el().absolute(0.0, 228.0).w(248.0).child(
                    row()
                        .w_full()
                        .child(mono(if carta { "" } else { "400°F" }, 10.0, DIM))
                        .child(el().grow(1.0))
                        .child(mono(if carta { "" } else { "640°F" }, 10.0, DIM)),
                ),
            ),
    )
}
fn profile(p: Palette, slot: u32, title: &str, range: &str, accent: u32, highlight: bool) -> El {
    panel(p)
        .grow(1.0)
        .h(87.0)
        .padding(12.0)
        .gap(6.0)
        .radius(13.0)
        .fill(if highlight {
            ca(p.primary, 0.10)
        } else {
            ca(p.tint, 0.04)
        })
        .border(
            1.0,
            ca(
                if highlight { p.primary } else { p.tint },
                if highlight { 0.64 } else { 0.10 },
            ),
        )
        .child(
            row()
                .center_y()
                .justify_between()
                .child(label(format!("SLOT {slot}"), 10.0, 700.0, DIM))
                .child(el().size(10.0, 10.0).radius(5.0).fill(c(accent))),
        )
        .child(label(title, 14.0, 600.0, TEXT))
        .child(mono(range, 15.0, if highlight { p.primary } else { TEXT }))
}
fn stat(p: Palette, icon: &str, key: &str, val: &str) -> El {
    col().grow(1.0).radius(15.).fill(ca(p.base, 0.24)).padding(11.).child(
        row()
            .gap(9.0)
            .center_y()
            .child(tile(icon, p.secondary, 27.0))
            .child(
                col()
                    .gap(4.0)
                    .child(label(key, 10.0, 500.0, MUTED))
                    .child(label(val, 13.0, 600.0, TEXT)),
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
        } => {
            let fresh = fresh_puffco(s, m);
            let status = if s.live.stale {
                "PUFFCO / STALE DATA".into()
            } else if !fresh {
                "PUFFCO / AWAITING DATA".into()
            } else if *demo {
                "SIMULATOR".into()
            } else {
                s.live.state.label().to_ascii_uppercase()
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
                    sample.as_ref().map(|v| f64::from(v.battery_percent))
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
fn trace_chart(p: Palette, s: &Snapshot, m: &DeckView) -> El {
    let mut grid = Shape::new();
    for y in [14.0, 51.0, 88.0, 125.0, 162.0] {
        grid = grid.stroke(vec![[35.0, y], [570.0, y]], 0.6, ca(p.tint, 0.14));
    }
    for x in [35.0, 142.0, 249.0, 356.0, 463.0, 570.0] {
        grid = grid.stroke(vec![[x, 14.0], [x, 162.0]], 0.6, ca(p.tint, 0.14));
    }
    let valid = fresh_puffco(s, m)
        && s.trace.len() >= 2
        && s.trace.iter().all(|v| {
            v.t.is_finite() && v.t >= 0.0 && v.target_f.is_finite() && v.actual_f.is_finite()
        })
        && s.trace.windows(2).all(|v| v[0].t <= v[1].t)
        && s.trace.last().is_some_and(|v| v.t > 0.0);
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
                    35.0 + 535.0 * (v.t / end) as f32,
                    162.0
                        - 148.0 * ((if target { v.target_f } else { v.actual_f }) - lo) as f32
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
    let mut chart = inset(p).w_full().h(170.0).center().child(
        el().absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .shape(grid.view_box(580.0, 174.0)),
    );
    if !valid {
        chart = chart.child(pill("No verified trace available", DIM));
    }
    chart
}
fn daily_card(p: Palette, m: &DeckView) -> El {
    use crate::dashboard_view_model::DailyAction;
    let d = &m.daily;
    let present = !d.id.is_empty();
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
        "COMPLETED"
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
    let mut card = panel(p)
        .padding(14.0)
        .gap(9.0)
        .border(1.0, ca(p.secondary, 0.30))
        .child(
            row()
                .gap(10.0)
                .center_y()
                .child(tile("+", p.secondary, 38.0))
                .child(
                    col()
                        .grow(1.0)
                        .gap(5.0)
                        .child(label("DAILY CHALLENGE", 11.0, 700.0, p.secondary))
                        .child(label(title, 16.0, 600.0, TEXT))
                        .child(label(desc, 11.0, 400.0, MUTED)),
                )
                .child(pill(
                    if present {
                        format!("{} day streak", d.streak)
                    } else {
                        "No data".into()
                    },
                    p.secondary,
                )),
        )
        .child(progress(p, pct, p.secondary))
        .child(
            row()
                .justify_between()
                .child(mono(progress_value, 11.0, DIM))
                .child(pill(status, p.secondary)),
        );
    if present && d.completed {
        let mut actions = row().gap(6.0);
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
                                let _ = state.submit_preview_or_attached(op);
                            }
                        }),
                );
            }
        }
        card = card.child(
            row()
                .justify_between()
                .child(label(
                    format!("{} XP earned today", d.earned_xp_today),
                    11.0,
                    500.0,
                    MUTED,
                ))
                .child(actions),
        );
    }
    card
}
fn left(p: Palette, s: &Snapshot, m: &DeckView, controls: Option<&DashboardControls>) -> El {
    let (status, name, temperature, _) = device_status(s, m);
    let subtitle = if temperature.is_some() {
        "Verified display sample"
    } else {
        "No fresh temperature"
    };
    col()
        .grow(1.28)
        .gap(12.0)
        .child(
            panel(p)
                .padding(16.0)
                .gap(10.0)
                .child(
                    row()
                        .center_y()
                        .justify_between()
                        .child(pill(status, p.secondary))
                        .child(label(name, 10.0, 600.0, DIM)),
                )
                .child(gauge(p, temperature, subtitle, false))
                .child(
                    row()
                        .gap(7.0)
                        .child(control_button(
                            p,
                            s,
                            controls,
                            "physical-start",
                            "Start Session",
                            true,
                            ControlAction::Start,
                        ))
                        .child(control_button(
                            p,
                            s,
                            controls,
                            "physical-boost",
                            "Boost",
                            false,
                            ControlAction::Boost,
                        ))
                        .child(control_button(
                            p,
                            s,
                            controls,
                            "physical-stop",
                            "Stop",
                            false,
                            ControlAction::Stop,
                        )),
                )
                .child(if s.session.active && controls.is_some() {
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
                .child(
                    el().w_full()
                        .h(30.0)
                        .radius(10.0)
                        .fill(ca(p.tint, 0.05))
                        .px(10.0)
                        .center_y()
                        .child(label(
                            if let Some(a) = active_profile(s, m) {
                                format!(
                                    "Active slot {}: {} / {:.0}F / {:.0}s",
                                    a.slot + 1,
                                    a.name,
                                    a.temp_f,
                                    a.duration_s
                                )
                            } else {
                                "No reported active flash slot. Device actions disabled in preview."
                                    .into()
                            },
                            11.0,
                            500.0,
                            MUTED,
                        )),
                ),
        )
        .child(daily_card(p, m))
        .child(
            panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(
                    p,
                    "SESSION HEAT CURVE",
                    if s.session.active && fresh_puffco(s, m) {
                        "Live trace"
                    } else {
                        "Session trace"
                    },
                ))
                .child(trace_chart(p, s, m)),
        )
}
fn flash_card(
    p: Palette,
    s: &Snapshot,
    m: &DeckView,
    slot: u8,
    controls: Option<&DashboardControls>,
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
            &format!("{:.0}F / {:.0}s", v.temp_f, v.duration_s),
            (u32::from(v.color.r) << 16) | (u32::from(v.color.g) << 8) | u32::from(v.color.b),
            s.active_slot == Some(slot),
        ),
        None => profile(p, slot as u32 + 1, "Unavailable", "--", DIM, false),
    };
    if let Some(g) = controls.filter(|g| g.allows(s, ControlAction::SelectSlot(slot))) {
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
fn right(p: Palette, s: &Snapshot, m: &DeckView, controls: Option<&DashboardControls>) -> El {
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
    let title = "TARGET SETPOINT";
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
    col()
        .grow(1.0)
        .gap(12.0)
        .child(
            panel(p)
                .padding(15.0)
                .gap(9.0)
                .child(heading(
                    p,
                    "FLASH PROFILES",
                    if ready {
                        "Reported slots"
                    } else {
                        "Unavailable"
                    },
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(flash_card(p, s, m, 0, controls))
                        .child(flash_card(p, s, m, 1, controls)),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(flash_card(p, s, m, 2, controls))
                        .child(flash_card(p, s, m, 3, controls)),
                ),
        )
        .child(
            panel(p)
                .padding(15.0)
                .gap(12.0)
                .child(heading(p, title, active_name))
                .child(
                    row()
                        .center_y()
                        .justify_between()
                        .child(mono(number(setting, " F"), 32.0, TEXT))
                        .child(
                            row()
                                .gap(5.0)
                                .child(draft_chip(p, s, controls, "-5", TargetEdit::Minus))
                                .child(draft_chip(p, s, controls, "+5", TargetEdit::Plus)),
                        ),
                )
                .child(progress(
                    p,
                    setting.map(|v| (v - 400.0) / 244.0).unwrap_or(0.0),
                    p.primary,
                ))
                .child(
                    row()
                        .gap(5.0)
                        .child(draft_chip(p, s, controls, "450", TargetEdit::Preset(450.)))
                        .child(draft_chip(p, s, controls, "485", TargetEdit::Preset(485.)))
                        .child(draft_chip(p, s, controls, "520", TargetEdit::Preset(520.)))
                        .child(draft_chip(p, s, controls, "Reset", TargetEdit::Reset)),
                )
                .child(apply_target(p, s, controls))
                .child(label(
                    if controls.is_some() {
                        "Scoped physical controls; edits stay local until Apply."
                    } else {
                        "Physical controls require an explicit owned live session."
                    },
                    11.0,
                    400.0,
                    MUTED,
                )),
        )
        .child(
            panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(
                    p,
                    "HARDWARE & BATTERY",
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
        )
        .child(
            panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(p, "MOOD LIGHTS", "Device actions disabled"))
                .child(label(light, 14.0, 600.0, MUTED)),
        )
}
fn landing_step(p: Palette, n: usize, body: &str) -> El {
    let strong = n == 1;
    let accent = match n { 1 => p.primary, 2 => p.secondary, _ => p.iris };
    row().w_full().h(if strong { 62.0 } else { 52.0 })
        .radius(16.0).px(12.0).gap(12.0).center_y()
        .fill(if strong { ca(accent, 0.13) } else { ca(0xffffff, 8.0 / 255.0) })
        .border(if strong { 1.3 } else { 1.0 }, if strong { ca(accent, 0.55) } else { ca(0xffffff, 16.0 / 255.0) })
        .child(el().size(if strong { 30.0 } else { 26.0 }, if strong { 30.0 } else { 26.0 })
            .radius(15.0).center().fill(if strong { c(accent) } else { ca(accent, 0.16) })
            .border(1.0, ca(accent, 0.45))
            .child(label(n.to_string(), if strong { 14.0 } else { 12.5 }, 600.0, if strong { 0x0c1105 } else { accent })))
        .child(label(body, if strong { 14.0 } else { 12.5 }, if strong { 600.0 } else { 400.0 }, if strong { TEXT } else { MUTED }).grow(1.0).wrap())
}
fn landing_feature(page: usize, glyph: &'static str, title: &'static str, description: &'static str, accent: u32, link: &'static str) -> El {
    col().key(format!("landing-feature-{page}")).role("button").label(title)
        .focusable(true).grow(1.0).h(196.0).radius(20.0).padding(16.0).gap(10.0)
        .fill(ca(0xffffff, 10.0 / 255.0)).border(1.0, ca(0xffffff, 20.0 / 255.0))
        .with_feedback(accent, true).on_press(move |s: &mut State| s.page(page))
        .child(el().size(42.0, 42.0).radius(14.0).center().fill(ca(accent, 0.16))
            .border(1.0, ca(accent, 0.32)).child(crate::icon(glyph, 20.0, accent, true)))
        .child(label(title, 15.5, 600.0, TEXT).wrap())
        .child(label(description, 12.0, 400.0, MUTED).wrap())
        .child(el().grow(1.0))
        .child(label(format!("{link}  >"), 10.0, 500.0, crate::mix(accent, TEXT, 0.25)))
}
/// This landing view never starts discovery or connects. The existing picker owns explicit
/// live/simulator admission, discovery state and user intent. Preview stays inert.
fn disconnected_landing(p: Palette, snap: &Snapshot, model: &DeckView) -> El {
    use dewpoint_core::fields::DeviceFamily;
    let busy = matches!(model.device, DeviceView::Connecting) || snap.scan.scanning;
    let family = snap.device_family();
    let (title, lead, step1, step3) = match family {
        DeviceFamily::Carta => (
            "Connect your CARTA",
            "Monitor CARTA 2 or Sport temperature, battery and session status over Bluetooth LE. Read only.",
            "Wake your CARTA.".to_string(),
            "Choose Monitor to open the read-only CARTA status page.",
        ),
        DeviceFamily::Peak => (
            "Connect your Peak Pro",
            "Control your Puffco Peak Pro over Bluetooth LE: live temperature, sessions, flash profiles, boost and mood lights.",
            "Put your Puffco Peak Pro in pairing mode.".to_string(),
            "Choose Connect to control your Puffco Peak Pro.",
        ),
        DeviceFamily::Proxy => (
            "Connect your Proxy",
            "Control your Puffco Proxy over Bluetooth LE: live temperature, sessions, flash profiles, vapor control and compact LED colour.",
            "Put your Puffco Proxy in pairing mode.".to_string(),
            "Choose Connect to control your Puffco Proxy.",
        ),
    };
    let mut details = col().grow(1.35).gap(10.0)
        .child(el().size(84.0, 84.0).center()
            .child(el().size(76.0, 76.0).radius(25.0).center().fill(c(p.primary))
                .border(1.0, ca(0xffffff, 0.35))
                .child(el().absolute(1.0, 1.0).size(74.0, 36.0).radius(24.0).fill(ca(0xffffff, 0.22)))
                .child(crate::icon("\u{E624}", 38.0, 0x0c1105, true))))
        .child(label(title, 30.0, 600.0, TEXT).wrap())
        .child(label(lead, 13.5, 400.0, MUTED).wrap());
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
    let button_text = if busy { "View device picker" } else { "Open device picker" };
    details = details.child(row().gap(10.0).center_y()
        .child(row().key("dashboard-open-device-picker").role("button").label(button_text)
            .focusable(true).w(200.0).h(44.0).radius(22.0).center().gap(8.0)
            .fill(c(p.primary)).border(1.0, ca(0xffffff, 0.30)).with_feedback(0xffffff, true)
            .on_press(|s: &mut State| s.overlay(crate::navigation_model::Overlay::DevicePicker))
            .child(label(button_text, 13.0, 600.0, 0x0c1105)))
        .child(label("Bluetooth LE · no cable needed", 11.5, 400.0, DIM).grow(1.0).wrap()));
    let steps = col().grow(1.0).gap(8.0)
        .child(label("PAIR IN 3 STEPS", 10.5, 500.0, DIM))
        .child(landing_step(p, 1, &step1))
        .child(landing_step(p, 2, "Close other device apps. Open the picker and choose Scan."))
        .child(landing_step(p, 3, step3));
    let mut features = row().w_full().gap(14.0)
        .child(landing_feature(0, crate::NAV[0].3, "Live telemetry", if family == DeviceFamily::Carta { "Check CARTA temperature, battery and session time remaining at a glance." } else { "Check temperature, battery and time remaining at a glance." }, p.primary, "CONTROL"))
        .child(landing_feature(1, crate::NAV[1].3, "Heat Curve Studio", "Build and save custom curves with smooth ramps and holds.", p.iris, "CURVES"))
        .child(landing_feature(4, crate::NAV[5].3, "Dab scoring & XP", "Review temperature traces and estimated draw consistency from recorded history.", 0xffd36e, "SESSIONS"));
    if family != DeviceFamily::Carta {
        features = features.child(landing_feature(3, crate::NAV[3].3, "Lantern & mood lights", if family == DeviceFamily::Proxy { "Fifteen ambient effects from candle flicker to aurora on the Proxy's compact RGB LED, plus palettes, scenes and shows." } else { "Fifteen ambient effects from candle flicker to aurora, plus palettes, scenes and shows." }, 0xff92cb, "LANTERN"));
    }
    let mut content = col().key("dashboard-disconnected").w_full().grow(1.0)
        .scroll(ScrollSpec::default()).gap(12.0)
        .child(panel(p).w_full().radius(24.0).padding(24.0).child(row().w_full().gap(26.0).child(details).child(steps)))
        .child(label("WHAT YOU GET", 11.0, 600.0, MUTED))
        .child(features);
    if model.daily.completed || model.daily.dismissed {
        content = content.child(daily_card(p, model));
    }
    content
}


fn carta_monitor(p: Palette, snap: &Snapshot, model: &DeckView) -> El {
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
        .child(heading(p, "CARTA", "BLUETOOTH LE"))
        .child(label(title, 23., 650., TEXT))
        .child(label(hint, 13., 450., MUTED).wrap());
    if let Some(v) = sample {
        let preset = v.preset.map(|n| format!("Preset {n}")).unwrap_or_else(|| "Manual".into());
        let setting = if v.reported_setting_f.is_finite() && v.reported_setting_f > 0.0 {
            format!("{:.0}°F", v.reported_setting_f)
        } else {
            "Unavailable".into()
        };
        let battery = format!("{}%", v.battery_percent);
        let time = format!("{}:{:02}", v.remaining_s / 60, v.remaining_s % 60);
        info = info.child(row().center_y().justify_between()
                .child(label(if v.charging { "Charging" } else { "Battery" }, 14., 500., MUTED))
                .child(mono(battery, 22., p.primary)))
            .child(progress(p, f64::from(v.battery_percent) / 100., p.primary))
            .child(row().gap(8.)
                .child(stat(p, "°", "Reported setting", &setting))
                .child(stat(p, "#", "Selection", &preset)))
            .child(row().gap(8.)
                .child(stat(p, "◷", "Remaining", &time))
                .child(stat(p, "◎", "Atomizer", if v.atomizer_present { "Attached" } else { "Absent" })))
            .child(label("UTC clock sync handshake on connect is the only write; CARTA keeps its own presets and heat settings.", 11., 400., DIM).wrap());
    }
    let subtitle = match sample {
        Some(v) if !v.atomizer_present => "No atomizer",
        Some(_) if temperature.is_some() => "Live temperature",
        _ => "No reading",
    };
    let dial = panel(p).grow(1.).gap(12.).padding(16.)
        .child(row().center_y().child(pill(status, p.secondary)))
        .child(gauge(p, temperature, subtitle, true));
    col().key("carta-monitor").grow(1.).w_full().gap(12.).scroll(ScrollSpec::default())
        .child(row().gap(12.).w_full().child(dial).child(col().grow(1.).child(info)))
        .child(daily_card(p, model))
}

pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &DeckView,
    controls: Option<&DashboardControls>,
) -> El {
    if matches!(model.device, DeviceView::CartaReadOnly { .. }) {
        return carta_monitor(p, snap, model);
    }
    if matches!(model.device, DeviceView::Disconnected { .. } | DeviceView::Connecting | DeviceView::Error(_)) {
        return disconnected_landing(p, snap, model);
    }
    col()
        .w_full()
        .grow(1.0)
        .scroll(ScrollSpec::default())
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(left(p, snap, model, controls))
                .child(right(p, snap, model, controls)),
        )
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::{State, core_bridge::ActionOutcome, view};
    use rune::Runtime;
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
            assert!(text.contains("ATOMIZER") && !text.contains("CHAMBER"));
        }
    }

    #[test]
    fn carta_unknown_unit_hides_temperature_and_setting() {
        let mut snap = crate::synthetic_fixture();
        let sample = snap.carta.as_mut().unwrap().sample.as_mut().unwrap();
        sample.current_temp_f = None;
        sample.reported_setting_f = f32::NAN;
        let mut state = State::from_preview_snapshot(snap);
        state.page(0);
        let mut rt = Runtime::new(state, view, (1180., 760.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        let text = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" ");
        assert!(text.contains("Unavailable"), "{text}");
        assert!(text.contains("ATOMIZER") && text.contains("73%") && text.contains("Live status"), "{text}");
        assert!(!text.contains("480°F") && !text.contains("NaN"));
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
    fn disconnected_landing_language_follows_remembered_family() {
        for (family, title, forbidden) in [
            (DeviceFamily::Peak, "Connect your Peak Pro", "carta"),
            (DeviceFamily::Proxy, "Connect your Proxy", "carta"),
            (DeviceFamily::Carta, "Connect your CARTA", "puffco"),
        ] {
            let mut snap = Snapshot::default();
            snap.settings.last_device_family = family;
            let mut state = State::from_preview_snapshot(snap);
            state.page(0);
            let mut rt = Runtime::new(state, crate::view, (1440., 900.), rune::Env::new(true, 1.0));
            rt.frame(0.0);
            let text = rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>().join(" | ");
            assert!(text.contains(title), "{family:?}: {text}");
            assert!(!text.to_ascii_lowercase().contains(forbidden), "{family:?}: {text}");
            assert!(rt.find("dashboard-open-device-picker").is_some());
            assert!(rt.find("physical-start").is_none());
            assert_eq!(rt.state.bridge.pending_count(), 0);
        }
    }
}
