use crate::{
    MUTED, Palette, State, TEXT,
    experience::{Experience, chip},
    label,
};
use dewpoint_core::{scoring::TracePoint, session::SessionRecord, snapshot::SessionSummary};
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
        if a.id != r.id && a.grade != "-" && a.total.is_finite() {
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
        text += &format!(" · {:.1}°F spread", sc.metrics.stability_f);
        if let Some(d) = &sc.draw_estimate {
            text += &format!(
                " · {} estimated draws · {:.0}% rhythm consistency",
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
            text += "\nSteady hand earned: at least 80% complete with at most 5°F spread.";
        }
        if sc.metrics.overshoot_f > 4. {
            text += &format!(
                "\nSmart adjustment: this run peaked {:.0}°F over target. Try lowering the target about 5°F next time and watch the first draw.",
                sc.metrics.overshoot_f
            );
        } else if sc.metrics.stability_f > 6. {
            text += &format!(
                "\nSmart adjustment: {:.1}°F spread suggests uneven pull or air. Slow the draw rhythm or add 1–2 seconds of warm-up before drawing.",
                sc.metrics.stability_f
            );
        }
        if sc.metrics.completion_pct < 85.
            && r.planned_duration_s >= 20.
            && r.planned_duration_s <= 120.
        {
            text += &format!(
                "\nSmart timing: only {:.0}% of the planned {:.0}s completed. Plan about {:.0}s shorter or keep the session running to plan.",
                sc.metrics.completion_pct,
                r.planned_duration_s,
                ((r.planned_duration_s as f64 * (1. - sc.metrics.completion_pct / 100.)) / 5.)
                    .round()
                    * 5.
            );
        }
        if sc.metrics.extraction_pct < 70. && sc.metrics.completion_pct >= 60. {
            text += &format!(
                "\nSmart timing: {:.0}% in the vapor band. Hold the target inside 430–590°F longer and finish before cooling below the band.",
                sc.metrics.extraction_pct
            );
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
        .w_full()
        .gap(5.)
        .child(label("SESSION DNA", 11., 700., p.primary))
        .child(label(insight(x, r, rows), 12., 450., MUTED).w_full().wrap());
    for name in DIMENSIONS {
        let current = x.prefs["ratings"][&r.id][name].as_u64();
        let mut line = row()
            .gap(4.)
            .center_y()
            .child(label(name, 12., 500., TEXT).w(84.));
        for value in 1..=5u64 {
            let id = r.id.clone();
            let selected = current == Some(value);
            line = line.child(
                chip(p, value.to_string())
                    .key(format!("rating-{name}-{value}"))
                    .label(format!("{name} {value} of 5"))
                    .border(1., crate::ca(p.primary, if selected { 1. } else { 0.08 }))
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

pub fn playback<'a>(p: Palette, x: &Experience, r: &'a SessionRecord) -> (El, &'a [TracePoint]) {
    let mut panel = row().gap(8.).center_y();
    let id = r.id.clone();
    let trace = &r.trace[..];
    if trace.len() < 2 {
        return (panel, trace);
    }
    let pos = x
        .replay
        .as_ref()
        .filter(|(key, _)| key == &id)
        .map(|(_, at)| at.elapsed().as_secs_f64() * 4.);
    let visible = pos.map_or(trace.len(), |t| trace.partition_point(|v| v.t <= t).max(1));
    let point = trace[visible - 1];
    panel = panel.child(
        chip(
            p,
            if pos.is_some() {
                "End replay"
            } else {
                "Replay 4×"
            },
        )
        .key("session-replay")
        .on_press(move |s: &mut State| {
            if s.selected_session_detail
                .as_ref()
                .is_some_and(|a| a.id == id)
            {
                s.experience.replay = if s.experience.replay.as_ref().is_some_and(|(k, _)| k == &id)
                {
                    None
                } else {
                    Some((id.clone(), Instant::now()))
                };
            }
        }),
    );
    if pos.is_some() {
        let mut readout = format!("{:.1}s · {:.0}°F", point.t, point.actual_f);
        if let Some(power) = r.heater_power.get(visible - 1).copied().flatten() {
            readout += &format!(" · heater {power:.1}");
        }
        if let Some(d) = dewpoint_core::scoring::estimate_draw(
            &trace[..visible],
            &r.heater_power[..visible.min(r.heater_power.len())],
        ) {
            readout += &format!(" · ~{} draws", d.events);
        }
        panel = panel.child(label(readout, 12., 500., p.primary));
    }
    (panel, &trace[..visible])
}

pub fn tick(s: &mut State, tx: &mut rune::Tx) -> bool {
    let Some((id, at)) = &s.experience.replay else {
        return false;
    };
    if s.page != 4
        || s.selected_session_detail
            .as_ref()
            .filter(|r| r.id == *id)
            .and_then(|r| r.trace.last())
            .is_none_or(|v| at.elapsed().as_secs_f64() * 4. >= v.t)
    {
        s.experience.replay = None;
    } else {
        tx.wake_after(Duration::from_millis(50));
    }
    true
}

pub fn history_answer(
    x: &mut Experience,
    rows: &[SessionSummary],
    query: dewpoint_voice::VoiceStatusQuery,
    now: Instant,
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
    let today = chrono::Utc::now();
    let ranked = rows.iter().filter_map(|r| {
        let date = chrono::DateTime::parse_from_rfc3339(&r.started_at).ok()?;
        (r.grade != "-"
            && r.total.is_finite()
            && date <= today
            && (query == LatestScore || date > today - chrono::Duration::days(7)))
        .then_some((date, r))
    });
    let best = if query == WeekBest {
        ranked.max_by(|a, b| a.1.total.total_cmp(&b.1.total))
    } else {
        ranked.max_by_key(|a| a.0)
    };
    Some(if let Some((_, r)) = best {
        x.last_question = Some((r.id.clone(), now));
        format!(
            "{}: {:.1} points, grade {}.",
            if query == WeekBest {
                "Best in the last seven days"
            } else {
                "Latest session"
            },
            r.total,
            r.grade
        )
    } else {
        "No scored sessions in that period.".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn insights_need_repeated_ratings_and_followup_expires() {
        use dewpoint_voice::VoiceStatusQuery::*;
        let r = crate::scored_result_fixture::scored_result_fixture(Default::default())
            .last_result
            .unwrap();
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
