use crate::{
    MUTED, Palette, State, TEXT,
    experience::{Experience, chip},
    label,
};
use dewpoint_core::{session::SessionRecord, snapshot::SessionSummary};
use rune::{El, col, row};
use serde_json::json;
use std::time::{Duration, Instant};

const DIMENSIONS: [&str; 4] = ["Flavor", "Clouds", "Smoothness", "Overall"];
fn insight(x: &Experience, r: &SessionRecord, rows: &[SessionSummary]) -> String {
    let mut rated = std::collections::BTreeMap::new();
    let mut peers = vec![];
    for a in rows
        .iter()
        .filter(|a| a.family == r.family && a.kind == r.kind)
    {
        if a.id != r.id && legacy_points(a).is_some()
            && r.score.as_ref().is_some_and(|s| s.scoring_version == a.scoring_version)
        {
            peers.push(a.total);
        }
        let Some(v) = x.prefs["ratings"][&a.id]["Overall"]
            .as_u64()
            .filter(|v| (1..=5).contains(v))
        else {
            continue;
        };
        if !(400.0..=590.0).contains(&a.target_temp_f) {
            continue;
        }
        let bucket = (a.target_temp_f / 10.).floor() as u32 * 10;
        let (total, count) = rated.entry(bucket).or_insert((0u64, 0u64));
        *total += v;
        *count += 1;
    }
    let mut text = format!("Target {:.0}°F", r.target_temp_f);
    if let Some(sc) = &r.score {
        if sc.scoring_version>=3 {
            if let Some(q)=sc.measurement.as_ref().filter(|_|sc.scoring_version==3) {
                text += &format!(" · Target tracking {} · Coverage {}", crate::intelligence::measured_value(q.target_tracking_pct,0,"%"), crate::intelligence::measured_value(q.coverage_pct,0,"%"));
            } else { text += " · Measured telemetry unavailable."; }
        } else if sc.metrics.samples>=2 {
        text += &format!(" · {:.1}°F spread", sc.metrics.stability_f);
        if let Some(d) = &sc.draw_estimate {
            text += &format!(
                " · {} inferred thermal events · {:.0}% pattern consistency",
                d.events, d.consistency_pct
            );
        }
        if peers.len() >= 3 {
            let avg = peers.iter().sum::<f64>() / peers.len() as f64;
            text += &format!(
                "\n{:+.1} points vs your {} other scores for this family and session type.",
                r.total() - avg,
                peers.len()
            );
        }
        if sc.metrics.completion_pct >= 80. && sc.metrics.stability_f <= 5. {
            text += "\nLegacy score reports at least 80% planned time elapsed and at most 5°F spread.";
        }
        if sc.metrics.overshoot_f > 4. {
            text += &format!(
                "\nRecorded peak was {:.0}°F over target.",
                sc.metrics.overshoot_f
            );
        } else if sc.metrics.stability_f > 6. {
            text += &format!(
                "\nRecorded temperature spread: {:.1}°F. Cause cannot be established from this data.",
                sc.metrics.stability_f
            );
        }
        if sc.metrics.completion_pct < 85.
            && sc.metrics.planned_duration_s > 0.5
            && r.planned_duration_s >= 20.
            && r.planned_duration_s <= 120.
        {
            text += &format!(
                "\nLegacy timing estimate: {:.0}% of planned {:.0}s elapsed; about {:.0}s difference.",
                sc.metrics.completion_pct,
                r.planned_duration_s,
                ((r.planned_duration_s as f64 * (1. - sc.metrics.completion_pct / 100.)) / 5.)
                    .round()
                    * 5.
            );
        }
        if sc.metrics.extraction_pct < 70. && sc.metrics.completion_pct >= 60. {
            text += &format!(
                "\nLegacy range estimate: {:.0}% of sampled intervals in the 430–590°F temperature band, not material extraction.",
                sc.metrics.extraction_pct
            );
        }
        }
    }
    let mut groups = rated
        .into_iter()
        .filter(|(_, (_, n))| *n >= 3)
        .map(|(t, (sum, n))| (sum as f64 / n as f64, t, n))
        .collect::<Vec<_>>();
    groups.sort_by(|a, b| b.0.total_cmp(&a.0));
    if groups.len() >= 2 && groups[0].0 > groups[1].0 {
        let (avg, t, n) = groups[0];
        text += &format!(
            "\nPersonal favorite: {t}–{}°F averaged {avg:.1}/5 across {n} ratings. Compare saved profiles in that range.",
            (t + 9).min(590)
        );
        let mut profiles = std::collections::BTreeMap::new();
        for a in rows.iter().filter(|a| {
            a.family == r.family
                && a.kind == r.kind
                && a.profile_slot.is_some()
                && !a.title.trim().is_empty()
                && (t as f64..(t + 10) as f64).contains(&a.target_temp_f)
                && a.target_temp_f <= 590.
        }) {
            if let Some(v) = x.prefs["ratings"][&a.id]["Overall"]
                .as_u64()
                .filter(|v| (1..=5).contains(v))
            {
                let (sum, count) = profiles.entry(a.title.as_str()).or_insert((0u64, 0u64));
                *sum += v;
                *count += 1;
            }
        }
        if let Some((name, mean, count)) = profiles
            .into_iter()
            .filter(|(_, (_, n))| *n >= 3)
            .map(|(name, (sum, n))| (name, sum as f64 / n as f64, n))
            .max_by(|a, b| a.1.total_cmp(&b.1))
        {
            text += &format!(
                "\nProfile to revisit: {name} · {mean:.1}/5 from {count} ratings in your favorite range."
            );
        }
    } else {
        text += "\nNo clear favorite yet. Comparisons need three overall ratings in each of two 10°F ranges.";
    }
    text
}
pub fn ratings(
    p: Palette,
    x: &Experience,
    r: &SessionRecord,
    rows: &[SessionSummary],
    enabled: bool,
) -> El {
    let mut card = col()
        .w_full().min_w(0.)
        .gap(8.)
        .child(label("Session ratings", 16., 600., TEXT))
        .child(label(insight(x, r, rows), 12., 450., MUTED).w_full().wrap());
    for name in DIMENSIONS {
        let current = x.prefs["ratings"][&r.id][name].as_u64();
        let mut line = row().w_full().min_w(0.)
            .gap(4.).flex_wrap()
            .center_y()
            .child(label(name, 12., 500., TEXT).w(84.).wrap());
        for value in 1..=5u64 {
            let id = r.id.clone();
            let selected = current == Some(value);
            line = line.child(
                chip(p, value.to_string())
                    .key(format!("rating-{name}-{value}"))
                    .label(format!("{name} {value} of 5"))
                    .checked(selected)
                    .fill(crate::ca(0xffffff, if selected {0.16} else {0.035}))
                    .border(1., crate::ca(p.primary, if selected { 0.7 } else { 0.08 }))
                    .disabled(!enabled)
                    .on_press(move |s: &mut State| {
                        if !s.can_curve_persist()
                            || s.selected_session_detail
                                .as_ref()
                                .is_none_or(|a| a.id != id)
                        {
                            return;
                        }
                        let x = &mut s.experience;
                        if !x.prefs["ratings"][&id].is_object() {
                            x.prefs["ratings"][&id] = json!({});
                        }
                        let field = &mut x.prefs["ratings"][&id][name];
                        *field = if *field == value {
                            json!(null)
                        } else {
                            json!(value)
                        };
                        x.save(s.live_launch);
                    }),
            );
        }
        card = card.child(line);
    }
    card.child(label(
        "1 low · 5 high · select again to clear",
        11.,
        400.,
        MUTED,
    ))
}

fn legacy_points(row: &SessionSummary) -> Option<f64> {
    (row.scoring_version < 3
        && row.grade != "-"
        && !row.grade.trim().is_empty()
        && row.total.is_finite())
        .then_some(row.total)
}

fn thermal_grade(row: &SessionSummary) -> Option<dewpoint_core::scoring::ThermalGrade> {
    crate::intelligence::thermal_grade(row.scoring_version, row.measurement)
}

pub fn history_answer(
    x: &mut Experience,
    rows: &[SessionSummary],
    query: dewpoint_voice::VoiceStatusQuery,
    now: Instant,
) -> Option<String> {
    history_answer_at(x, rows, query, now, chrono::Utc::now())
}

fn history_answer_at(
    x: &mut Experience,
    rows: &[SessionSummary],
    query: dewpoint_voice::VoiceStatusQuery,
    now: Instant,
    today: chrono::DateTime<chrono::Utc>,
) -> Option<String> {
    use dewpoint_voice::VoiceStatusQuery::*;
    let prior = x.last_question.take();
    if query == PreviousProfile {
        return Some(
            prior
                .filter(|(_, time)| now.saturating_duration_since(*time) <= Duration::from_secs(5))
                .and_then(|(id, _)| rows.iter().find(|r| r.id == id))
                .or_else(||{
                    let (topic,at)=x.conversation.as_ref()?;
                    if now.saturating_duration_since(*at)>crate::flow::CONVERSATION_WINDOW{return None;}
                    let (id,_)=topic.strip_prefix("session:")?.split_once('|')?;
                    rows.iter().find(|r|r.id==id)
                })
                .map_or_else(
                    || "Ask for your best session first.".into(),
                    |r| format!("That was {} at {:.0} F.", r.title, r.target_temp_f),
                ),
        );
    }
    if query != WeekBest && query != LatestScore {
        return None;
    }
    let recent = || rows.iter().filter_map(|r| {
        let date = chrono::DateTime::parse_from_rfc3339(&r.started_at).ok()?;
        (date <= today
            && (query == LatestScore || date > today - chrono::Duration::days(7)))
        .then_some((date, r))
    });

    if query == LatestScore {
        let Some((_, r)) = recent().max_by_key(|(date, _)| *date) else {
            return Some("No sessions recorded.".into());
        };
        // Always answer about the newest actual record, even when ungraded.
        x.last_question = Some((r.id.clone(), now));
        return Some(if let Some(g) = thermal_grade(r) {
            format!("Latest session: device thermal tracking {:.1} out of 100, grade {}.", g.total, g.grade)
        } else if let Some(points) = legacy_points(r) {
            format!("Latest session: legacy score {:.1} points, grade {}.", points, r.grade)
        } else if r.scoring_version == 3 && r.measurement.is_some() {
            "Latest session has recorded telemetry but no device thermal grade.".into()
        } else {
            "Latest session has no available grade.".into()
        });
    }

    // A new thermal tracking grade measures a different quantity from old
    // points. Prefer eligible recent thermal grades; do not compare them to
    // legacy scores. Only if none exists can historical points be reported.
    let best_thermal = recent().filter_map(|(date, r)| thermal_grade(r).map(|g| (date, r, g)))
        .max_by(|a, b| a.2.total.total_cmp(&b.2.total).then_with(|| a.0.cmp(&b.0)));
    if let Some((_, r, g)) = best_thermal {
        x.last_question = Some((r.id.clone(), now));
        return Some(format!(
            "Best device thermal tracking in the last seven days: {:.1} out of 100, grade {}.",
            g.total, g.grade
        ));
    }

    // If several historical algorithms are present, compare only records
    // from the newest eligible legacy cohort, not cross-version points.
    let cohort = recent().filter(|(_, r)| legacy_points(r).is_some())
        .max_by_key(|(date, _)| *date).map(|(_, r)| r.scoring_version);
    let best_legacy = recent().filter_map(|(date, r)| {
        (Some(r.scoring_version) == cohort).then(|| legacy_points(r)).flatten().map(|points| (date, r, points))
    }).max_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));
    Some(if let Some((_, r, points)) = best_legacy {
        x.last_question = Some((r.id.clone(), now));
        format!("No device thermal grades this week. Best legacy score in the recent scoring version: {:.1} points, grade {}.", points, r.grade)
    } else if recent().next().is_some() {
        "Sessions recorded in the last seven days, but none have a qualified grade.".into()
    } else {
        "No sessions recorded in the last seven days.".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn history_row(id: &str, day: u32, version: u32, grade: &str, total: f64) -> SessionSummary {
        let record = crate::scored_result_fixture::scored_result_fixture(Default::default())
            .last_result
            .unwrap();
        let mut row = SessionSummary::from(&record);
        row.id = id.into();
        row.title = id.into();
        row.started_at = format!("2026-12-{day:02}T12:00:00Z");
        row.scoring_version = version;
        row.grade = grade.into();
        row.total = total;
        row.measurement = None;
        row
    }

    fn set_thermal(row: &mut SessionSummary, total: f64, grade: dewpoint_core::scoring::ThermalLetterGrade) {
        row.measurement = Some(dewpoint_core::scoring::MeasuredSessionQuality {
            thermal_grade: Some(dewpoint_core::scoring::ThermalGrade { total, grade }),
            ..Default::default()
        });
    }

    #[test]
    fn history_latest_is_actual_latest_and_week_best_uses_only_thermal_cohort() {
        use dewpoint_voice::VoiceStatusQuery::*;
        use dewpoint_core::scoring::ThermalLetterGrade;
        let mut rows = vec![
            history_row("legacy high", 28, 2, "S+", 100.),
            history_row("out of window", 15, 3, "-", 0.),
            history_row("thermal best", 26, 3, "-", 0.),
            history_row("thermal lower", 27, 3, "-", 0.),
            history_row("telemetry newest", 29, 3, "-", 0.),
            history_row("future", 31, 3, "-", 0.),
        ];
        set_thermal(&mut rows[1], 100., ThermalLetterGrade::SPlus);
        set_thermal(&mut rows[2], 95., ThermalLetterGrade::S);
        set_thermal(&mut rows[3], 89., ThermalLetterGrade::A);
        rows[4].measurement = Some(Default::default());
        set_thermal(&mut rows[5], 100., ThermalLetterGrade::SPlus);
        let today = chrono::DateTime::parse_from_rfc3339("2026-12-29T18:00:00Z").unwrap().with_timezone(&chrono::Utc);
        let t = Instant::now();
        let mut x = Experience::default();
        let ask = |x: &mut Experience, rows: &[SessionSummary], query| history_answer_at(x, rows, query, t, today).unwrap();
        assert_eq!(ask(&mut x, &rows, LatestScore), "Latest session has recorded telemetry but no device thermal grade.");
        assert!(ask(&mut x, &rows, PreviousProfile).contains("telemetry newest"));
        assert!(ask(&mut x, &rows, WeekBest).contains("95.0 out of 100, grade S"));
        assert!(ask(&mut x, &rows, PreviousProfile).contains("thermal best"));

        set_thermal(&mut rows[4], 100., ThermalLetterGrade::SPlus);
        assert!(ask(&mut x, &rows, LatestScore).contains("100.0 out of 100, grade S+"));
        assert!(ask(&mut x, &rows, WeekBest).contains("100.0 out of 100, grade S+"));
    }

    #[test]
    fn history_legacy_cohorts_and_unqualified_new_measurements_stay_separate() {
        use dewpoint_voice::VoiceStatusQuery::*;
        use dewpoint_core::scoring::ThermalLetterGrade;
        let mut rows = vec![
            history_row("old legacy algorithm", 25, 1, "S+", 100.),
            history_row("recent legacy algorithm", 27, 2, "A", 75.),
            history_row("invalid grade", 28, 3, "-", 0.),
            history_row("unknown future schema", 29, 4, "S+", 100.),
        ];
        set_thermal(&mut rows[2], f64::NAN, ThermalLetterGrade::SPlus);
        set_thermal(&mut rows[3], 100., ThermalLetterGrade::SPlus);
        let today = chrono::DateTime::parse_from_rfc3339("2026-12-29T18:00:00Z").unwrap().with_timezone(&chrono::Utc);
        let t = Instant::now();
        let mut x = Experience::default();
        let ask = |x: &mut Experience, rows: &[SessionSummary], query| history_answer_at(x, rows, query, t, today).unwrap();
        assert_eq!(ask(&mut x, &rows, LatestScore), "Latest session has no available grade.");
        let historical = ask(&mut x, &rows, WeekBest);
        assert!(historical.contains("legacy score") && historical.contains("75.0") && !historical.contains("100.0"));
        assert!(ask(&mut x, &rows, PreviousProfile).contains("recent legacy algorithm"));
        assert_eq!(ask(&mut x, &rows[2..], WeekBest), "Sessions recorded in the last seven days, but none have a qualified grade.");
    }

    #[test]
    fn insights_need_repeated_ratings_and_followup_expires() {
        use dewpoint_voice::VoiceStatusQuery::*;
        let mut r = crate::scored_result_fixture::scored_result_fixture(Default::default())
            .last_result
            .unwrap();
        // The modal fixture intentionally has no measured samples. This test
        // requires a synthetic historical record with usable telemetry to exercise
        // the legacy comparison, so construct its trace rather than claiming
        // that the layout-only fixture measured anything.
        r.trace = (0..=15).map(|t| dewpoint_core::scoring::TracePoint {
            t: t as f64, actual_f: 500. + (t % 3) as f64, target_f: 500.,
        }).collect();
        r.score = Some(dewpoint_core::scoring::score_session(&r.trace,r.planned_duration_s,r.kind));
        let mut x = Experience::default();
        let mut rows = Vec::new();
        for i in 0..6 {
            let mut a = SessionSummary::from(&r);
            a.id = i.to_string();
            a.started_at = chrono::Utc::now().to_rfc3339();
            a.total = 70. + i as f64;
            a.profile_slot = Some(0);
            a.title = if i < 3 {
                "Citrus".into()
            } else {
                format!("Profile {i}")
            };
            a.target_temp_f = if i < 3 { 480. } else { 520. };
            x.prefs["ratings"][&a.id]["Overall"] = json!(if i < 3 { 5 } else { 3 });
            rows.push(a);
        }
        assert!(insight(&x, &r, &rows[..5]).contains("No clear favorite"));
        let answer = insight(&x, &r, &rows);
        assert!(answer.contains("480–489") && answer.contains("6 other scores"));
        assert!(answer.contains("Profile to revisit: Citrus"));
        let t = Instant::now();
        assert!(
            history_answer(&mut x, &rows, WeekBest, t)
                .unwrap()
                .contains("75.0")
        );
        assert!(
            history_answer(&mut x, &rows, PreviousProfile, t)
                .unwrap()
                .contains("Profile 5")
        );
        history_answer(&mut x, &rows, WeekBest, t);
        assert!(
            history_answer(&mut x, &rows, PreviousProfile, t + Duration::from_secs(6))
                .unwrap()
                .starts_with("Ask")
        );
    }
}
