use crate::bound_pages::PageFeedback;
use crate::State;
use crate::curve_text_input_candidate::{CurveTextEditor, fields};
use crate::curve_view_model::CurveViewModel;
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill};
use dewpoint_core::{
    curve::{Curve, Interp, fmt_duration},
    fields::{SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F, UI_DURATION_MAX_S, UI_DURATION_MIN_S},
    snapshot::{ConnStatus, Snapshot},
};
use rune::{El, Path, ScrollSpec, Shape, col, el, row};
fn control(p: Palette, title: &str, primary: bool, w: f32) -> El {
    el().w(w)
        .h(40.0)
        .radius(20.0)
        .center()
        .fill(if primary {
            ca(p.primary, 0.18)
        } else {
            ca(p.tint, 0.10)
        })
        .border(1.0, ca(if primary { p.primary } else { p.tint }, 0.18))
        .child(label(
            title,
            13.0,
            600.0,
            if primary { p.primary } else { MUTED },
        ))
}
fn local_control(
    p: Palette,
    key: &str,
    title: &str,
    primary: bool,
    width: f32,
    enabled: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let button = control(p, title, primary && enabled, width)
        .key(key.to_owned())
        .role("button")
        .label(title)
        .disabled(!enabled);
    if enabled {
        button
            .focusable(true)
            .with_feedback(p.primary, true)
            .on_press(move |s: &mut State| action(s))
    } else {
        button
    }
}
fn add_candidate(curve: &Curve) -> Option<(f64, f64)> {
    if curve.keyframes.len() >= 24 || !curve.duration_s.is_finite() {
        return None;
    }
    let mut points = curve.sorted().iter().map(|k| k.t).collect::<Vec<_>>();
    points.extend([0.0, curve.duration_s]);
    points.sort_by(f64::total_cmp);
    let pair = points
        .windows(2)
        .filter(|p| p[1] - p[0] > 1e-6)
        .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))?;
    let t = (pair[0] + pair[1]) * 0.5;
    Some((t, curve.sample(t)))
}
fn selected_point(model: &CurveViewModel) -> Option<(usize, &dewpoint_core::curve::Keyframe)> {
    let index = model.selected_keyframe()?;
    Some((index, model.draft()?.keyframes.get(index)?))
}
fn can_move(model: &CurveViewModel, dt: f64, dtemp: f64) -> bool {
    let Some((i, k)) = selected_point(model) else {
        return false;
    };
    let Some(c) = model.draft() else {
        return false;
    };
    let (t, temp) = (k.t + dt, k.temp_f + dtemp);
    (0.0..=c.duration_s).contains(&t)
        && (SAFE_TEMP_MIN_F..=SAFE_TEMP_MAX_F).contains(&temp)
        && !c
            .keyframes
            .iter()
            .enumerate()
            .any(|(j, k)| j != i && k.t == t)
}
fn move_point(state: &mut State, dt: f64, dtemp: f64) {
    if !can_move(&state.curve_model, dt, dtemp) {
        return;
    }
    if let Some((i, k)) = selected_point(&state.curve_model) {
        let (t, temp) = (k.t + dt, k.temp_f + dtemp);
        let _ = state.curve_model.move_keyframe(i, t, temp);
    }
}
fn can_duration(model: &CurveViewModel, delta: f64) -> bool {
    model.draft().is_some_and(|c| {
        let d = c.duration_s + delta;
        (UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&d) && c.keyframes.iter().all(|k| k.t <= d)
    })
}
fn step_duration(state: &mut State, delta: f64) {
    if !can_duration(&state.curve_model, delta) {
        return;
    }
    if let Some(c) = state.curve_model.draft() {
        let value = c.duration_s + delta;
        let _ = state.curve_model.set_duration(value);
    }
}
fn editor_controls(p: Palette, m: &CurveViewModel) -> El {
    let pending = m.is_pending();
    let active = selected_point(m);
    let active_text = active
        .map(|(i, k)| {
            format!(
                "KEYFRAME {} | {:.1}s | {:.0}F | {}",
                i + 1,
                k.t,
                k.temp_f,
                k.interp.label()
            )
        })
        .unwrap_or_else(|| "No keyframe selected".into());
    let can_remove =
        m.draft().is_some_and(|c| c.keyframes.len() > 2) && active.is_some() && !pending;
    col()
        .gap(7.0)
        .child(label(active_text, 11.0, 600.0, MUTED))
        .child(
            row()
                .gap(5.0)
                .child(local_control(
                    p,
                    "curve-time-minus",
                    "Time -1s",
                    false,
                    84.0,
                    !pending && can_move(m, -1.0, 0.0),
                    |s| move_point(s, -1.0, 0.0),
                ))
                .child(local_control(
                    p,
                    "curve-time-plus",
                    "Time +1s",
                    false,
                    84.0,
                    !pending && can_move(m, 1.0, 0.0),
                    |s| move_point(s, 1.0, 0.0),
                ))
                .child(local_control(
                    p,
                    "curve-temp-minus",
                    "Temp -5F",
                    false,
                    84.0,
                    !pending && can_move(m, 0.0, -5.0),
                    |s| move_point(s, 0.0, -5.0),
                ))
                .child(local_control(
                    p,
                    "curve-temp-plus",
                    "Temp +5F",
                    false,
                    84.0,
                    !pending && can_move(m, 0.0, 5.0),
                    |s| move_point(s, 0.0, 5.0),
                )),
        )
        .child(
            row()
                .gap(5.0)
                .child(local_control(
                    p,
                    "curve-interp",
                    "Interpolation",
                    false,
                    111.0,
                    !pending && active.is_some(),
                    |s| {
                        if let Some((i, k)) = selected_point(&s.curve_model) {
                            let next = match k.interp {
                                Interp::Linear => Interp::Smooth,
                                Interp::Smooth => Interp::Hold,
                                Interp::Hold => Interp::Linear,
                            };
                            let _ = s.curve_model.set_interpolation(i, next);
                        }
                    },
                ))
                .child(local_control(
                    p,
                    "curve-remove",
                    "Remove",
                    false,
                    84.0,
                    can_remove,
                    |s| {
                        if let Some(i) = s.curve_model.selected_keyframe() {
                            let _ = s.curve_model.remove_keyframe(i);
                        }
                    },
                ))
                .child(local_control(
                    p,
                    "curve-duration-minus",
                    "Duration -5s",
                    false,
                    111.0,
                    !pending && can_duration(m, -5.0),
                    |s| step_duration(s, -5.0),
                ))
                .child(local_control(
                    p,
                    "curve-duration-plus",
                    "Duration +5s",
                    false,
                    111.0,
                    !pending && can_duration(m, 5.0),
                    |s| step_duration(s, 5.0),
                )),
        )
}
fn summary(curve: &Curve) -> String {
    let mut text = curve
        .sorted()
        .iter()
        .take(4)
        .map(|k| format!("{:.0}", k.temp_f))
        .collect::<Vec<_>>()
        .join(" > ");
    if curve.keyframes.len() > 4 {
        text.push_str(" > ...");
    }
    format!("{text} / {:.0}s", curve.duration_s)
}
fn curve_card(p: Palette, c: &Curve, selected: bool, enabled: bool) -> El {
    let card = col()
        .w_full()
        .h(50.0)
        .radius(13.0)
        .px(12.0)
        .py(8.0)
        .gap(4.0)
        .fill(if selected {
            ca(p.primary, 0.10)
        } else {
            ca(p.tint, 0.025)
        })
        .border(if selected { 1.0 } else { 0.0 }, ca(p.primary, 0.45))
        .child(label(
            &c.name,
            13.0,
            600.0,
            if selected { p.primary } else { TEXT },
        ))
        .child(mono(summary(c), 9.0, DIM))
        .key(format!("curve-card-{}", c.id))
        .role("button")
        .label(&c.name)
        .disabled(!enabled)
        .checked(selected);
    if enabled {
        let id = c.id.clone();
        card.focusable(true)
            .with_feedback(p.primary, true)
            .on_press(move |state: &mut State| {
                let snapshot = state.bridge.snapshot();
                let _ = state.curve_model.select(&snapshot, &id);
            })
    } else {
        card
    }
}
fn catalogue(p: Palette, s: &Snapshot, m: &CurveViewModel) -> El {
    let mut cards = col()
        .w_full()
        .gap(5.0)
        .child(label("BUILT-IN PRESETS", 11.0, 700.0, MUTED).pl(3.0));
    for c in s.curves.iter().filter(|c| c.builtin) {
        cards = cards.child(curve_card(
            p,
            c,
            m.selected_id() == Some(c.id.as_str()),
            m.draft().is_none() && !m.is_pending(),
        ));
    }
    if !s.curves.iter().any(|c| c.builtin) {
        cards = cards.child(label("No presets loaded", 11.0, 400.0, DIM));
    }
    cards = cards.child(label("MY CURVES", 11.0, 700.0, MUTED).pl(3.0));
    for c in s.curves.iter().filter(|c| !c.builtin) {
        cards = cards.child(curve_card(
            p,
            c,
            m.selected_id() == Some(c.id.as_str()),
            m.draft().is_none() && !m.is_pending(),
        ));
    }
    if !s.curves.iter().any(|c| !c.builtin) {
        cards = cards.child(label("No saved custom curves", 11.0, 400.0, DIM));
    }
    panel(p).w(235.0).padding(12.0).gap(12.0).child(cards)
}
fn fresh(s: &Snapshot) -> bool {
    s.connection.status == ConnStatus::Connected
        && s.carta.is_none()
        && s.device.is_some()
        && !s.live.stale
        && s.live.updated_ms > 0
}
fn current_run<'a>(
    s: &'a Snapshot,
    m: &CurveViewModel,
) -> Option<&'a dewpoint_core::snapshot::CurveRunInfo> {
    if !fresh(s) || m.draft().is_some() {
        return None;
    }
    let run = s.curve_run.as_ref()?;
    (m.selected_id() == Some(run.curve_id.as_str())).then_some(run)
}
// Shape::view_box stretches each axis independently. Construct the shape in
// the plot's exact logical dimensions, rather than stretching a fixed 600x210
// source (which made circular keyframes elliptical on ultrawide displays).
fn plotting_shape(p: Palette, s: &Snapshot, m: &CurveViewModel, size: (f32, f32)) -> Shape {
    let (w, h) = size;
    let inset = 7.0;
    let plot_w = (w - 2.0 * inset).max(1.0);
    let plot_h = (h - 2.0 * inset).max(1.0);
    let duration = m
        .preview_curve(s)
        .map(|c| c.duration_s)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(60.0);
    let x = |t: f64| inset + (t / duration) as f32 * plot_w;
    let y = |v: f64| inset + plot_h * ((600.0 - v) / 250.0) as f32;
    let mut grid = Shape::new();
    for i in 0..=6 {
        let t = duration * i as f64 / 6.0;
        grid = grid.stroke(vec![[x(t), inset], [x(t), inset + plot_h]], 0.8, ca(p.tint, 0.12));
    }
    for v in [350.0, 400.0, 450.0, 500.0, 550.0, 600.0] {
        grid = grid.stroke(vec![[inset, y(v)], [inset + plot_w, y(v)]], 0.8, ca(p.tint, 0.14));
    }
    if let Ok(samples) = m.preview_samples(s, 192) {
        let path = samples
            .into_iter()
            .map(|(t, v)| [x(t), y(v)])
            .collect::<Vec<_>>();
        let mut fill = path.clone();
        fill.extend([[inset + plot_w, inset + plot_h], [inset, inset + plot_h]]);
        grid = grid
            .fill_path(&Path::new().polygon(fill), ca(p.primary, 0.08))
            .stroke(path.clone(), 6.0, ca(p.primary, 0.10))
            .stroke(path, 2.0, c(p.primary));
        if let Some(curve) = m.preview_curve(s) {
            for k in curve.sorted() {
                let pt = [x(k.t), y(k.temp_f)];
                let circle = (0..=24)
                    .map(|i| {
                        let a = std::f32::consts::TAU * i as f32 / 24.0;
                        [pt[0] + 5.0 * a.cos(), pt[1] + 5.0 * a.sin()]
                    })
                    .collect::<Vec<_>>();
                grid = grid
                    .fill_path(&Path::new().polygon(circle.clone()), c(p.base))
                    .stroke(circle, 1.6, c(TEXT));
            }
        }
    }
    // Never present a stale or different run as the selected curve's actual trace.
    if current_run(s, m).is_some()
        && s.trace
            .iter()
            .all(|v| v.t.is_finite() && v.actual_f.is_finite())
        && s.trace.windows(2).all(|w| w[0].t <= w[1].t)
    {
        // Clip out-of-range segments without connecting lines across the omitted
        // samples (e.g. room-temperature readings while preheating).
        for segment in s
            .trace
            .split(|v| !(0.0..=duration).contains(&v.t) || !(350.0..=600.0).contains(&v.actual_f))
        {
            if segment.len() < 2 {
                continue;
            }
            let step = (segment.len() / 1024).max(1);
            let mut actual = segment
                .iter()
                .step_by(step)
                .map(|v| [x(v.t), y(v.actual_f)])
                .collect::<Vec<_>>();
            if let Some(v) = segment.last() {
                let pt = [x(v.t), y(v.actual_f)];
                if actual.last() != Some(&pt) {
                    actual.push(pt);
                }
            }
            if actual.len() >= 2 {
                grid = grid.stroke(actual, 1.6, c(p.secondary));
            }
        }
    }
    grid.view_box(w, h)
}
fn chart(p: Palette, s: &Snapshot, m: &CurveViewModel, size: (f32, f32)) -> El {
    // 24pt padding, 35pt label column, 4pt row gap; reserve two points for
    // the border. Height reserves the x-axis caption, gap and padding.
    let plot_size = ((size.0 - 65.0).max(40.0), (size.1 - 47.0).max(40.0));
    let mut ys = col().w(35.0).h(plot_size.1).justify_between();
    for v in [600, 550, 500, 450, 400, 350] {
        ys = ys.child(mono(v.to_string(), 10.0, DIM));
    }
    let mut ts = row().w(plot_size.0).h(16.0).justify_between();
    let duration = m
        .preview_curve(s)
        .map(|c| c.duration_s)
        .filter(|v| v.is_finite() && *v > 0.0);
    for i in 0..=6 {
        ts = ts.child(mono(
            duration
                .map(|d| format!("{:.0}s", d * i as f64 / 6.0))
                .unwrap_or_else(|| "--".into()),
            10.0,
            DIM,
        ));
    }
    col().key("curve-chart")
        .w_full()
        .h(size.1)
        .min_h(size.1)
        .padding(12.0)
        .gap(5.0)
        .radius(14.0)
        .fill(ca(p.base, 0.70))
        .border(1.0, ca(p.tint, 0.10))
        .child(
            row().h(plot_size.1)
                .gap(4.0)
                .child(ys)
                .child(el().key("curve-plot").size(plot_size.0, plot_size.1)
                    .shape(plotting_shape(p, s, m, plot_size))),
        )
        .child(row().gap(4.0).child(el().w(35.0)).child(ts))
}
fn stat(p: Palette, name: &str, value: &str, color: u32) -> El {
    panel(p)
        .grow(1.0)
        .radius(11.0)
        .padding(10.0)
        .gap(5.0)
        .child(label(name, 10.0, 600.0, DIM))
        .child(mono(value, 20.0, color))
}
fn temp(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| format!("{v:.0} F"))
        .unwrap_or_else(|| "--".into())
}
fn duration(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(fmt_duration)
        .unwrap_or_else(|| "--".into())
}
// Keep the curve plot readable on short ultrawide windows, including edit mode.
// Chart padding/axes consume 65pt horizontal and 47pt vertical in chart().
// If this exceeds the viewport budget, the page's existing vertical scroll
// exposes the entire editor rather than compressing the graph into a strip.
fn chart_dimensions(size: (f32, f32), reserve: f32, min_chart: f32) -> (f32, f32) {
    let width = (size.0 - 32.0).max(1.0);
    let aspect_height = (width - 65.0).max(40.0) / 3.5 + 47.0;
    (width, (size.1 - reserve).max(min_chart).max(aspect_height))
}

fn stage(
    p: Palette,
    s: &Snapshot,
    m: &CurveViewModel,
    editor: &CurveTextEditor,
    can_persist: bool,
    can_run:bool,
    stop_control:Option<&crate::physical_control_render::RenderControl>,
    size: (f32, f32),
) -> El {
    let curve = m.preview_curve(s);
    let run = current_run(s, m);
    let title = curve
        .map(|c| c.name.as_str())
        .unwrap_or("No curve selected");
    let desc = curve
        .map(|c| c.description.as_str())
        .filter(|d| !d.trim().is_empty())
        .unwrap_or("Choose a saved curve to inspect its keyframes and preview.");
    let kind = if m.draft().is_some() {
        if m.is_dirty() {
            "UNSAVED DRAFT"
        } else {
            "DRAFT"
        }
    } else if curve.is_some_and(|c| c.builtin) {
        "PRESET"
    } else if curve.is_some() {
        "SAVED"
    } else {
        "UNAVAILABLE"
    };
    let preview_setpoint = curve
        .filter(|c| c.validate().is_ok())
        .map(|c| c.sample(0.0));
    let actual = run.map(|r| r.actual_f);
    // Reserve room for the title/legend/stats/actions/keyframes, with extra
    // room for the draft controls. Small windows retain their native page
    // scrollbar instead of shrinking or clipping editable controls.
    let reserve = if m.draft().is_some() { 570.0 } else { 336.0 };
    let min_chart = if m.draft().is_some() { 220.0 } else { 260.0 };
    let chart_size = chart_dimensions(size, reserve, min_chart);
    let mut body = panel(p).key("curve-stage")
        .w(size.0)
        .min_w(0.0)
        .min_h(size.1)
        .padding(16.0)
        .gap(14.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label(title, 23.0, 700.0, TEXT))
                .child(
                    row().gap(5.0).child(pill(kind, p.iris)).child(pill(
                        curve
                            .map(|c| format!("{:.0}s", c.duration_s))
                            .unwrap_or_else(|| "--".into()),
                        p.primary,
                    )),
                ),
        )
        .child(if m.draft().is_some() {
            fields(
                p,
                editor,
                m.is_pending(),
                |s: &mut State, g, f| s.curve_text.edit_mut(&s.curve_model, g, f),
                |s: &mut State, g, f| {
                    let _ = s.curve_text.changed(&mut s.curve_model, g, f);
                },
            )
        } else {
            label(desc, 12.0, 400.0, MUTED)
        })
        .child(chart(p, s, m, chart_size))
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(
                    row()
                        .gap(10.0)
                        .child(label("Curve setpoint", 11.0, 500.0, p.primary))
                        .child(label(
                            if actual.is_some() {
                                "Chamber actual"
                            } else {
                                "Chamber actual unavailable"
                            },
                            11.0,
                            500.0,
                            if actual.is_some() { p.secondary } else { DIM },
                        ))
                        .child(label("Keyframe", 11.0, 500.0, TEXT)),
                )
                .child(mono(
                    curve
                        .map(|c| format!("{} keyframes", c.keyframes.len()))
                        .unwrap_or_else(|| "--".into()),
                    10.0,
                    DIM,
                )),
        )
        .child(
            row()
                .w_full()
                .gap(7.0)
                .child(stat(
                    p,
                    "ELAPSED TIME",
                    &duration(run.map(|r| r.elapsed_s)),
                    TEXT,
                ))
                .child(stat(
                    p,
                    if run.is_some() {
                        "CURVE SETPOINT"
                    } else {
                        "PREVIEW START"
                    },
                    &temp(run.map(|r| r.setpoint_f).or(preview_setpoint)),
                    p.primary,
                ))
                .child(stat(p, "CHAMBER", &temp(actual), p.secondary))
                .child(stat(
                    p,
                    "DURATION",
                    &duration(run.map(|r| r.duration_s).or(curve.map(|c| c.duration_s))),
                    TEXT,
                )),
        );
    if m.draft().is_some() {
        body = body
            .child(
                row()
                    .gap(7.0)
                    .child(local_control(
                        p,
                        "curve-save",
                        "Save",
                        true,
                        100.0,
                        can_persist
                            && !m.is_pending()
                            && m.validate_draft().is_ok()
                            && editor.permit_save(m),
                        |s| s.request_curve_persistence(true),
                    ))
                    .child(local_control(
                        p,
                        "curve-cancel",
                        "Cancel",
                        false,
                        80.0,
                        !m.is_pending(),
                        |s| {
                            if s.curve_model.cancel().is_ok() {
                                s.curve_text.sync(&s.curve_model);
                            }
                        },
                    ))
                    .child(local_control(
                        p,
                        "curve-add",
                        "+ Keyframe",
                        false,
                        110.0,
                        !m.is_pending() && m.draft().and_then(add_candidate).is_some(),
                        |s| {
                            if let Some((t, v)) = s.curve_model.draft().and_then(add_candidate) {
                                let _ = s.curve_model.add_keyframe(t, v, Interp::Linear);
                            }
                        },
                    )),
            )
            .child(editor_controls(p, m));
        if let Err(error) = m.validate_draft() {
            body = body.child(label(
                format!("Draft validation: {error:?}"),
                11.0,
                500.0,
                0xffaa88,
            ));
        }
    } else {
        body = body.child(
            row()
                .gap(7.0)
                .child(if s.curve_run.is_some() || s.session.curve_run {
                    let expected=stop_control.cloned();
                    local_control(p,"curve-stop","Stop Curve",true,160.0,expected.is_some(),move |state|{
                        if let Some(expected)=expected.clone(){state.request_physical_control(expected,crate::control_intents::ControlAction::Stop);}
                    })
                }else{
                    let expected=m.selected(s).cloned();
                    let displayed=std::sync::Arc::new(s.clone());
                    let enabled=can_run&&!m.is_pending()&&expected.as_ref().is_some_and(|c|c.validate().is_ok());
                    local_control(p,"curve-run","Run Curve",true,160.0,enabled,move |state|{
                        if let Some(curve)=expected.clone(){state.request_curve_run(displayed.clone(),curve);}
                    })
                })
                .child(local_control(
                    p,
                    "curve-edit",
                    if matches!(m.edit_denial(s), Some(crate::curve_view_model::Denied::Builtin)) { "Read-only" } else { "Edit" },
                    false,
                    75.0,
                    m.edit_denial(s).is_none(),
                    |state| state.request_curve_edit(),
                ))
                .child(local_control(
                    p,
                    "curve-duplicate",
                    if matches!(m.edit_denial(s), Some(crate::curve_view_model::Denied::Builtin)) { "Copy to edit" } else { "Duplicate" },
                    false,
                    105.0,
                    !m.is_pending() && m.selected(s).is_some(),
                    |state| {
                        let snap = state.bridge.snapshot();
                        match state.curve_model.begin_duplicate(&snap) {
                            Ok(()) => {
                                state.curve_text.sync(&state.curve_model);
                                state.action_note = None;
                            }
                            Err(error) => state.action_note = Some(format!("Curve could not be duplicated: {error:?}")),
                        }
                    },
                ))
                .child(local_control(
                    p,
                    "curve-delete",
                    "Delete",
                    false,
                    78.0,
                    can_persist && !m.is_pending() && m.selected(s).is_some_and(|c| !c.builtin),
                    |state| state.request_curve_persistence(false),
                ))
                .child(local_control(
                    p,
                    "curve-share",
                    "Share",
                    false,
                    77.0,
                    !m.is_pending() && m.selected(s).is_some(),
                    |state| state.open_curve_share(),
                )),
        );
    }
    body = body
        .child(label(
            if m.is_pending() {
                "A request is awaiting confirmation."
            } else {
                if can_run {"Run opens a confirmation of the exact saved curve. Save/Delete require confirmed readback."}
                else if stop_control.is_some() && (s.curve_run.is_some()||s.session.curve_run) {"Stop requests the existing scoped same-device stop. No new curve may start while active."}
                else if can_persist {crate::curve_run_confirmation::snapshot_run_denial(s).unwrap_or("Owned storage: Save/Delete require confirmed readback. Run requires an owned live session with no pending requests.")}
                else {"Local name, description and keyframe draft editing. Save, Run, Delete and import persistence are disabled in preview."}
            },
            11.0,
            400.0,
            MUTED,
        ))
        .child(el().w_full().h(1.0).fill(ca(p.tint, 0.16)));
    if let Some(curve) = curve {
        let keyframes = curve.sorted();
        for (group, chunk) in keyframes.chunks(4).enumerate() {
            let mut r = row().gap(4.0);
            for (i, k) in chunk.iter().enumerate() {
                let n = group * 4 + i;
                let title = format!(
                    "#{} / {:.1}s / {:.0}F / {}",
                    n + 1,
                    k.t,
                    k.temp_f,
                    k.interp.label()
                );
                let chip = pill(
                    title.clone(),
                    if m.selected_keyframe() == Some(n) {
                        p.primary
                    } else {
                        DIM
                    },
                )
                .key(format!("curve-keyframe-{n}"));
                r = r.child(if m.draft().is_some() && !m.is_pending() {
                    chip.role("button")
                        .label(title)
                        .checked(m.selected_keyframe() == Some(n))
                        .focusable(true)
                        .with_feedback(p.primary, true)
                        .on_press(move |state: &mut State| {
                            let _ = state.curve_model.select_keyframe(n);
                        })
                } else {
                    chip
                });
            }
            body = body.child(r);
        }
    }
    body
}
pub fn view(
    p: Palette,
    snap: &Snapshot,
    model: &CurveViewModel,
    editor: &CurveTextEditor,
    can_persist: bool,
    can_run:bool,
    stop_control:Option<&crate::physical_control_render::RenderControl>,
    viewport: (f32, f32),
) -> El {
    let builtin = snap.curves.iter().filter(|c| c.builtin).count();
    let custom = snap.curves.len() - builtin;
    let status = if let Some(run) = &snap.curve_run {
        if fresh(snap) {
            run.phase.label()
        } else {
            "Run state unavailable"
        }
    } else {
        "Idle"
    };
    let stage_size = ((viewport.0 - 247.0).max(1.0), (viewport.1 - 52.0).max(1.0));
    col()
        .w_full()
        .grow(1.0)
        .scroll(ScrollSpec::default())
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label(
                    format!("{builtin} presets / {custom} custom / {status}"),
                    12.0,
                    500.0,
                    MUTED,
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(local_control(
                            p,
                            "curve-new",
                            "+ New Curve",
                            true,
                            117.0,
                            model.draft().is_none() && !model.is_pending(),
                            |state| {
                                let snap = state.bridge.snapshot();
                                if state.curve_model.begin_new(&snap).is_ok() {
                                    state.curve_text.sync(&state.curve_model);
                                }
                            },
                        ))
                        .child(local_control(
                            p,
                            "curve-import",
                            "Import code",
                            false,
                            104.0,
                            model.draft().is_none() && !model.is_pending(),
                            |s| s.open_curve_import(),
                        )),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(catalogue(p, snap, model).min_h(stage_size.1))
                .child(stage(p, snap, model, editor, can_persist,can_run,stop_control,stage_size)),
        )
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::{State, view};
    use rune::Runtime;

    #[test]
    fn curve_draft_plot_is_responsive_and_stays_readable() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        let mut plots = Vec::new();
        for size in [(1180., 760.), (1280., 800.), (3440., 1440.), (3440., 800.)] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(1);
            state.curve_model.begin_new(&snap).expect("local draft");
            state.curve_text.sync(&state.curve_model);
            let mut rt = Runtime::new(state, view, size, rune::Env::new(true, 1.0));
            rt.frame(0.0);
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).expect(key).rect;
            let plot = rect("curve-plot");
            let page = rect("curves-page");
            assert!(plot[2] / plot[3] <= 3.51, "flattened draft plot at {size:?}: {plot:?}");
            assert!(plot[0] >= page[0] && plot[0] + plot[2] <= page[0] + page[2] + 1.0);
            assert!(rt.state.curve_model.draft().is_some());
            assert_eq!(rt.state.bridge.pending_count(), 0);
            plots.push(plot);
        }
        assert!(plots[2][3] > plots[1][3] * 2.0, "ultrawide draft should grow on both axes: {plots:?}");
    }

    #[test]
    fn curve_fullscreen_plot_grows_and_keeps_keyframe_geometry_unstretched() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        let mut plots = Vec::new();
        for (size, scale) in [((1180., 760.), 1.0), ((1440., 900.), 1.25), ((3440., 1440.), 1.0), ((1180., 1440.), 1.0)] {
            let mut state = State::from_preview_snapshot(snap.clone());
            state.page(1);
            let mut rt = Runtime::new(state, view, size, rune::Env::new(true, scale));
            rt.frame(0.0);
            let elements = rt.elements();
            let rect = |key: &str| elements.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).expect(key).rect;
            let page = rect("curves-page");
            let stage = rect("curve-stage");
            let chart = rect("curve-chart");
            let plot = rect("curve-plot");
            assert!(plot.into_iter().all(f32::is_finite));
            assert!(plot[2] > 450.0 && plot[3] >= 210.0, "invalid curve plot {size:?}: {plot:?}");
            assert!(stage[0] + stage[2] <= page[0] + page[2] + 1.0, "stage outside viewport: {stage:?}");
            assert!(plot[0] >= chart[0] && plot[0] + plot[2] <= chart[0] + chart[2] + 1.0, "chart plot overflow: {plot:?}");
            assert!(plot[1] >= chart[1] && plot[1] + plot[3] <= chart[1] + chart[3] + 1.0, "chart plot height overflow: {plot:?}");
            // The view box spans the measured logical plot, not a scaled
            // 600x210 source. The same 5pt circular keyframe geometry and
            // stroke widths are therefore retained at every window size.
            let shape = plotting_shape(crate::THEMES[rt.state.theme], &rt.state.bridge.snapshot(), &rt.state.curve_model, (plot[2], plot[3]));
            assert_eq!(shape.view_box, Some([plot[2], plot[3]]));
            assert!(!shape.is_empty());
            assert_eq!(rt.state.bridge.pending_count(), 0);
            assert!(rt.state.last_action.is_none());
            plots.push(plot);
        }
        assert!(plots[2][2] > plots[1][2] * 2.0 && plots[2][3] > plots[1][3] * 2.0, "ultrawide should use both axes: {plots:?}");
        assert!(plots[3][3] > plots[0][3] * 2.0, "tall window should not leave the chart fixed-height: {plots:?}");
    }

    #[test]
    fn new_curve_edit_and_cancel_are_local_only() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(1);
        let mut rt = Runtime::new(state, view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        let click = |rt: &mut Runtime<State>, key: &str| {
            rt.frame(0.0);
            let (x, y) = rt.find(key).expect(key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        };
        let id = snap.curves[1].id.clone();
        click(&mut rt, &format!("curve-card-{id}"));
        assert_eq!(rt.state.curve_model.selected_id(), Some(id.as_str()));
        click(&mut rt, "curve-new");
        assert_eq!(rt.state.curve_model.draft().unwrap().keyframes.len(), 2);
        click(&mut rt, "curve-add");
        assert_eq!(rt.state.curve_model.draft().unwrap().keyframes.len(), 3);
        let before = selected_point(&rt.state.curve_model).unwrap().1.temp_f;
        click(&mut rt, "curve-temp-plus");
        assert_eq!(
            selected_point(&rt.state.curve_model).unwrap().1.temp_f,
            before + 5.0
        );
        click(&mut rt, "curve-cancel");
        assert!(rt.state.curve_model.draft().is_none());
        assert_eq!(rt.state.bridge.snapshot().curves, snap.curves);
        assert!(rt.state.last_action.is_none());
    }

    #[test]
    fn saved_curve_edit_and_builtin_copy_are_local_only() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        let original = snap.curves[0].clone();
        let mut saved = original.clone();
        saved.id = "local-fixture".into();
        saved.name = "Local fixture".into();
        saved.builtin = false;
        snap.curves.insert(0, saved.clone());
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(1);
        let mut rt = Runtime::new(state, view, (1440.0, 900.0), rune::Env::new(true, 1.0));
        let click = |rt: &mut Runtime<State>, key: &str| {
            rt.frame(0.0);
            let (x, y) = rt.find(key).expect(key);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        };
        click(&mut rt, "curve-card-local-fixture");
        click(&mut rt, "curve-edit");
        assert_eq!(rt.state.curve_model.draft().unwrap().id, saved.id);
        click(&mut rt, "curve-cancel");
        click(&mut rt, &format!("curve-card-{}", original.id));
        click(&mut rt, "curve-edit");
        assert!(rt.state.curve_model.draft().is_none());
        click(&mut rt, "curve-duplicate");
        let draft = rt.state.curve_model.draft().unwrap();
        assert!(!draft.builtin && draft.id.is_empty());
        assert_eq!(rt.state.bridge.snapshot().curves, snap.curves);
        assert!(rt.state.last_action.is_none());
    }
}
