// Read-only native Rune History projection. The caller owns filters/selection and data acquisition.
use crate::bound_pages::PageFeedback;
use crate::palette::Palette;
use crate::read_views::{self, HistoryRow, HistoryView, SelectedDetail, SessionFilter};
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill, tile};
use dewpoint_core::scoring::{ScoreBreakdown, SessionKind, TracePoint};
use dewpoint_core::snapshot::SessionSummary;
use rune::{El, Path, ScrollSpec, Shape, col, el, row};

fn scalar(v: f64, precision: usize) -> String {
    if v.is_finite() {
        format!("{v:.precision$}")
    } else {
        "—".into()
    }
}
fn grade_color(p: Palette, g: &str) -> u32 {
    match g {
        "S+" => p.primary,
        "S" => p.secondary,
        "A" => 0x5fe6a0,
        "B" => p.iris,
        "C" => 0xffd36e,
        "-" => MUTED,
        _ => 0xff6b7d,
    }
}
fn stat(name: &str, value: impl Into<String>, glyph: &str, accent: u32) -> El {
    row()
        .grow(1.0)
        .h(76.0)
        .radius(18.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(ca(0xffffff, 13.0 / 255.0))
        .border(1.0, ca(0xffffff, 20.0 / 255.0))
        .child(tile(glyph, accent, 32.0))
        .child(
            col()
                .grow(1.0)
                .gap(3.0)
                .child(label(name, 11.0, 400.0, MUTED))
                .child(label(value, 15.5, 600.0, TEXT)),
        )
}
fn chip(name: impl Into<String>, selected: bool, p: Palette, filter: SessionFilter) -> El {
    let name = name.into();
    let key = match filter {
        SessionFilter::All => "history-filter-all",
        SessionFilter::Profile => "history-filter-profile",
        SessionFilter::Curve => "history-filter-curve",
    };
    el().key(key)
        .role("button")
        .label(name.clone())
        .checked(selected)
        .focusable(true)
        .with_feedback(p.primary, true)
        .on_press(move |state: &mut crate::State| {
            state.history_filter = filter;
            let snapshot = state.bridge.snapshot();
            let visible = state.selected_session.as_deref().is_some_and(|id| {
                snapshot.sessions.iter().any(|s| {
                    s.id == id
                        && (filter == SessionFilter::All
                            || matches!(
                                (filter, s.kind),
                                (SessionFilter::Profile, SessionKind::Profile)
                                    | (SessionFilter::Curve, SessionKind::Curve)
                            ))
                })
            });
            if !visible {
                state.selected_session = None;
                state.selected_session_detail = None;
            }
        })
        .h(30.0)
        .radius(15.0)
        .px(14.0)
        .center()
        .fill(ca(
            if selected { p.primary } else { 0xffffff },
            if selected { 0.13 } else { 0.05 },
        ))
        .border(
            1.0,
            ca(
                if selected { p.primary } else { 0xffffff },
                if selected { 0.52 } else { 0.10 },
            ),
        )
        .child(label(
            name,
            12.5,
            500.0,
            if selected { p.primary } else { MUTED },
        ))
}
fn session_row(p: Palette, r: &HistoryRow<'_>) -> El {
    let s = r.summary;
    let g = grade_color(p, &s.grade);
    let kind = if s.kind == SessionKind::Curve {
        p.iris
    } else {
        p.secondary
    };
    let mut tag_row = row().gap(4.0).min_w(0.0).flex_wrap();
    for tag in s.tags.iter().take(2) {
        tag_row = tag_row.child(pill(tag, kind));
    }
    if s.tags.len() > 2 {
        tag_row = tag_row.child(mono(format!("+{}", s.tags.len() - 2), 9.5, MUTED));
    }
    row()
        .key(format!("history-row-{}", s.id))
        .role("button")
        .label(s.title.clone())
        .checked(r.selected)
        .focusable(true)
        .with_feedback(p.primary, true)
        .on_press({
            let id = s.id.clone();
            move |state: &mut crate::State| {
                state.select_history_record(&id);
            }
        })
        .w_full()
        .min_w(0.0)
        .h(80.0)
        .radius(18.0)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .fill(ca(
            if r.selected { p.primary } else { 0xffffff },
            if r.selected { 0.10 } else { 13.0 / 255.0 },
        ))
        .border(
            if r.selected { 1.4 } else { 1.0 },
            ca(
                if r.selected { p.primary } else { 0xffffff },
                if r.selected { 0.62 } else { 20.0 / 255.0 },
            ),
        )
        .child(
            el().size(46.0, 46.0)
                .radius(14.0)
                .center()
                .fill(ca(g, 0.15))
                .border(1.0, ca(g, 0.36))
                .child(mono(&s.grade, 17.5, g)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(label(&s.title, 14.0, 600.0, TEXT).w_full().min_w(0.0).wrap_anywhere())
                .child(mono(
                    format!("{} • {}", r.date_label, r.duration_label),
                    10.5,
                    DIM,
                ))
                .child(tag_row),
        )
        .child(
            col()
                .gap(5.0)
                .child(mono(scalar(s.total, 1), 18.0, g))
                .child(mono(
                    format!("{}°F • +{} XP", scalar(s.target_temp_f, 0), s.xp),
                    10.0,
                    MUTED,
                )),
        )
}
fn metric(name: &str, v: impl Into<String>) -> El {
    col()
        .grow(1.0)
        .h(56.0)
        .radius(16.0)
        .padding(10.0)
        .gap(4.0)
        .fill(ca(0xffffff, 0.05))
        .border(1.0, ca(0xffffff, 0.08))
        .child(label(name, 9.0, 500.0, MUTED))
        .child(mono(v, 14.0, TEXT))
}
fn detail_header(p: Palette, s: &SessionSummary) -> El {
    let g = grade_color(p, &s.grade);
    let mut tags = row().gap(4.0).min_w(0.0).flex_wrap();
    for tag in &s.tags {
        tags = tags.child(pill(tag, p.primary));
    }
    row()
        .gap(12.0)
        .center_y()
        .w_full()
        .min_w(0.0)
        .child(
            el().size(84.0, 84.0).center().child(
                el().size(76.0, 76.0)
                    .radius(38.0)
                    .center()
                    .fill(ca(g, 0.12))
                    .border(2.6, c(g))
                    .child(mono(&s.grade, 28.0, g)),
            ),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(label(&s.title, 21.0, 600.0, TEXT).w_full().min_w(0.0).wrap_anywhere())
                .child(
                    label(
                        format!(
                            "{} • {} • {}",
                            read_views::date_label(&s.started_at),
                            s.device_name,
                            read_views::kind_label(s)
                        ),
                        12.0,
                        400.0,
                        MUTED,
                    )
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
                )
                .child(tags),
        )
        .child(
            col()
                .gap(4.0)
                .child(mono(format!("{} / 100", scalar(s.total, 1)), 24.0, TEXT))
                .child(mono(format!("+{} XP", s.xp), 11.0, MUTED)),
        )
}
fn chart_shape(p: Palette, trace: &[TracePoint], planned: f64, accent: u32) -> Option<Shape> {
    // Invalid time, telemetry or ordering rejects the full chart rather than drawing a bridge
    // across missing points. Use actual recorded historical samples, never Snapshot::trace.
    if trace.is_empty()
        || !planned.is_finite()
        || planned < 0.
        || trace.iter().any(|v| {
            !v.t.is_finite() || v.t < 0. || !v.actual_f.is_finite() || !v.target_f.is_finite()
        })
        || trace.windows(2).any(|w| w[1].t < w[0].t)
    {
        return None;
    }
    let w = 600.0;
    let h = 200.0;
    let max_t = planned.max(trace.last()?.t).max(20.);
    let x = |t: f64| (t / max_t).clamp(0.0, 1.0) as f32 * w;
    let y = |v: f64| h * (1.0 - ((v - 70.) / (644. - 70.)).clamp(0.0, 1.0) as f32);
    let mut sh = Shape::new();
    for v in [100., 200., 300., 400., 500., 600.] {
        sh = sh.stroke(vec![[0., y(v)], [w, y(v)]], 0.8, ca(0xffffff, 24.0 / 255.0));
    }
    let step = [5., 10., 15., 20., 30., 40., 60.]
        .into_iter()
        .find(|step| max_t / step <= 7.)
        .unwrap_or(60.);
    // A bounded number of valid chart grid lines; pathological timestamps are never looped over.
    for i in 1..=7 {
        let t = step * i as f64;
        if t >= max_t {
            break;
        }
        sh = sh.stroke(vec![[x(t), 0.], [x(t), h]], 0.8, ca(0xffffff, 12.0 / 255.0));
    }
    let actual: Vec<_> = trace.iter().map(|v| [x(v.t), y(v.actual_f)]).collect();
    let target: Vec<_> = trace.iter().map(|v| [x(v.t), y(v.target_f)]).collect();
    // Dash target segments uniformly by path distance. Bound operations to trace size + 1px minimum.
    let mut phase = 0.0_f32;
    for pair in target.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if len <= 0.0 {
            continue;
        }
        let mut offset = 0.0_f32;
        while offset < len {
            let on = phase < 5.;
            let limit = if on { 5. - phase } else { 9. - phase };
            let d = limit.min(len - offset);
            if d <= 0. {
                phase = 0.;
                continue;
            }
            let point = |o: f32| {
                [
                    a[0] + (b[0] - a[0]) * (o / len),
                    a[1] + (b[1] - a[1]) * (o / len),
                ]
            };
            if on {
                sh = sh.stroke(
                    vec![point(offset), point(offset + d)],
                    1.5,
                    ca(p.primary, 0.83),
                );
            }
            if offset + d <= offset {
                break;
            }
            offset += d;
            phase = (phase + d) % 9.;
        }
    }
    if actual.len() >= 2 {
        let mut area = actual.clone();
        area.push([actual.last()?[0], h]);
        area.push([actual.first()?[0], h]);
        sh = sh
            .fill_path(&Path::new().polygon(area), ca(accent, 0.12))
            .stroke(actual.clone(), 6.0, ca(accent, 0.10))
            .stroke(actual.clone(), 2.5, c(accent));
    }
    let last = *actual.last()?;
    let disc = |r: f32| {
        (0..=18)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / 18.;
                [last[0] + a.cos() * r, last[1] + a.sin() * r]
            })
            .collect::<Vec<_>>()
    };
    sh = sh
        .fill_path(&Path::new().polygon(disc(5.5)), ca(accent, 0.20))
        .fill_path(&Path::new().polygon(disc(3.4)), ca(0xffffff, 0.94))
        .fill_path(&Path::new().polygon(disc(1.8)), c(accent));
    Some(sh.view_box(w, h))
}
fn chart(p: Palette, trace: &[TracePoint], planned: f64, accent: u32) -> El {
    let mut plot = col()
        .w_full()
        .h(240.0)
        .padding(12.0)
        .radius(14.0)
        .gap(4.0)
        .fill(ca(p.base, 0.65))
        .border(1.0, ca(p.tint, 0.12));
    if let Some(shape) = chart_shape(p, trace, planned, accent) {
        plot = plot.child(el().grow(1.0).w_full().h_full().shape(shape));
        let max = planned
            .max(trace.last().map(|v| v.t).unwrap_or(0.))
            .max(20.);
        let step = [5., 10., 15., 20., 30., 40., 60.]
            .into_iter()
            .find(|step| max / step <= 7.)
            .unwrap_or(60.);
        // Scale legend stays truthful at any pane size. Precise in-plot text placement
        // remains a renderer parity task; evenly spaced flex labels misstate tick positions.
        plot = plot.child(
            row()
                .w_full()
                .justify_between()
                .child(mono("70–644°F • 100°F grid", 10.0, DIM))
                .child(mono(format!("0–{max:.0}s • {step:.0}s grid"), 10.0, DIM)),
        );
    } else {
        plot = plot.child(el().grow(1.0).center().child(label(
            "Recorded temperature trace unavailable",
            12.5,
            400.0,
            DIM,
        )));
    }
    plot
}
fn score_bar(name: &str, raw: f64, max: f64, weight: f64, accent: u32) -> El {
    let valid = raw.is_finite() && max > 0.;
    let t = if valid {
        (raw / max).clamp(0., 1.) as f32
    } else {
        0.
    };
    let mut track = row().w_full().h(5.0).radius(2.5).fill(ca(0xffffff, 0.10));
    if t > 0. {
        track = track.child(el().grow(t).h_full().radius(2.5).fill(c(accent)));
    }
    if t < 1. {
        track = track.child(el().grow(1. - t));
    }
    col()
        .w_full()
        .gap(2.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(label(name, 11.0, 500.0, MUTED))
                .child(el().grow(1.0))
                .child(mono(
                    if valid {
                        format!("{:.1} / {:.0}", raw * weight, max * weight)
                    } else {
                        "—".into()
                    },
                    11.0,
                    TEXT,
                )),
        )
        .child(track)
}
fn score_details(p: Palette, sc: &ScoreBreakdown) -> El {
    let v2 = sc.scoring_version >= 2;
    let labels: Vec<(&str, f64, f64, u32)> = if v2 {
        vec![
            ("Consistency", sc.consistency, 45., p.primary),
            ("Cloud pull", sc.pull, 25., p.secondary),
            ("Stability", sc.stability, 5., 0x7ddf9f),
            ("In range", sc.extraction, 10., 0xff8dc7),
            ("Completion", sc.completion, 10., p.iris),
            ("Smoothness", sc.smoothness, 5., 0xffd36e),
        ]
    } else {
        vec![
            ("Stability", sc.stability, 30., p.secondary),
            ("Precision", sc.precision, 30., p.primary),
            ("In range", sc.extraction, 15., 0xff8dc7),
            ("Completion", sc.completion, 15., p.iris),
            ("Smoothness", sc.smoothness, 10., 0xffd36e),
        ]
    };
    let weight = if !v2 && sc.draw_estimate.is_some() { 0.6 } else { 1.0 };
    let mut list = col().grow(1.0).min_w(0.0).gap(4.0);
    for (name, score, max, accent) in labels {
        list = list.child(score_bar(name, score, max, weight, accent));
    }
    if v2 {
        list = list.child(label(
            if sc.draw_estimate.is_some() {
                "Draw estimate drives consistency"
            } else {
                "Thermal consistency • no draw estimate"
            },
            11.0,
            400.0,
            MUTED,
        ));
    } else if let Some(d) = sc.draw_estimate {
        list = list.child(score_bar(
            "Draw consistency (est.)",
            d.consistency_pct,
            100.,
            0.4,
            p.secondary,
        ));
    } else {
        list = list.child(label(
            "Draw estimate unavailable • Thermal score only",
            11.0,
            400.0,
            MUTED,
        ));
    }
    let m = sc.metrics;
    let signal_line = if v2 {
        format!(
            "{}°F pull dip • {}°F spread",
            scalar(m.pull_f, 1),
            scalar(m.stability_f, 1)
        )
    } else {
        format!(
            "{}°F tracking error • {}°F spread",
            scalar(m.mean_abs_error_f, 1),
            scalar(m.stability_f, 1)
        )
    };
    let draw_note = if sc.draw_estimate.is_some() {
        if v2 { "Draw estimate drives consistency" } else { "Draw estimate available in score" }
    } else {
        "Draw estimate unavailable"
    };
    col()
        .w_full()
        .gap(8.0)
        .child(
            row().w_full().min_w(0.0).gap(8.0).flex_wrap().child(list).child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(4.0)
                    .child(mono(
                        format!(
                            "{}°F avg • {}°F peak",
                            scalar(m.avg_temp_f, 0),
                            scalar(m.max_temp_f, 0)
                        ),
                        11.0,
                        TEXT,
                    ))
                    .child(mono(signal_line, 10.5, MUTED))
                    .child(label(draw_note, 11.0, 400.0, DIM)),
            ),
        )
        .child(label(&sc.summary, 12.0, 400.0, MUTED))
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .flex_wrap()
                .child(metric("AVG TEMP", format!("{}°F", scalar(m.avg_temp_f, 0))))
                .child(metric(
                    "EXTRACTION",
                    format!("{}%", scalar(m.extraction_pct, 0)),
                ))
                .child(metric("DURATION", read_views::duration_label(m.duration_s)))
                .child(metric("SAMPLES", m.samples.to_string())),
        )
}
fn detail(p: Palette, model: &HistoryView<'_>,rows:&[dewpoint_core::snapshot::SessionSummary],x:&crate::experience::Experience,owned_storage:bool,stacked:bool) -> El {
    let mut d = panel(p).padding(18.0).radius(24.0).gap(8.0).min_w(0.0);
    d = if stacked { d.w_full() } else { d.grow(1.25) };
    match &model.detail {
        SelectedDetail::NoSelection => {
            d.child(label("Session detail", 14.0, 500.0, TEXT))
                .child(label(
                    "Select a session to inspect its trace and scoring breakdown.",
                    12.5,
                    400.0,
                    MUTED,
                ))
        }
        SelectedDetail::SummaryOnly(s) => d
            .child(detail_header(p, s))
            .child(label(
                "Full record not available in this snapshot",
                13.0,
                500.0,
                DIM,
            ))
            .child(label(
                "Trace and component scores require the selected historical record.",
                12.0,
                400.0,
                MUTED,
            )),
        SelectedDetail::Complete {
            summary,
            record,
            trace: _, score,
        } => {
            let (controls,trace)=crate::insights::playback(p,x,record);
            d = d
                .child(detail_header(p, summary))
                .child(label("Recorded heat curve", 13.0, 600.0, TEXT)).child(controls)
                .child(chart(
                    p,
                    trace,
                    record.planned_duration_s,
                    grade_color(p, &summary.grade),
                ));
            d=d.child(crate::insights::ratings(p,x,record,rows,owned_storage));
            if record.score.is_some(){
                let id=record.id.clone();
                let bg_id = record.id.clone();
                d=d.child(label(crate::experience::comparison(rows,record),12.,500.,MUTED).w_full().wrap())
                    .child(crate::experience::chip(p,"Journal & share cards").key("score-image").disabled(!owned_storage).on_press(move|s:&mut crate::State|{if s.selected_session.as_ref()==Some(&bg_id){s.page(6);s.experience.section=Some(1);s.experience.expanded=false;}}))
                    .child(crate::experience::chip(p,"Save report card").key("save-report").disabled(!owned_storage).on_press(move|s:&mut crate::State|{
                        if !s.can_curve_persist(){return}
                        if let Some(r)=s.selected_session_detail.as_ref().filter(|r|r.id==id){
                            s.action_note=Some(crate::experience::export(r).unwrap_or_else(|e|format!("Report failed: {e}")));
                        }
                    }));
            }
            if let Some(score) = score {
                d.child(score_details(p, score))
            } else {
                d.child(label(
                    "No score was saved for this record.",
                    12.0,
                    400.0,
                    DIM,
                ))
            }
        }
    }
}
pub fn view(p: Palette, model: &HistoryView<'_>, rows:&[dewpoint_core::snapshot::SessionSummary], x:&crate::experience::Experience, can_delete: bool, owned_storage: bool, width: f32) -> El {
    let s = model.stats;
    let f = model.filter;
    let mut devices = std::collections::BTreeSet::new();
    for r in rows {
        devices.insert(format!("{:?} · {}", r.family, r.device_name));
    }
    let devices = devices.into_iter().collect::<Vec<_>>();
    let saved_device = x.profile()["history_device"].as_str().unwrap_or("");
    let device = devices.iter().find(|d| d.as_str() == saved_device).cloned().unwrap_or_default();
    let device_count = devices.len();
    let visible = model
        .rows
        .iter()
        .filter(|r| device.is_empty() || format!("{:?} · {}", r.summary.family, r.summary.device_name) == device)
        .collect::<Vec<_>>();
    let visible_sessions = rows
        .iter()
        .filter(|r| device.is_empty() || format!("{:?} · {}", r.family, r.device_name) == device)
        .cloned()
        .collect::<Vec<_>>();
    let mut page = col()
        .key("history-page").child(label(crate::experience::recap(&visible_sessions,chrono::Utc::now()),12.,550.,p.primary).w_full().wrap())
        .grow(1.0)
        .w_full()
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .py(4.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .flex_wrap()
                .center_y()
                .child(pill("Read-only session history", p.secondary))
                .child(el().grow(1.0).min_w(8.0))
                .child(
                    row()
                        .min_w(0.0)
                        .gap(8.0)
                        .flex_wrap()
                        .center_y()
                        .child(
                            el().key("history-export")
                                .h(32.)
                                .px(12.)
                                .center()
                                .radius(9.)
                                .fill(ca(p.tint, 0.16))
                                .border(1.0, ca(p.tint, 0.12))
                                .role("button")
                                .disabled(!owned_storage)
                                .focusable(owned_storage)
                                .with_feedback(p.primary, owned_storage)
                                .on_press(|s: &mut crate::State, tx: &mut rune::Tx| {
                                    s.request_history_export(tx)
                                })
                                .child(label("Export", 11.5, 600., MUTED)),
                        )
                        .child(
                            el().key("history-delete-selected")
                                .h(32.)
                                .px(12.)
                                .center()
                                .radius(9.)
                                .fill(ca(p.tint, 0.16))
                                .border(1.0, ca(p.tint, 0.12))
                                .role("button")
                                .disabled(!can_delete || model.selected_id.is_none())
                                .focusable(can_delete && model.selected_id.is_some())
                                .with_feedback(0xff6b7d, can_delete && model.selected_id.is_some())
                                .on_press(|s: &mut crate::State| s.request_history_confirmation(false))
                                .child(label("Delete selected", 11.5, 600., MUTED)),
                        )
                        .child(
                            el().h(32.)
                                .px(4.)
                                .center_y()
                                .key("history-snapshot")
                                .child(mono("Snapshot", 11.0, DIM)),
                        ),
                ),
        )
        .child(
            row()
                .gap(10.0)
                .w_full()
                .min_w(0.0)
                .flex_wrap()
                .child(stat(
                    "Total Sessions",
                    s.total_sessions.to_string(),
                    "\u{E624}",
                    p.secondary,
                ))
                .child(stat(
                    "Best Score",
                    if s.best_grade.is_empty() {
                        "—".into()
                    } else {
                        format!("{} • {}", scalar(s.best_score, 1), s.best_grade)
                    },
                    "\u{E67E}",
                    0xffd36e,
                ))
                .child(stat(
                    "Average Score",
                    scalar(s.avg_score, 1),
                    "\u{E47C}",
                    p.secondary,
                ))
                .child(stat(
                    "Time Dabbled",
                    read_views::duration_long(s.total_time_s),
                    "\u{E492}",
                    p.secondary,
                ))
                .child(stat("Total XP", s.total_xp.to_string(), "\u{E2DE}", p.iris))
                .child(stat(
                    "Day streak",
                    format!("{} days", s.streak_days),
                    "\u{E108}",
                    p.iris,
                )),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(chip(
                    format!("All  {}", model.counts.all),
                    f == SessionFilter::All,
                    p,
                    SessionFilter::All,
                ))
                .child(chip(
                    format!("Profiles  {}", model.counts.profiles),
                    f == SessionFilter::Profile,
                    p,
                    SessionFilter::Profile,
                ))
                .child(chip(
                    format!("Heat curves  {}", model.counts.curves),
                    f == SessionFilter::Curve,
                    p,
                    SessionFilter::Curve,
                ))
                .child(el().grow(1.0))
                .child(el().key("history-device-filter").role("button").label("Filter history by device").focusable(true).h(30.).px(12.).center().radius(15.).fill(ca(p.secondary,0.10)).border(1.,ca(p.secondary,0.28)).with_feedback(p.primary,true).on_press(move |s:&mut crate::State|{
                    let current=s.experience.profile()["history_device"].as_str().unwrap_or("").to_string();
                    let snap=s.bridge.snapshot();
                    let mut names=std::collections::BTreeSet::new();
                    for r in &snap.sessions { names.insert(format!("{:?} · {}",r.family,r.device_name)); }
                    let names=names.into_iter().collect::<Vec<_>>();
                    let pos=names.iter().position(|d|d==&current).map_or(0,|i|i+1);
                    let next=if pos>=names.len(){String::new()}else{names[pos].clone()};
                    s.experience.set("history_device",serde_json::json!(next),s.live_launch);
                    s.selected_session=None; s.selected_session_detail=None;
                }).child(label(if device.is_empty(){format!("Device · All ({})",device_count)}else{format!("Device · {device} · {} shown",visible.len())},11.5,500.,p.secondary))),
        );
    if model.empty {
        return page.child(
            panel(p).w_full().radius(24.0).padding(22.0).child(
                col()
                    .w_full()
                    .gap(8.0)
                    .center()
                    .child(el().h(16.0))
                    .child(tile("\u{E1A0}", p.primary, 64.0))
                    .child(el().h(4.0))
                    .child(label(
                        if model.counts.all == 0 {
                            "No sessions yet"
                        } else {
                            "No sessions match this filter"
                        },
                        21.0,
                        600.0,
                        TEXT,
                    ))
                    .child(label(
                        "Historical traces and telemetry scores appear here when available.",
                        13.0,
                        400.0,
                        MUTED,
                    ))
                    .child(
                        el().key("history-open-deck")
                            .role("button")
                            .label("Go to Control Deck")
                            .focusable(true)
                            .h(40.0)
                            .w(200.0)
                            .radius(20.0)
                            .center()
                            .fill(c(p.primary))
                            .with_feedback(0xffffff, true)
                            .on_press(|state: &mut crate::State| state.page(0))
                            .child(label("Go to Control Deck", 13.5, 600.0, 0x0c1105)),
                    )
                    .child(el().h(16.0)),
            ),
        );
    }
    let mut list = col().grow([1.0, 1.6, 0.75][p.arrangement.min(2)]).gap(8.0).min_w(0.0);
    for r in &visible {
        list = list.child(session_row(p, r));
    }
    if visible.is_empty() && !device.is_empty() {
        list = list.child(label("No matching sessions for this device.", 12.0, 400.0, MUTED).min_w(0.0).wrap_anywhere());
    }
    if model.truncated {
        list = list.child(label("Showing first 80 matching records", 11.0, 400.0, DIM).min_w(0.0).wrap_anywhere());
    }
    let stacked = width < 760.0;
    let detail = detail(p, model, rows, x, owned_storage, stacked);
    if stacked {
        page = page.child(col().w_full().min_w(0.0).gap(12.0).child(list.w_full()).child(detail));
    } else {
        page = page.child(row().w_full().min_w(0.0).gap(12.0).child(list.grow(1.0)).child(detail));
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::State;
    use rune::{Cx, Env, Runtime};

    fn find_rect(els: &[rune::ElementInfo], key: &str) -> [f32; 4] {
        els.iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    }

    #[test]
    fn history_action_row_spaces_aligns_and_wraps_cleanly() {
        for (size, scale) in [
            ((720.0, 520.0), 1.0),
            ((1280.0, 980.0), 1.0),
            ((720.0, 520.0), 1.25),
            ((1440.0, 900.0), 1.0),
        ] {
            let mut state = State::default();
            state.page(4);
            let mut rt = Runtime::new(state, crate::view, size, Env::new(true, scale));
            rt.frame(0.0);
            let els = rt.elements();
            let context = format!("{size:?} scale {scale}");
            let page = find_rect(&els, "history-page");
            let export = find_rect(&els, "history-export");
            let delete = find_rect(&els, "history-delete-selected");
            let snapshot = find_rect(&els, "history-snapshot");
            for (name, r) in [
                ("export", export),
                ("delete", delete),
                ("snapshot", snapshot),
            ] {
                assert!(
                    r[0] >= page[0] - 1.0 && r[0] + r[2] <= page[0] + page[2] + 1.0,
                    "{name} overflows history at {context}: {r:?} vs {page:?}"
                );
            }
            assert!(
                export[0] + export[2] + 6.0 <= delete[0],
                "export/delete spacing at {context}: {export:?} {delete:?}"
            );
            assert!(
                delete[0] + delete[2] + 6.0 <= snapshot[0],
                "delete/snapshot spacing at {context}: {delete:?} {snapshot:?}"
            );
            assert!(
                (export[1] + export[3] / 2.0 - delete[1] - delete[3] / 2.0).abs() <= 1.5
                    && (snapshot[1] + snapshot[3] / 2.0 - delete[1] - delete[3] / 2.0).abs() <= 1.5,
                "action centers align at {context}: {export:?} {delete:?} {snapshot:?}"
            );
            assert!(export[3] >= 30.0 && delete[3] >= 30.0, "actions have a comfortable hit height at {context}");
        }

        fn narrow_view(state: &State, _: &mut Cx<State>) -> El {
            let snap = state.bridge.snapshot();
            let model = crate::read_views::history(
                &snap,
                state.history_filter,
                state.selected_session.as_deref(),
                state.selected_session_detail.as_ref(),
            );
            crate::bound_pages::history::view(
                crate::palette::THEMES[0],
                &model,
                &snap.sessions,
                &state.experience,
                false,
                false,
                360.0,
            )
        }
        let mut state = State::default();
        state.page(4);
        let mut rt = Runtime::new(state, narrow_view, (360.0, 500.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let els = rt.elements();
        let export = find_rect(&els, "history-export");
        let delete = find_rect(&els, "history-delete-selected");
        let snapshot = find_rect(&els, "history-snapshot");
        let pill = els
            .iter()
            .find(|e| !e.exiting && e.text.as_deref() == Some("Read-only session history"))
            .expect("history pill")
            .rect;
        for (name, r) in [
            ("export", export),
            ("delete", delete),
            ("snapshot", snapshot),
        ] {
            assert!(
                r[0] >= 0.0 && r[0] + r[2] <= 361.0,
                "narrow {name} overflows: {r:?}"
            );
        }
        assert!(
            export[0] + export[2] + 6.0 <= delete[0]
                && delete[0] + delete[2] + 6.0 <= snapshot[0],
            "narrow actions keep spacing: {export:?} {delete:?} {snapshot:?}"
        );
        assert!(
            export[1] >= pill[1] + pill[3] - 1.0,
            "narrow actions wrap below the status pill: pill {pill:?} export {export:?}"
        );
    }
}
