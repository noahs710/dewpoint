use super::*;
use std::io::Write;

fn valid(r: &SessionRecord) -> bool {
    session_replay::trace_duration(&r.trace).is_some()
}
pub(super) fn duration(pins: &[SessionRecord]) -> f64 {
    pins.iter()
        .filter_map(|r| session_replay::trace_duration(&r.trace))
        .fold(0., f64::max)
}
fn color(p: Palette, i: usize) -> u32 {
    [p.secondary, p.primary, 0xffb86d, 0xff91cf][i % 4]
}
fn chart(p: Palette, lab: &Lab, only: Option<usize>, end: f64) -> El {
    let mut shape = Shape::new();
    let w = if only.is_some() { 380. } else { 780. };
    let h = 168.;
    let x = |t: f64| (t / end) as f32 * w;
    let y = |v: f64| h * (1. - (v / 650.).clamp(0., 1.) as f32);
    for v in [100., 200., 300., 400., 500., 600.] {
        shape = shape.stroke(vec![[0., y(v)], [w, y(v)]], 0.8, ca(0xffffff, 0.1));
    }
    for (i, r) in lab.pins.iter().enumerate() {
        if only.is_some_and(|j| j != i) || !valid(r) {
            continue;
        }
        for range in session_replay::visible_trace_runs(&r.trace, 0., end) {
            let points: Vec<_> = r.trace[range].iter()
                .map(|v| [x(v.t), y(v.actual_f)]).collect();
            if points.len() > 1 {
                shape = shape.stroke(points, 2.4, c(color(p, i)));
            } else if let Some(point) = points.first() {
                shape = shape.fill_path(&rune::Path::new().polygon(session_replay::disc(*point, 2.)), c(color(p, i)));
            }
        }
    }
    let pos = x(lab.time.min(end));
    shape = shape.stroke(vec![[pos, 0.], [pos, h]], 1.5, ca(TEXT, 0.9));
    let key = only.map_or("lab-overlay".into(), |i| format!("lab-chart-{i}"));
    col()
        .key(format!("chart-area-{key}"))
        .w_full()
        .gap(4.)
        .child(
            row()
                .gap(6.)
                .w_full()
                .child(
                    col()
                        .h(h)
                        .justify_between()
                        .child(mono("650°F", 10., DIM))
                        .child(mono("325", 10., DIM))
                        .child(mono("0", 10., DIM)),
                )
                .child(
                    el().key(key)
                        .grow(1.)
                        .min_w(0.)
                        .h(h)
                        .shape(shape.view_box(w, h))
                        .fill(ca(0xffffff,0.025))
                        .radius(8.)
                        .role("slider")
                        .label("Drag to scrub all traces")
                        .no_window_drag()
                        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                            if d.cancelled() || !d.x.is_finite() || d.w <= 0. {
                                return;
                            }
                            let lab = &mut s.experience.lab;
                            lab.time = (d.x / d.w).clamp(0., 1.) as f64 * end;
                            lab.last = Some(Instant::now());
                            tx.instant();
                        }),
                ),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .child(mono("0 s", 10., DIM))
                .child(mono(format!("{:.1} s", end / 2.), 10., DIM))
                .child(mono(format!("{end:.1} s"), 10., DIM)),
        )
}
fn reading(r: &SessionRecord, t: f64) -> String {
    if !valid(r) {
        return "No reading".into();
    }
    let Some(v) = session_replay::sample_index_at(&r.trace, t).and_then(|i| r.trace.get(i)) else {
        return "No reading".into();
    };
    format!("{:.0}°F at {:.2}s", v.actual_f, v.t)
}

#[cfg(test)]
mod gap_reading_tests {
    use super::*;
    use dewpoint_core::scoring::TracePoint;

    #[test]
    fn comparison_does_not_present_reading_inside_any_missing_interval() {
        let mut r = SessionRecord::new("gap-record", "2026-12-05T12:00:00Z", "");
        r.trace = [1., 2., 5., 6.].into_iter()
            .map(|t| TracePoint { t, actual_f: 470., target_f: 470. }).collect();
        assert_eq!(reading(&r, 0.99), "No reading");
        assert_eq!(reading(&r, 2.01), "No reading");
        assert_eq!(reading(&r, 4.99), "No reading");
        assert_eq!(reading(&r, 6.01), "No reading");
        assert_eq!(reading(&r, 2.), "470°F at 2.00s");
        assert_eq!(reading(&r, 5.), "470°F at 5.00s");
        assert_eq!(reading(&r, 5.8), "470°F at 6.00s");
    }

    fn isolated_record(times: &[f64]) -> SessionRecord {
        let mut r = SessionRecord::new("private-record", "2026-12-05T12:00:00Z", "");
        r.trace = times.iter().map(|&t| TracePoint { t, actual_f: 470., target_f: 470. }).collect();
        r
    }

    #[test]
    fn all_gap_export_preserves_observations_without_fake_line_or_identifiers() {
        let r = isolated_record(&[1., 4., 7.]);
        assert!(valid(&r));
        let svg = replay_svg(&r).unwrap();
        assert_eq!(svg.matches("<circle ").count(), 3);
        assert!(!svg.contains(r#"stroke-width="3""#));
        assert!(!svg.contains("private-record"));
        assert!(!svg.contains("2026-12-05"));
        assert!(svg.contains(r#"clip-path="url(#wipe)""#));
    }

    #[test]
    fn mixed_export_draws_only_contiguous_paths_and_keeps_singleton() {
        let r = isolated_record(&[1., 2., 5., 8., 9.]);
        let svg = replay_svg(&r).unwrap();
        assert_eq!(svg.matches("<circle ").count(), 1);
        let path = svg.split(r#"<path d=""#).nth(2).unwrap().split('"').next().unwrap();
        assert_eq!(path.matches('M').count(), 2);
        assert_eq!(path.matches('L').count(), 2);
    }

    #[test]
    fn thermal_difference_requires_two_comparable_v3_grades() {
        use dewpoint_core::scoring::{MeasuredSessionQuality,ScoreBreakdown,ThermalGrade,ThermalLetterGrade};
        let mut a=isolated_record(&[1.,2.,3.]);
        let mut b=a.clone();
        a.score=Some(ScoreBreakdown{scoring_version:3,measurement:Some(MeasuredSessionQuality {
            thermal_grade:Some(ThermalGrade{total:85.,grade:ThermalLetterGrade::A}),..Default::default()}),..Default::default()});
        b.score=Some(ScoreBreakdown{scoring_version:3,measurement:Some(MeasuredSessionQuality {
            thermal_grade:Some(ThermalGrade{total:95.,grade:ThermalLetterGrade::S}),..Default::default()}),..Default::default()});
        assert!(difference(&a,&b).contains("Device thermal control +10.0"));
        b.score.as_mut().unwrap().measurement.as_mut().unwrap().thermal_grade=None;
        assert!(difference(&a,&b).contains("grade unavailable"));
        b.score.as_mut().unwrap().scoring_version=2;
        assert!(difference(&a,&b).contains("not comparable"));
    }

    #[test]
    fn duplicate_timestamps_have_same_rejection_in_all_replay_surfaces() {
        let r = isolated_record(&[1., 2., 2., 5.]);
        assert!(!valid(&r));
        assert!(session_replay::analyze(&r).is_none());
        assert_eq!(duration(std::slice::from_ref(&r)), 0.);
        assert_eq!(reading(&r, 2.), "No reading");
        assert!(replay_svg(&r).is_none());
    }
}

fn difference(a: &SessionRecord, b: &SessionRecord) -> String {
    let (Some(a), Some(b)) = (&a.score, &b.score) else {
        return "Both records need saved scores for a breakdown.".into();
    };
    if a.scoring_version >= 3 || b.scoring_version >= 3 {
        if let (Some(a),Some(b)) = (thermal_grade(a.scoring_version,a.measurement), thermal_grade(b.scoring_version,b.measurement)) {
            return format!("Device thermal control {:+.1} points (target tracking, not material or user quality).",b.total-a.total);
        }
        if a.scoring_version >= 3 && b.scoring_version >= 3 {
            return "Device thermal grade unavailable for one or both records; compare recorded telemetry instead.".into();
        }
        return "Measured telemetry and historical point scores are not comparable ratings.".into();
    }
    if a.scoring_version != b.scoring_version || a.scoring_version != 2 {
        return "Different or legacy scoring rules. Stored totals are shown without attributing component differences.".into();
    }
    if a.metrics.samples < 2 || b.metrics.samples < 2 {
        return "Insufficient scored samples to explain this difference.".into();
    }
    let mut parts = [
        ("consistency", b.consistency - a.consistency),
        ("temp deficit", b.pull - a.pull),
        ("elapsed points", b.completion - a.completion),
        ("range points", b.extraction - a.extraction),
        ("stability", b.stability - a.stability),
        ("smoothness", b.smoothness - a.smoothness),
    ];
    parts.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    let causes = parts
        .iter()
        .filter(|(_, v)| v.abs() >= 0.05)
        .take(3)
        .map(|(name, v)| format!("{name} {v:+.1}"))
        .collect::<Vec<_>>();
    let delta = b.total - a.total;
    if causes.is_empty() {
        return format!("{delta:+.1} points · No component change at displayed precision.");
    }
    format!(
        "{delta:+.1} points · Largest differences in {}",
        causes.join(", ")
    )
}

fn metrics(p: Palette, i: usize, r: &SessionRecord, lab: &Lab) -> El {
    let tint = color(p, i);
    let id = r.id.clone();
    let gaps = r
        .trace
        .windows(2)
        .filter(|w| w[1].t - w[0].t > session_replay::GAP_S)
        .count();
    let quality = if !valid(r) {
        "No usable trace".into()
    } else {
        format!("{} samples · {gaps} gaps", r.trace.len())
    };
    let kind = if r.curve_id.is_some() || r.kind == dewpoint_core::scoring::SessionKind::Curve {
        "Curve"
    } else {
        "Profile"
    };
    let mut body = col()
        .w_full()
        .gap(9.)
        .padding(12.)
        .radius(8.)
        .fill(ca(0xffffff,0.035))
        .child(
            row()
                .w_full()
                .center_y().min_w(0.).flex_wrap()
                .gap(8.)
                .child(
                    label(
                        format!("{}   {}", i + 1, r.display_title()),
                        14.,
                        600.,
                        TEXT,
                    )
                    .grow(1.)
                    .min_w(0.)
                    .wrap_anywhere(),
                )
                .child(mono(reading(r, lab.time), 11., tint))
                .child(
                    chip(p, "Remove")
                        .key(format!("unpin-{i}"))
                        .on_press(move |s: &mut State| pin(s, &id)),
                ),
        )
        .child(text(format!(
            "{kind} · {:?} · {} · {quality}",
            r.family,
            r.chamber.map_or("Chamber unknown", |v| v.label())
        )));
    if let Some(sc) = &r.score {
        if sc.scoring_version>=3 {
            body=body.child(text(crate::intelligence::version(sc.scoring_version)));
            if let Some(q)=sc.measurement.as_ref().filter(|_|sc.scoring_version==3) {
                for (name,value) in crate::intelligence::measurement_lines(q) { body=body.child(text(format!("{name}: {value}"))); }
            }
        } else {
        body = body.child(text(format!(
            "Saved score  {:.1} · {} · v{}{}",
            sc.total,
            sc.grade,
            sc.scoring_version,
            if sc.metrics.samples >= 2 && sc.metrics.planned_duration_s > 0.5 && sc.metrics.completion_pct.is_finite() {
                format!(" · {:.0}% plan elapsed (legacy est.)", sc.metrics.completion_pct)
            } else {
                String::new()
            }
        )));
        if sc.metrics.samples >= 2 && valid(r) {
            for (name, val) in [
                ("Stability spread", sc.metrics.stability_f),
                ("Overshoot", sc.metrics.overshoot_f),
            ] {
                if !val.is_finite() || val < 0. {
                    continue;
                }
                let v = (val / 50.).clamp(0., 1.) as f32;
                body = body.child(
                    row()
                        .w_full()
                        .gap(6.)
                        .center_y()
                        .child(label(name, 11., 500., MUTED).w(105.))
                        .child(
                            row()
                                .grow(1.)
                                .min_w(0.)
                                .h(5.)
                                .radius(3.)
                                .fill(ca(TEXT, 0.1))
                                .child(el().grow(v).h(5.).radius(3.).fill(c(tint)))
                                .child(el().grow(1. - v)),
                        )
                        .child(mono(format!("{val:.1}°F"), 11., TEXT).w(60.)),
                );
            }
        }
        }
    } else {
        body = body.child(text("No score saved."));
    }
    if i > 0 {
        body = body.child(text(format!("vs 1   {}", difference(&lab.pins[0], r))));
    }
    body
}

fn groups(p: Palette, s: &State) -> El {
    let x = &s.experience;
    let mut bar = line()
        .child(label("Saved comparisons", 12., 600., MUTED))
        .child(
            chip(p, "Save group")
                .key("lab-save")
                .disabled(!s.can_curve_persist() || x.lab.pins.len() < 2)
                .on_press(|s: &mut State| {
                    if !s.can_curve_persist() || s.experience.lab.pins.len() < 2 {
                        return;
                    }
                    let x = &mut s.experience;
                    let ids = json!(x.lab.pins.iter().map(|r| &r.id).collect::<Vec<_>>());
                    let mut groups = x.prefs["comparisons"]["groups"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    groups.retain(|v| *v != ids);
                    if groups.len() >= 12 {
                        x.lab.notice = "Remove a saved group before adding another.".into();
                        return;
                    }
                    groups.insert(0, ids);
                    x.prefs["comparisons"]["groups"] = json!(groups);
                    x.lab.notice = if s.live_launch {
                        match x.persist() {
                            Ok(()) => "Comparison saved locally.".into(),
                            Err(e) => e,
                        }
                    } else {
                        "Group saved in memory.".into()
                    };
                }),
        );
    for (i, group) in x.prefs["comparisons"]["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .take(12)
        .enumerate()
    {
        let ids: Vec<_> = group
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .take(4)
            .collect();
        let names = ids
            .iter()
            .filter_map(|id| x.lab.library.iter().find(|e| &e.row().id == id))
            .map(|e| e.row().title.chars().take(12).collect::<String>())
            .collect::<Vec<_>>()
            .join(" + ");
        let count = ids.len();
        bar = bar.child(
            row()
                .gap(3.)
                .child(
                    chip(
                        p,
                        format!(
                            "{} · {}",
                            i + 1,
                            if names.is_empty() {
                                "Unavailable"
                            } else {
                                &names
                            }
                        ),
                    )
                    .key(format!("lab-group-{i}"))
                    .on_press(move |s: &mut State| {
                        let pins: Vec<_> = ids
                            .iter()
                            .filter_map(|id| s.bridge.owned_session_detail(id))
                            .collect();
                        let lab = &mut s.experience.lab;
                        if pins.len() != count || count < 2 {
                            lab.notice =
                                "A saved record is missing. Current selection kept.".into();
                            return;
                        }
                        lab.pins = pins;
                        lab.time = 0.;
                        lab.playing = false;
                        lab.notice.clear();
                    }),
                )
                .child(
                    chip(p, "×")
                        .label("Forget group")
                        .disabled(!s.can_curve_persist())
                        .on_press(move |s: &mut State| {
                            if !s.can_curve_persist() {
                                return;
                            }
                            let x = &mut s.experience;
                            if let Some(v) = x.prefs["comparisons"]["groups"]
                                .as_array_mut()
                                .filter(|v| v.len() > i)
                            {
                                v.remove(i);
                                x.lab.notice = if s.live_launch {
                                    x.persist().err().unwrap_or_default()
                                } else {
                                    String::new()
                                };
                            }
                        }),
                ),
        );
    }
    bar
}
pub(super) fn compare(p: Palette, s: &State, width: f32) -> El {
    let lab = &s.experience.lab;
    let end = duration(&lab.pins);
    let mut body = card(p).key("compare-sessions").child(
        line()
            .child(label("Compare sessions", 20., 650., TEXT))
            .child(mono(format!("{} / 4 sessions", lab.pins.len()), 11., DIM))
            .child(el().grow(1.))
            .child(
                chip(p, "Choose sessions")
                    .on_press(|s: &mut State, tx: &mut Tx| route(s, Tab::Library, tx)),
            ),
    );
    if lab.pins.is_empty() {
        return body.child(text("Choose two to four sessions in Library to compare their recorded traces and saved scores.")).child(groups(p,s));
    }
    if end > 0. {
        let actions = line()
            .child(
                chip(p, if lab.playing { "Pause" } else { "Play" })
                    .key("lab-play")
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        let lab = &mut s.experience.lab;
                        if lab.time >= end {
                            lab.time = 0.;
                        }
                        lab.playing = !lab.playing;
                        lab.last = Some(Instant::now());
                        tx.wake_after(Duration::from_millis(16));
                    }),
            )
            .child(mono(format!("{:.1} / {end:.1} s", lab.time), 12., TEXT))
            .child(
                option(p, "Overlay", !lab.split)
                    .key("lab-merge")
                    .on_press(|s: &mut State| s.experience.lab.split = false),
            )
            .child(
                option(p, "Side by side", lab.split)
                    .key("lab-split")
                    .on_press(|s: &mut State| s.experience.lab.split = true),
            )
            .child(label("Drag a chart to scrub", 12., 400., MUTED));
        let mut legend = row().w_full().min_w(0.).gap(10.).flex_wrap();
        for (i,record) in lab.pins.iter().enumerate() {
            legend = legend.child(row().gap(5.).center_y()
                .child(el().size(12.,3.).radius(1.5).fill(c(color(p,i))))
                .child(label(format!("{} · {}",i+1,record.display_title()),12.,500.,TEXT).wrap()));
        }
        body = body.child(actions).child(legend);
        if !lab.split {
            body = body.child(chart(p, lab, None, end));
        }
    }
    let columns = if width >= 850. { 2 } else { 1 };
    for (j, pair) in lab.pins.chunks(columns).enumerate() {
        let mut band = row().key(format!("compare-pair-{j}")).w_full().gap(10.);
        for (k, r) in pair.iter().enumerate() {
            let i = j * columns + k;
            let mut cell = col()
                .key(format!("compare-cell-{}", r.id))
                .w((width - 32. - (pair.len() - 1) as f32 * 10.) / pair.len() as f32)
                .min_w(0.)
                .gap(6.);
            if lab.split && end > 0. {
                cell = cell.child(chart(p, lab, Some(i), end));
            }
            band = band.child(cell.child(metrics(p, i, r, lab)));
        }
        body = body.child(band);
    }
    body.child(text("Measured chamber temperature · Gaps over 1.6 s are left blank. Bars show saved metrics up to 50°F. Pull and draw events are estimates, not measured airflow."))
        .child(groups(p,s))
}

pub(super) fn replay_svg(r: &SessionRecord) -> Option<String> {
    let end = session_replay::trace_duration(&r.trace)?;
    let mut path = String::new();
    let mut dots = String::new();
    let position = |v: &dewpoint_core::scoring::TracePoint| {
        (44. + v.t / end * 872., 336. - v.actual_f.clamp(0., 650.) / 650. * 264.)
    };
    for range in session_replay::visible_trace_runs(&r.trace, 0., end) {
        let run = &r.trace[range];
        if let [point] = run {
            let (x, y) = position(point);
            // A move-only SVG path is invisible. An explicit dot retains the
            // real observation without suggesting a continuous reading.
            dots.push_str(&format!(r#"<circle cx="{x:.2}" cy="{y:.2}" r="2.5"/>"#));
            continue;
        }
        for (i, point) in run.iter().enumerate() {
            let (x, y) = position(point);
            let cmd = if i == 0 { "M" } else { "L" };
            path.push_str(&format!("{cmd}{x:.2} {y:.2}"));
        }
    }
    let overlay_path = if path.is_empty() {
        String::new()
    } else {
        format!(r##"<path d="{path}" fill="none" stroke="#6fe7e0" stroke-width="3"/>"##)
    };
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 400"><rect width="960" height="400" rx="26" fill="#101729"/><g fill="#e7f1ff" font-family="sans-serif"><text x="44" y="44" font-size="22">Dewpoint   /   Recorded temperature</text><text x="44" y="374">0 s</text><text x="916" y="374" text-anchor="end">{end:.1} s</text><text x="916" y="44" text-anchor="end">0 to 650 °F</text></g><defs><clipPath id="wipe"><rect width="880" height="272" x="40" y="68"><animate attributeName="width" values="0;880;880" keyTimes="0;0.85;1" dur="10s" repeatCount="indefinite"/></rect></clipPath></defs><path d="M44 72H916M44 204H916M44 336H916" stroke="#45506a"/><g clip-path="url(#wipe)" fill="#6fe7e0">{overlay_path}{dots}</g></svg>"##
    ))
}

pub(super) fn export_button(p: Palette, x: &Experience, r: &SessionRecord, enabled: bool) -> El {
    if !enabled || !valid(r) {
        return el().h(0.);
    }
    let id = r.id.clone();
    let ready = x.lab.review.as_ref() == Some(&id);
    let mut box_ = col().w_full().gap(6.);
    if ready {
        box_=box_.child(text("The animated SVG contains elapsed time and measured temperature only. It omits names, dates, identifiers and scores. Saved locally in reports."));
    }
    box_.child(
        chip(
            p,
            if ready {
                "Save anonymous SVG"
            } else {
                "Review replay export"
            },
        )
        .key("lab-export")
        .on_press(move |s: &mut State| {
            if !s.can_curve_persist() || s.selected_session.as_ref() != Some(&id) {
                s.experience.lab.notice = "Replay export unavailable: the selection or access changed.".into();
                return;
            }
            if !ready {
                s.experience.lab.review = Some(id.clone());
                s.experience.lab.notice.clear();
                return;
            }
            if s.experience.lab.review.take() != Some(id.clone()) {
                s.experience.lab.notice = "Replay export review expired. Review the current record again.".into();
                return;
            }
            let Some(record) = s
                .bridge
                .owned_session_detail(&id)
                .filter(|r| Some(r) == s.selected_session_detail.as_ref())
            else {
                s.experience.lab.notice = "The saved record changed or is missing. Open it again before exporting.".into();
                return;
            };
            let Some(svg) = replay_svg(&record) else {
                s.experience.lab.notice = "Replay export requires at least two valid, ordered recorded samples.".into();
                return;
            };
            let dir = dewpoint_core::store::data_dir().join("reports");
            let path = dir.join(format!(
                "replay-{}.svg",
                Local::now().format("%Y%m%d-%H%M%S-%3f")
            ));
            let result = std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::File::create_new(&path))
                .and_then(|mut f| {
                    f.write_all(svg.as_bytes())?;
                    f.sync_all()
                });
            s.experience.lab.notice = match result {
                Ok(_) => format!("Replay saved to {}", path.display()),
                Err(e) => format!("Could not save replay. {e}"),
            };
        }),
    )
}
