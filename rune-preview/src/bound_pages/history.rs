// Read-only native Rune History projection. The caller owns filters/selection and data acquisition.
use crate::bound_pages::PageFeedback;
use crate::palette::Palette;
use crate::read_views::{self, HistoryRow, HistoryView, SelectedDetail, SessionFilter};
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill, tile};
use dewpoint_core::scoring::ScoreBreakdown;
use dewpoint_core::snapshot::SessionSummary;
use rune::{El, ScrollSpec, col, el, row};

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
        .min_h(68.0)
        .min_w(140.0)
        .radius(10.0)
        .padding(10.0)
        .gap(8.0)
        .center_y()
        .fill(ca(0xffffff, 0.025))
        .child(tile(glyph, accent, 26.0))
        .child(
            col()
                .grow(1.0)
                .gap(3.0)
                .child(label(name, 12.0, 400.0, MUTED).wrap())
                .child(label(value, 17.0, 600.0, TEXT).wrap()),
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
        .on_press(move |state: &mut crate::State, tx: &mut rune::Tx| {
            reset_scroll(tx);
            state.history_filter = filter;
            let snapshot = state.bridge.snapshot();
            let visible = read_views::history_for_device(
                &snapshot, filter, state.selected_session.as_deref(), None,
                state.experience.profile()["history_device"].as_str().unwrap_or(""),
            ).selected_explicitly;
            if !visible {
                state.selected_session = None;
                state.selected_session_detail = None;
            }
        })
        .h(30.0)
        .radius(8.0)
        .px(12.0)
        .center()
        .fill(ca(0xffffff, if selected { 0.14 } else { 0.0 }))
        .child(label(
            name,
            12.5,
            500.0,
            if selected { TEXT } else { MUTED },
        ))
}
pub(super) fn device_label(session: &SessionSummary) -> String {
    read_views::history_device_label(session)
}

fn reset_scroll(tx: &mut rune::Tx) {
    tx.scroll_to_instant("history-record-list", 0., 0.);
    tx.scroll_to_instant("history-inspector", 0., 0.);
}

pub(super) fn reveal_detail(tx: &mut rune::Tx) {
    tx.instant();
    tx.scroll_to_instant("history-inspector", 0., 0.);
    tx.scroll_to_instant("history-page", 0., 0.);
}

fn session_row(p: Palette, r: &HistoryRow<'_>) -> El {
    let s = r.summary;
    let grade = crate::intelligence::session_grade(s);
    let thermal = crate::intelligence::thermal_grade(s.scoring_version, s.measurement);
    let g = grade_color(p, &grade);
    let kind = read_views::kind_label(s);
    let score = if let Some(t) = thermal {
        format!("{:.1} · Thermal · {}°F · +{} XP", t.total, scalar(s.target_temp_f, 0), crate::intelligence::display_xp(s))
    } else if s.scoring_version >= 3 {
        format!("{} · No grade · +{} XP", crate::intelligence::short_tracking(s.measurement.filter(|_|s.scoring_version==3)), crate::intelligence::display_xp(s))
    } else {
        format!("{} · Legacy · {}°F · +{} XP", scalar(s.total, 1), scalar(s.target_temp_f, 0), s.xp)
    };
    // A single readable list row, not three independently styled cards.
    // Put status and score on wrapping lines so they never steal title width.
    let labels = crate::intelligence::session_labels(s);
    let mut tags = row().w_full().min_w(0.).gap(4.).flex_wrap();
    for tag in labels.iter().take(2) {
        tags = tags.child(label(tag.as_str(), 11., 500., MUTED).wrap());
    }
    if labels.len() > 2 {
        tags = tags.child(mono(format!("+{}", labels.len() - 2), 11., MUTED));
    }
    let mut summary = col().grow(1.).min_w(0.).gap(3.)
        .child(label(&s.title, 14., 600., TEXT).w_full().min_w(0.).wrap_anywhere())
        .child(label(format!("{} · {} · {}", r.date_label, r.duration_label, kind), 12., 400., MUTED).w_full().min_w(0.).wrap_anywhere())
        .child(label(score.as_str(), 12., 500., TEXT).w_full().min_w(0.).wrap_anywhere());
    if !labels.is_empty() { summary = summary.child(tags); }
    row()
        .key(format!("history-row-{}", s.id))
        .role("button")
        .label(format!("{}; {}; {}", s.title, grade, score))
        .checked(r.selected)
        .focusable(true)
        .with_feedback(p.primary, true)
        .on_press({
            let id = s.id.clone();
            move |state: &mut crate::State, tx: &mut rune::Tx| {
                state.select_history_record(&id);
                reveal_detail(tx);
            }
        })
        .w_full().min_w(0.).min_h(70.).radius(8.).padding(10.).gap(10.).center_y()
        .fill(ca(0xffffff, if r.selected { 0.11 } else { 0.025 }))
        .child(el().w(3.).h(34.).radius(1.5).fill(ca(p.primary, if r.selected { 1. } else { 0. })))
        .child(el().size(38.,38.).radius(9.).center().fill(ca(g,0.12)).child(mono(&grade,16.,g)))
        .child(summary)
        .child(label("›", 20., 500., if r.selected { TEXT } else { MUTED }))
}

fn metric(name: &str, v: impl Into<String>) -> El {
    col().grow(1.).min_w(106.).min_h(55.).radius(8.).padding(10.).gap(4.)
        .fill(ca(0xffffff,0.025))
        .child(label(name,11.,500.,MUTED).w_full().wrap())
        .child(mono(v,16.,TEXT).w_full().wrap())
}
fn detail_header(p: Palette, s: &SessionSummary) -> El {
    let grade = crate::intelligence::session_grade(s);
    let thermal = crate::intelligence::thermal_grade(s.scoring_version,s.measurement);
    let g = grade_color(p,&grade);
    let labels = crate::intelligence::session_labels(s);
    let mut tags = row().w_full().min_w(0.).gap(5.).flex_wrap();
    for tag in &labels {
        tags = tags.child(label(tag.as_str(), 11.,500.,MUTED).wrap());
    }
    let (score, note) = if let Some(t)=thermal {
        (format!("{:.1} / 100",t.total), format!("+{} XP · Device thermal control", crate::intelligence::display_xp(s)))
    } else if s.scoring_version >= 3 {
        (crate::intelligence::short_tracking(s.measurement.filter(|_|s.scoring_version==3)), format!("+{} XP · Target tracking · No grade", crate::intelligence::display_xp(s)))
    } else {
        (format!("{} / 100", scalar(s.total,1)), format!("Legacy +{} XP",s.xp))
    };
    let mut body = col().w_full().min_w(0.).gap(8.)
        .child(label(&s.title,22.,650.,TEXT).w_full().min_w(0.).wrap_anywhere())
        .child(label(format!("{} · {} · {}",read_views::date_label(&s.started_at),s.device_name,read_views::kind_label(s)),
            12.,400.,MUTED).w_full().min_w(0.).wrap_anywhere());
    if !labels.is_empty() { body=body.child(tags); }
    body.child(row().w_full().min_w(0.).gap(12.).center_y()
        .child(el().size(48.,48.).radius(10.).center().fill(ca(g,0.12)).child(mono(&grade,22.,g)))
        .child(col().grow(1.).min_w(0.).gap(3.)
            .child(mono(score,19.,TEXT).w_full().wrap())
            .child(label(note,12.,400.,MUTED).w_full().wrap())))
}

fn score_bar(name: &str, raw: f64, max: f64, weight: f64, accent: u32) -> El {
    let valid = raw.is_finite() && max > 0.;
    let t = if valid {
        (raw / max).clamp(0., 1.) as f32
    } else {
        0.
    };
    let mut track = row().w_full().h(4.0).radius(2.).fill(ca(0xffffff, 0.10));
    if t > 0. {
        track = track.child(el().grow(t).h_full().radius(2.5).fill(c(accent)));
    }
    if t < 1. {
        track = track.child(el().grow(1. - t));
    }
    col()
        .w_full()
        .gap(4.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(label(name, 12.0, 500.0, MUTED).grow(1.).min_w(0.).wrap())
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
// Keep these definitions aligned with the core measurements, not the grade:
// target tracking includes all valid samples; only the separate grade is post-warm-up.
fn measurement_description(name: &str) -> &'static str {
    match name {
        "Target tracking" => "Readings within ±10°F of the target.",
        "Telemetry coverage" => "Recorded portion of the measured window, excluding gaps.",
        "Temperature spread" => "How much the gap from the target varied.",
        "Mean target error" => "Average distance from the target temperature.",
        "Observed time / plan" => "Device timer compared with requested duration.",
        "Peak overshoot" => "Farthest above the target temperature.",
        "Observed average" => "Average of recorded chamber temperatures.",
        "Valid samples" => "Number of usable temperature readings.",
        "Device thermal grade" => "Letter grade for device temperature control.",
        "Device thermal score" => "Temperature tracking score after warm-up.",
        _ => "",
    }
}

pub(crate) fn measured_details(_p: Palette, quality: Option<&dewpoint_core::scoring::MeasuredSessionQuality>) -> El {
    let mut body=col().w_full().min_w(0.).gap(4.)
        .child(label("Measured telemetry",16.,600.,TEXT));
    let Some(quality)=quality else {
        return body.child(label("Measured telemetry unavailable.",12.,400.,DIM).w_full().wrap());
    };
    for (name,value) in crate::intelligence::measurement_lines(quality) {
        body=body.child(col().w_full().min_w(0.).gap(4.)
            .child(row().w_full().min_w(0.).gap(10.).center_y()
                .child(col().grow(1.).min_w(0.).gap(2.)
                    .child(label(name,12.,550.,TEXT).w_full().min_w(0.).wrap())
                    .child(label(measurement_description(name),11.,400.,DIM).w_full().min_w(0.).wrap()))
                .child(mono(value,13.,TEXT)))
            .child(el().w_full().h(1.).fill(ca(0xffffff,0.07))));
    }
    body
}
pub(crate) fn score_details(p: Palette, sc: &ScoreBreakdown) -> El {
    if sc.scoring_version >= 3 { return measured_details(p,sc.measurement.as_ref().filter(|_|sc.scoring_version == 3)); }
    let v2 = sc.scoring_version == 2;
    let labels: Vec<(&str, f64, f64, u32)> = if v2 {
        vec![
            ("Consistency", sc.consistency, 45., p.primary),
            ("Temp deficit", sc.pull, 25., p.secondary),
            ("Stability", sc.stability, 5., 0x7ddf9f),
            ("Range points", sc.extraction, 10., 0xff8dc7),
            ("Elapsed points", sc.completion, 10., p.iris),
            ("Smoothness", sc.smoothness, 5., 0xffd36e),
        ]
    } else {
        vec![
            ("Stability", sc.stability, 30., p.secondary),
            ("Target tracking", sc.precision, 30., p.primary),
            ("Range points", sc.extraction, 15., 0xff8dc7),
            ("Elapsed points", sc.completion, 15., p.iris),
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
                "Legacy consistency uses inferred thermal events"
            } else {
                "Thermal consistency • no event estimate"
            },
            11.0,
            400.0,
            MUTED,
        ));
    } else if let Some(d) = sc.draw_estimate {
        list = list.child(score_bar(
            "Thermal event consistency (est.)",
            d.consistency_pct,
            100.,
            0.4,
            p.secondary,
        ));
    } else {
        list = list.child(label(
            "Thermal event estimate unavailable",
            11.0,
            400.0,
            MUTED,
        ));
    }
    let m = sc.metrics;
    let signal_line = if v2 {
        format!(
            "{}°F temp deficit • {}°F spread",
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
        if v2 { "Legacy consistency uses inferred thermal events" } else { "Legacy event estimate used in score" }
    } else {
        "Event estimate unavailable"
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
        .child(label(crate::intelligence::display_score_summary(sc), 12.0, 400.0, MUTED))
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .flex_wrap()
                .child(metric("AVG TEMP", format!("{}°F", scalar(m.avg_temp_f, 0))))
                .child(metric(
                    "430–590°F RANGE",
                    if m.samples >= 2 && m.duration_s > 0. && m.extraction_pct.is_finite() { format!("{}% (est.)", scalar(m.extraction_pct, 0)) } else { "Unavailable".into() },
                ))
                .child(metric("DURATION", read_views::duration_label(m.duration_s)))
                .child(metric("SAMPLES", m.samples.to_string())),
        )
}
fn detail(p: Palette, model: &HistoryView<'_>, x: &crate::experience::Experience, stacked: bool) -> El {
    let mut d = panel(p).key("history-inspector").padding(20.).radius(12.).gap(14.).min_w(0.);
    d = if stacked { d.w_full() } else { d.grow(1.25) };
    match &model.detail {
        SelectedDetail::NoSelection => {
            d.child(label("Session detail", 18.0, 600.0, TEXT))
                .child(label(
                    "Select a session.",
                    13.0,
                    400.0,
                    MUTED,
                ).w_full().wrap())
        }
        SelectedDetail::SummaryOnly(s) => d
            .child(detail_header(p, s).key("history-detail-title"))
            .child(label(
                "Summary only",
                13.0,
                500.0,
                DIM,
            ))
            .child(label(
                "Trace and score details unavailable.",
                12.0,
                400.0,
                MUTED,
            )),
        SelectedDetail::Complete {
            summary,
            record,
            trace: _, score,
        } => {
            d = d
                .child(detail_header(p, summary).key("history-detail-title"))
                .child(row().w_full().child(crate::experience::chip(p,"Make session card").key("history-make-card")
                    .on_press(|s:&mut crate::State,tx:&mut rune::Tx|{
                        s.page(6);
                        s.experience.search=None;
                        crate::settings_nav::open(s,Some(1),tx);
                    })))
                .child(crate::session_replay::view(p, x, record, grade_color(p, &crate::intelligence::session_grade(summary))));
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
    if model.counts.all == 0 {
        let w = width.min(940.);
        let deck = el().key("history-open-deck").role("button").label("Go to Control Deck")
            .focusable(true).h(36.).px(16.).radius(18.).center().fill(p.inset_surface())
            .with_feedback(p.primary, true).on_press(|state: &mut crate::State| state.page(0))
            .child(label("Control Deck",13.,600.,p.primary));
        return col().key("history-page").grow(1.).w_full().scroll(ScrollSpec::default()).py(4.)
            .child(row().w_full().justify_center().child(col().w(w).gap(12.)
                .child(row().w_full().gap(8.).flex_wrap().center_y().justify_between()
                    .child(label("No saved sessions",16.,600.,TEXT))
                    .child(deck))
                .child(super::first_look::sample(p, &x.sample, w, w < 750.))));
    }
    let stacked = width < 760.;
    let inspecting = stacked && model.selected_explicitly;
    let s = model.stats;
    let f = model.filter;
    let mut devices = std::collections::BTreeSet::new();
    for r in rows {
        devices.insert(device_label(r));
    }
    let devices = devices.into_iter().collect::<Vec<_>>();
    let device = model.device_filter.as_deref().unwrap_or("");
    let device_count = devices.len();
    let visible = &model.rows;
    // Only the explicitly selected record can be deleted. A filtered fallback
    // summary must never turn a stale hidden selection into a delete action.
    let selected_id = model.selected_id.map(str::to_owned);
    let delete_selected = can_delete && model.selected_explicitly
        && matches!(&model.detail, SelectedDetail::Complete { .. });
    let visible_sessions = rows
        .iter()
        .filter(|r| device.is_empty() || device_label(r) == device)
        .cloned()
        .collect::<Vec<_>>();
    let mut page = col()
        .key("history-page")
        .child(col().w_full().min_w(0.).gap(4.)
            .child(label(crate::experience::recap(&visible_sessions,chrono::Utc::now()),12.,400.,MUTED).w_full().wrap()))
        .grow(1.0)
        .w_full()
        .gap(12.0)
        .min_h(0.)
        .py(4.0)
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .flex_wrap()
                .center_y()
                .child(if inspecting {
                    crate::experience::chip(p, "Back to sessions").key("history-back-to-list")
                        .on_press(|s: &mut crate::State, tx: &mut rune::Tx| {
                            s.selected_session = None;
                            s.selected_session_detail = None;
                            tx.scroll_to_instant("history-page", 0., 0.);
                            tx.instant();
                        })
                } else {
                    pill(if owned_storage {"Saved sessions"} else {"Read-only session history"}, p.secondary)
                })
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
                                .fill(p.inset_surface())
                                .border(1.0, ca(p.pearl(), 0.12))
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
                                .fill(p.inset_surface())
                                .border(1.0, ca(p.pearl(), 0.12))
                                .role("button")
                                .disabled(!delete_selected)
                                .focusable(delete_selected)
                                .with_feedback(0xff6b7d, delete_selected)
                                .on_press(move |s: &mut crate::State| {
                                    if selected_id.as_deref().is_some_and(|id| s.selected_session.as_deref() == Some(id)) {
                                        s.request_history_confirmation(false);
                                    }
                                })
                                .child(label("Delete selected", 11.5, 600., MUTED)),
                        )
                        .child(
                            crate::experience::chip(p,if x.history_totals {"Hide totals"} else {"All-time totals"})
                                .key("history-totals").h(32.).checked(x.history_totals && !inspecting).disabled(inspecting)
                                .on_press(|s:&mut crate::State|s.experience.history_totals=!s.experience.history_totals)
                        ),
                ),
        );
    if stacked { page = page.scroll(ScrollSpec::default()); }
    if x.history_totals && !inspecting {
        page=page.child(row()
                .gap(10.)
                .w_full()
                .min_w(0.)
                .flex_wrap()
                .child(stat(
                    "Total Sessions",
                    s.total_sessions.to_string(),
                    "\u{E624}",
                    p.secondary,
                ))
                .child(stat(
                    "Best legacy score",
                    if s.best_grade.is_empty() {
                        "—".into()
                    } else {
                        format!("{} • {}", scalar(s.best_score, 1), s.best_grade)
                    },
                    "\u{E67E}",
                    0xffd36e,
                ))
                .child(stat(
                    "Avg. legacy score",
                    scalar(s.avg_score, 1),
                    "\u{E47C}",
                    p.secondary,
                ))
                .child(stat(
                    "Session time",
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
        );
    }
    page=page.child(
            row()
                .key("history-filter-bar")
                .w_full().min_w(0.).flex_wrap()
                .gap(8.0)
                .center_y()
                .child(row().min_w(0.).gap(2.).padding(3.).radius(11.).fill(ca(0xffffff,0.045)).flex_wrap()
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
                )))
                .child(el().grow(1.0).min_w(0.0))
                .child(el().key("history-device-filter").role("button").label("Filter history by device").focusable(true).min_h(30.).max_w(width.max(1.)).min_w(0.).padding(8.).center().radius(8.).fill(ca(0xffffff,0.045)).border(1.,ca(0xffffff,0.08)).with_feedback(p.primary,true).on_press(move |s:&mut crate::State,tx:&mut rune::Tx|{
                    reset_scroll(tx);
                    let current=s.experience.profile()["history_device"].as_str().unwrap_or("").to_string();
                    let snap=s.bridge.snapshot();
                    let mut names=std::collections::BTreeSet::new();
                    for r in &snap.sessions { names.insert(device_label(r)); }
                    let names=names.into_iter().collect::<Vec<_>>();
                    let pos=names.iter().position(|d|d==&current).map_or(0,|i|i+1);
                    let next=if pos>=names.len(){String::new()}else{names[pos].clone()};
                    s.experience.set("history_device",serde_json::json!(next),s.live_launch);
                    s.selected_session=None; s.selected_session_detail=None;
                }).child(label(if device.is_empty(){format!("Device · All ({})",device_count)}else{format!("Device · {device} · {} shown",visible.len())},12.,500.,TEXT).min_w(0.).wrap_anywhere())),
        );
    if model.empty {
        return page.child(panel(p).padding(20.).gap(12.)
            .child(label("No sessions match this filter",15.,600.,TEXT))
            .child(crate::experience::chip(p, if device.is_empty() { "Show all sessions" } else { "All session types" }).key("history-reset-kind")
                .on_press(|s:&mut crate::State|s.history_filter=SessionFilter::All)));
    }
    let mut list = col().key("history-record-list").gap(4.0).min_w(0.0)
        .child(label("Recorded sessions",14.,600.,TEXT).w_full().min_w(0.).wrap());
    for r in visible {
        list = list.child(session_row(p, r));
    }
    if model.truncated {
        list = list.child(label("Showing first 80 matching records", 11.0, 400.0, DIM).min_w(0.0).wrap_anywhere());
    }
    let detail = detail(p, model, x, stacked);
    if !stacked { list = list.min_h(0.).scroll(ScrollSpec::default()); }
    if inspecting {
        page = page.child(detail);
    } else if stacked {
        page = page.child(list.w_full());

    } else {
        let ratio = [1., 1.6, 0.75][p.arrangement.min(2)];
        page = page.child(row().w_full().min_w(0.).min_h(0.).grow(1.).flex_basis(0.).gap(12.)
            .child(list.grow(ratio).flex_basis(0.).h_full())
            .child(detail.flex_basis(0.).min_h(0.).h_full().scroll(ScrollSpec::default())));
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
            crate::intelligence::fixture(&mut state,crate::intelligence::Tab::Recent);
            let mut rt = Runtime::new(state, crate::view, size, Env::new(true, scale));
            rt.frame(0.0);
            let els = rt.elements();
            let context = format!("{size:?} scale {scale}");
            let page = find_rect(&els, "history-page");
            let export = find_rect(&els, "history-export");
            let delete = find_rect(&els, "history-delete-selected");
            let totals = find_rect(&els, "history-totals");
            for (name, r) in [
                ("export", export),
                ("delete", delete),
                ("totals", totals),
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
                delete[0] + delete[2] + 6.0 <= totals[0],
                "delete/totals spacing at {context}: {delete:?} {totals:?}"
            );
            assert!(
                (export[1] + export[3] / 2.0 - delete[1] - delete[3] / 2.0).abs() <= 1.5
                    && (totals[1] + totals[3] / 2.0 - delete[1] - delete[3] / 2.0).abs() <= 1.5,
                "action centers align at {context}: {export:?} {delete:?} {totals:?}"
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
        crate::intelligence::fixture(&mut state,crate::intelligence::Tab::Recent);
        let mut rt = Runtime::new(state, narrow_view, (360.0, 500.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let els = rt.elements();
        let export = find_rect(&els, "history-export");
        let delete = find_rect(&els, "history-delete-selected");
        let totals = find_rect(&els, "history-totals");
        // HIG-style filter group and record list remain inside a narrow column;
        // the inspector replaces the list only after an explicit selection (below).
        for key in ["history-filter-all", "history-filter-profile", "history-filter-curve",
            "history-device-filter", "history-record-list"] {
            let rect = find_rect(&els,key);
            assert!(rect[0]>=-1. && rect[0]+rect[2]<=361., "{key} overflows: {rect:?}");
        }
        for row in els.iter().filter(|e| e.key.as_deref().is_some_and(|k|k.starts_with("history-row-"))) {
            assert!(row.rect[0]>=-1. && row.rect[0]+row.rect[2]<=361. && row.rect[3]>=70.,
                "narrow list row must remain legible: {:?}",row.rect);
        }
        assert_eq!(rt.state.bridge.pending_count(),0);
        let pill = els
            .iter()
            .find(|e| !e.exiting && e.text.as_deref() == Some("Read-only session history"))
            .expect("history pill")
            .rect;
        for (name, r) in [
            ("export", export),
            ("delete", delete),
            ("totals", totals),
        ] {
            assert!(
                r[0] >= 0.0 && r[0] + r[2] <= 361.0,
                "narrow {name} overflows: {r:?}"
            );
        }
        assert!(
            export[0] + export[2] + 6.0 <= delete[0]
                && delete[0] + delete[2] + 6.0 <= totals[0],
            "narrow actions keep spacing: {export:?} {delete:?} {totals:?}"
        );
        assert!(
            export[1] >= pill[1] + pill[3] - 1.0,
            "narrow actions wrap below the status pill: pill {pill:?} export {export:?}"
        );
        // Explicitly selecting a record swaps the narrow column to its inspector,
        // which must stay inside the same bounds.
        rt.update(|s, _| {
            s.selected_session = s.bridge.snapshot().sessions.first().map(|r| r.id.clone());
            s.selected_session_detail = None;
        });
        rt.frame(0.0);
        let els = rt.elements();
        let inspector = find_rect(&els, "history-inspector");
        assert!(inspector[0] >= -1. && inspector[0] + inspector[2] <= 361., "narrow inspector overflows: {inspector:?}");
    }
}
