use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TracePoint {
    pub t: f64,
    pub target_f: f64,
    pub actual_f: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    #[default]
    Profile,
    Curve,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SessionMetrics {
    pub duration_s: f64,
    pub planned_duration_s: f64,
    pub avg_temp_f: f64,
    pub min_temp_f: f64,
    pub max_temp_f: f64,
    pub avg_target_f: f64,
    pub start_temp_f: f64,
    pub end_temp_f: f64,
    pub mean_abs_error_f: f64,
    pub stability_f: f64,
    pub overshoot_f: f64,
    pub stable_pct: f64,
    pub extraction_pct: f64,
    pub completion_pct: f64,
    pub samples: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScoreBreakdown {
    pub draw_estimate: Option<DrawEstimate>,
    pub total: f64,
    pub grade: String,
    pub xp: u32,
    pub stability: f64,
    pub precision: f64,
    pub extraction: f64,
    pub completion: f64,
    pub smoothness: f64,
    pub tags: Vec<String>,
    pub summary: String,
    pub metrics: SessionMetrics,
}

/// Live projection of a session's score while it is still heating.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LiveScore {
    #[serde(default)]
    pub draw_estimate: Option<DrawEstimate>,
    pub total: f64,
    pub grade: String,
    pub xp: u32,
    pub trend: f64,
    pub stability: f64,
    pub precision: f64,
    pub extraction: f64,
    pub completion: f64,
    pub smoothness: f64,
    pub stability_f: f64,
    pub mean_abs_error_f: f64,
    pub extraction_pct: f64,
    pub elapsed_s: f64,
    pub planned_s: f64,
    pub samples: u32,
}

/// Completion is scaled by how much of the planned duration has actually elapsed, so the projected
/// total climbs as the session progresses while stability, precision, extraction and smoothness
/// come from the real samples collected so far.
pub fn live_score(trace: &[TracePoint], planned_s: f64, elapsed_s: f64, kind: SessionKind) -> Option<LiveScore> {
    live_with_draw(trace, planned_s, elapsed_s, kind, None)
}

pub fn live_with_draw(trace: &[TracePoint], planned_s: f64, elapsed_s: f64, kind: SessionKind, draw: Option<DrawEstimate>) -> Option<LiveScore> {
    if !elapsed_s.is_finite() || elapsed_s <= 0.4 {
        return None;
    }
    let mut sorted = sanitize_trace(trace);
    if sorted.len() < 2 {
        return None;
    }
    let planned = if planned_s.is_finite() { planned_s.max(1.0) } else { 1.0 };
    sorted[0].t = 0.0;
    let breakdown = score_recording(&sorted, planned, kind, draw, Some(elapsed_s));
    Some(LiveScore {
        draw_estimate: draw,
        total: breakdown.total,
        grade: breakdown.grade,
        xp: breakdown.xp,
        trend: 0.0,
        stability: breakdown.stability,
        precision: breakdown.precision,
        extraction: breakdown.extraction,
        completion: breakdown.completion,
        smoothness: breakdown.smoothness,
        stability_f: breakdown.metrics.stability_f,
        mean_abs_error_f: breakdown.metrics.mean_abs_error_f,
        extraction_pct: breakdown.metrics.extraction_pct,
        elapsed_s: elapsed_s.clamp(0.0, planned),
        planned_s: planned,
        samples: sorted.len() as u32,
    })
}

pub const EXTRACTION_LOW_F: f64 = 430.0;
pub const EXTRACTION_HIGH_F: f64 = 560.0;

pub fn grade_for(score: f64) -> &'static str {
    if score >= 95.0 {
        "S+"
    } else if score >= 90.0 {
        "S"
    } else if score >= 82.0 {
        "A"
    } else if score >= 72.0 {
        "B"
    } else if score >= 60.0 {
        "C"
    } else {
        "D"
    }
}

pub fn grade_title(grade: &str) -> &'static str {
    match grade {
        "S+" => "Legendary Dab",
        "S" => "Masterpiece",
        "A" => "Excellent",
        "B" => "Solid Session",
        "C" => "Decent Hit",
        _ => "Rough One",
    }
}

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f64>() / v.len() as f64
    }
}

fn stddev(v: &[f64], m: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    (v.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / v.len() as f64).sqrt()
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

const MAX_TRACE_T: f64 = 1.0e7;
const MAX_TEMP_F: f64 = 1.0e4;

/// Drop non-finite samples, clamp absurd values so every reduction stays finite, and sort by time.
fn sanitize_trace(trace: &[TracePoint]) -> Vec<TracePoint> {
    let mut pts: Vec<TracePoint> = trace
        .iter()
        .filter(|p| p.t.is_finite() && p.target_f.is_finite() && p.actual_f.is_finite())
        .map(|p| TracePoint {
            t: p.t.clamp(0.0, MAX_TRACE_T),
            target_f: p.target_f.clamp(-MAX_TEMP_F, MAX_TEMP_F),
            actual_f: p.actual_f.clamp(-MAX_TEMP_F, MAX_TEMP_F),
        })
        .collect();
    pts.sort_by(|a, b| a.t.total_cmp(&b.t));
    pts
}

/// Index of the first sample that is reasonably close to target; the climb from room
/// temperature during preheat is not something the user controls, so scoring starts here.
pub fn meaningful_start(sorted: &[TracePoint]) -> usize {
    sorted
        .iter()
        .position(|p| (p.actual_f - p.target_f).abs() <= 35.0)
        .unwrap_or(0)
}

pub fn compute_metrics(trace: &[TracePoint], planned_duration_s: f64) -> SessionMetrics {
    metrics_for_sorted(&sanitize_trace(trace), planned_duration_s)
}

fn metrics_for_sorted(sorted: &[TracePoint], planned_duration_s: f64) -> SessionMetrics {
    let planned = if planned_duration_s.is_finite() { planned_duration_s } else { 0.0 };
    if sorted.is_empty() {
        return SessionMetrics { planned_duration_s: planned, ..Default::default() };
    }
    let duration = sorted.iter().map(|p| p.t).fold(0.0, f64::max);
    let start_idx = meaningful_start(sorted);
    let after = &sorted[start_idx..];
    let span = after.iter().map(|p| p.t).fold(0.0, f64::max) - after[0].t;
    let warmup = (span * 0.15).min(7.0);
    let warmup_t = after[0].t + warmup;
    let steady: Vec<&TracePoint> = after.iter().filter(|p| p.t >= warmup_t).collect();
    let steady = if steady.len() < 4 { after.iter().collect::<Vec<_>>() } else { steady };

    let actuals: Vec<f64> = steady.iter().map(|p| p.actual_f).collect();
    let errors: Vec<f64> = steady.iter().map(|p| (p.actual_f - p.target_f).abs()).collect();
    let avg_actual = mean(&actuals);
    let avg_target = mean(&steady.iter().map(|p| p.target_f).collect::<Vec<_>>());
    let mae = mean(&errors);
    let offsets: Vec<_> = steady.iter().map(|p| p.actual_f - p.target_f).collect();
    let stability = stddev(&offsets, mean(&offsets));
    let overshoot = steady
        .iter()
        .map(|p| p.actual_f - p.target_f)
        .fold(0.0, f64::max)
        .max(0.0);
    let stable_pct = steady.iter().filter(|p| (p.actual_f - p.target_f).abs() <= 10.0).count() as f64
        / steady.len() as f64
        * 100.0;
    // Time-weighted extraction band share.
    let mut in_band_time = 0.0;
    let mut total_time = 0.0;
    for w in after.windows(2) {
        let dt = (w[1].t - w[0].t).max(0.0);
        let mid = (w[1].actual_f + w[0].actual_f) * 0.5;
        total_time += dt;
        if (EXTRACTION_LOW_F..=EXTRACTION_HIGH_F).contains(&mid) {
            in_band_time += dt;
        }
    }
    let extraction_pct = if total_time > 1e-9 { in_band_time / total_time * 100.0 } else { 0.0 };
    let completion_pct = if planned > 0.5 {
        (duration / planned * 100.0).clamp(0.0, 100.0)
    } else {
        100.0
    };
    SessionMetrics {
        duration_s: duration,
        planned_duration_s: planned,
        avg_temp_f: avg_actual,
        min_temp_f: actuals.iter().cloned().fold(f64::INFINITY, f64::min),
        max_temp_f: actuals.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        avg_target_f: avg_target,
        start_temp_f: after[0].actual_f,
        end_temp_f: sorted.last().map(|p| p.actual_f).unwrap_or(0.0),
        mean_abs_error_f: mae,
        stability_f: stability,
        overshoot_f: overshoot,
        stable_pct,
        extraction_pct,
        completion_pct,
        samples: sorted.len() as u32,
    }
}

pub fn score_session(trace: &[TracePoint], planned_duration_s: f64, kind: SessionKind) -> ScoreBreakdown {
    score_with_draw(trace, planned_duration_s, kind, None)
}

pub fn score_with_draw(trace: &[TracePoint], planned_duration_s: f64, kind: SessionKind, draw: Option<DrawEstimate>) -> ScoreBreakdown {
    score_recording(trace, planned_duration_s, kind, draw, None)
}

pub(crate) fn score_recording(trace: &[TracePoint], planned_duration_s: f64, kind: SessionKind, draw: Option<DrawEstimate>, active_s: Option<f64>) -> ScoreBreakdown {
    let pts = sanitize_trace(trace);
    let mut m = metrics_for_sorted(&pts, planned_duration_s);
    if let Some(seconds) = active_s.filter(|v| v.is_finite() && planned_duration_s > 0.5 && !pts.is_empty()) {
        m.completion_pct = (100. * seconds / planned_duration_s).clamp(0., 100.);
    }
    if pts.is_empty() {
        return ScoreBreakdown {
            draw_estimate: None,
            total: 0.0,
            grade: "D".into(),
            xp: 0,
            stability: 0.0,
            precision: 0.0,
            extraction: 0.0,
            completion: 0.0,
            smoothness: 0.0,
            tags: Vec::new(),
            summary: "No telemetry was captured for this session.".into(),
            metrics: m,
        };
    }

    // Stability: 30 pts, decays with temperature spread (std dev in degrees F).
    let stability = round1((30.0 * (-m.stability_f / 18.0).exp()).clamp(0.0, 30.0));
    // Precision: 30 pts, decays with mean absolute tracking error.
    let precision = round1((30.0 * (-m.mean_abs_error_f / 22.0).exp()).clamp(0.0, 30.0));
    // Extraction: 15 pts scaled by time spent in the vaporization band.
    let extraction = round1((15.0 * (m.extraction_pct.clamp(0.0, 100.0) / 100.0)).clamp(0.0, 15.0));
    // Completion: 15 pts for finishing the planned session.
    let completion = round1((15.0 * (m.completion_pct.clamp(0.0, 100.0) / 100.0)).clamp(0.0, 15.0));
    // Smoothness: 10 pts, penalize overshoot and zig-zag jitter.
    let mut jitter = 0.0;
    let mut jitter_n = 0.0;
    let start_idx = meaningful_start(&pts);
    for w in pts[start_idx..].windows(3) {
        let error = |i: usize| w[i].actual_f - w[i].target_f;
        let d1 = error(1) - error(0);
        let d2 = error(2) - error(1);
        if (w[1].t - w[0].t) < 3.0 && (w[2].t - w[1].t) < 3.0 {
            jitter += (d2 - d1).abs();
            jitter_n += 1.0;
        }
    }
    let jitter = if jitter_n > 0.0 { jitter / jitter_n } else { 0.0 };
    let overshoot_pen = (m.overshoot_f - 4.0).max(0.0);
    let smoothness = round1((10.0 * (-(overshoot_pen / 22.0 + jitter / 12.0)).exp()).clamp(0.0, 10.0));

    let thermal = stability + precision + extraction + completion + smoothness;
    let total = round1(draw.map_or(thermal, |d| 0.6 * thermal + 0.4 * d.consistency_pct).clamp(0.0, 100.0));
    let grade = grade_for(total).to_string();
    let xp = total.round() as u32;

    let mut tags: Vec<String> = Vec::new();
    let mut push = |t: &str| {
        if !tags.iter().any(|x| x == t) {
            tags.push(t.to_string());
        }
    };
    let start_target = pts.first().map(|p| p.target_f).unwrap_or(0.0);
    if draw.is_some_and(|d| d.consistency_pct >= 90.) { push("Smooth Flow"); }
    if total >= 95.0 {
        push("Perfect Session");
    }
    if kind == SessionKind::Curve && total >= 82.0 {
        push("Curve Wizard");
    }
    if m.end_temp_f > m.start_temp_f + 40.0 {
        push("Rising Heat");
    }
    let t_end = pts.last().map(|p| p.target_f).unwrap_or(0.0);
    if t_end < start_target - 40.0 {
        push("Cooldown Artist");
    }
    if m.avg_temp_f >= 520.0 {
        push("Cloud Chaser");
    }
    if m.max_temp_f <= 470.0 || (m.avg_temp_f <= 465.0 && m.max_temp_f <= 500.0) {
        push("Terp Purist");
    }
    if start_target >= 540.0 {
        push("Hot Start");
    }
    if m.duration_s >= 85.0 {
        push("Marathon");
    }
    if m.duration_s > 0.0 && m.duration_s <= 25.0 {
        push("Quick Rip");
    }
    if m.stability_f <= 6.0 && m.samples >= 5 {
        push("Steady Hand");
    }
    if m.mean_abs_error_f <= 8.0 && m.samples >= 5 {
        push("Precision Artist");
    }
    if m.completion_pct >= 98.0 {
        push("Full Extraction");
    }
    tags.truncate(5);

    let summary = format!(
        "{} · held {:.0}°F on average with {:.1}°F tracking error, {:.0}% of the session in the vapor band.",
        grade_title(&grade), m.avg_temp_f, m.mean_abs_error_f, m.extraction_pct
    );

    ScoreBreakdown {
        draw_estimate: draw,
        total,
        grade,
        xp,
        stability,
        precision,
        extraction,
        completion,
        smoothness,
        tags,
        summary,
        metrics: m,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrawEstimate {
    pub events: u32,
    pub consistency_pct: f64,
}

pub fn estimate_draw(trace: &[TracePoint], power: &[Option<f64>]) -> Option<DrawEstimate> {
    if trace.len() != power.len() { return None; }
    let mut baseline = Vec::<(f64, f64)>::new();
    let mut load = Vec::<f64>::new();
    let mut dip = false;
    let mut events = 0;
    let mut sum = 0.0;
    let mut finish = |load: &mut Vec<f64>, dip: &mut bool| {
        if *dip && load.len() >= 3 {
            let mean = load.iter().sum::<f64>() / load.len() as f64;
            let variation = load.iter().map(|v| (v - mean).abs()).sum::<f64>() / load.len() as f64;
            let quality = (1. - variation / mean).clamp(0., 1.);
            if quality.is_finite() {
                sum += quality;
                events += 1;
            }
        }
        load.clear();
        *dip = false;
    };
    let mut prev: Option<&TracePoint> = None;
    for (point, &reading) in trace.iter().zip(power) {
        let valid = reading.is_some_and(|p| p.is_finite() && p > 0.)
            && point.t.is_finite() && point.actual_f.is_finite() && point.target_f.is_finite()
            && (point.actual_f - point.target_f).abs() <= 30.;
        let continuous = prev.is_some_and(|p| (0.05..=1.5).contains(&(point.t - p.t))
            && (point.target_f - p.target_f).abs() <= 0.5);
        prev = Some(point);
        if !valid || !continuous {
            baseline.clear();
            finish(&mut load, &mut dip);
            if !valid { continue; }
        }
        let p = reading.unwrap();
        if baseline.len() == 4 {
            let idle = baseline.iter().map(|b| b.0).sum::<f64>() / 4.;
            let temp = baseline.iter().map(|b| b.1).sum::<f64>() / 4.;
            let stable = baseline.iter().all(|b| (b.0 - idle).abs() <= idle * 0.15 && (b.1 - temp).abs() <= 2.);
            if stable && p > idle * 1.18 {
                load.push(p / idle - 1.);
                dip |= temp - point.actual_f >= 2.;
                continue;
            }
            if !load.is_empty() {
                finish(&mut load, &mut dip);
                baseline.clear();
            } else {
                baseline.remove(0);
            }
        }
        baseline.push((p, point.actual_f));
    }
    finish(&mut load, &mut dip);
    (events > 0).then(|| DrawEstimate { events, consistency_pct: round1(100. * sum / events as f64) })
}

#[test]
fn sustained_load_scores_the_whole_event_once() {
    let trace: Vec<_> = (0..14).map(|i| TracePoint {
        t: i as f64 * 0.3, actual_f: if i >= 4 { 497. } else { 500. }, target_f: 500.
    }).collect();
    let mut power = [Some(1.); 14];
    power[4..].fill(Some(1.4));
    power[12] = Some(2.6);
    let estimate = estimate_draw(&trace, &power).unwrap();
    assert_eq!(estimate.events, 1);
    assert!(estimate.consistency_pct < 100.);
}

#[test]
fn draw_requires_correlated_active_samples() {
    let mut trace: Vec<_> = (0..7).map(|i| TracePoint { t: i as f64 * 0.3, actual_f: 500., target_f: 500. }).collect();
    let mut power = [Some(1.),Some(1.),Some(1.),Some(1.),Some(1.4),Some(1.4),Some(1.4)];
    assert!(estimate_draw(&trace, &power).is_none());
    trace[4].actual_f = 496.;
    let steady = estimate_draw(&trace, &power).unwrap();
    assert_eq!(steady.consistency_pct, 100.);
    power[5] = Some(2.2);
    let uneven = estimate_draw(&trace, &power).unwrap();
    assert!(uneven.consistency_pct < steady.consistency_pct);
    let score = |d| score_with_draw(&trace, 15., SessionKind::Profile, d).total;
    assert!(score(Some(steady)) > score(Some(uneven)));
    assert_eq!(score(None), score_session(&trace, 15., SessionKind::Profile).total);
    trace[4].target_f = 495.;
    assert!(estimate_draw(&trace, &power).is_none());
    trace[4].target_f = 500.;
    power[4] = None;
    assert!(estimate_draw(&trace, &power).is_none());
}
#[cfg(test)]
mod tests {
    use super::*;

    fn flat_trace(duration: f64, target: f64, actual: impl Fn(f64) -> f64) -> Vec<TracePoint> {
        let mut v = Vec::new();
        let mut t = 0.0;
        while t <= duration + 1e-9 {
            v.push(TracePoint { t, target_f: target, actual_f: actual(t) });
            t += 1.0;
        }
        v
    }

    #[test]
    fn perfect_session_gets_s_plus() {
        let trace = flat_trace(45.0, 490.0, |t| if t < 3.0 { 470.0 + t * 6.6 } else { 490.0 });
        let s = score_session(&trace, 45.0, SessionKind::Profile);
        assert_eq!(s.grade, "S+", "{s:?}");
        assert!(s.total >= 95.0);
        assert!(s.metrics.stability_f < 1.0);
        assert!(s.tags.iter().any(|t| t == "Steady Hand"));
        assert!(s.tags.iter().any(|t| t == "Full Extraction"));
        assert_eq!(s.xp, s.total.round() as u32);
    }

    #[test]
    fn sloppy_short_session_scores_low() {
        let trace = flat_trace(12.0, 540.0, |t| 540.0 + (t * 2.1).sin() * 45.0 + t * 1.5);
        let s = score_session(&trace, 60.0, SessionKind::Profile);
        assert!(s.total < 72.0, "{s:?}");
        assert!(matches!(s.grade.as_str(), "C" | "D"));
        assert!(s.completion < 5.0);
    }

    #[test]
    fn intentional_target_changes_preserve_stability_and_smoothness() {
        let trace: Vec<_> = (0..=30).map(|i| {
            let target_f = 480. + (i as f64 * 0.4).sin() * 30.;
            TracePoint { t: i as f64, target_f, actual_f: target_f }
        }).collect();
        let score = score_session(&trace, 30., SessionKind::Curve);
        assert_eq!(score.stability, 30.);
        assert_eq!(score.smoothness, 10.);
        assert_eq!(score.total, 100.);
        assert_eq!(live_score(&trace, 30., 10., SessionKind::Curve).unwrap().completion, 5.);
    }

    #[test]
    fn curve_bonus_and_grade_thresholds() {
        assert_eq!(grade_for(95.0), "S+");
        assert_eq!(grade_for(94.9), "S");
        assert_eq!(grade_for(90.0), "S");
        assert_eq!(grade_for(82.0), "A");
        assert_eq!(grade_for(72.0), "B");
        assert_eq!(grade_for(60.0), "C");
        assert_eq!(grade_for(59.9), "D");
        let trace = flat_trace(50.0, 500.0, |_| 500.0);
        let c = score_session(&trace, 50.0, SessionKind::Curve);
        assert!(c.tags.iter().any(|t| t == "Curve Wizard"));
        let p = score_session(&trace, 50.0, SessionKind::Profile);
        assert!(!p.tags.iter().any(|t| t == "Curve Wizard"));
    }

    #[test]
    fn live_score_projects_and_grows_with_completion() {
        // Short partial trace of a perfect 40 s session stopped at 10 s.
        let mut partial = flat_trace(10.0, 490.0, |t| if t < 3.0 { 470.0 + t * 6.6 } else { 490.0 });
        let early = live_score(&partial, 40.0, 10.0, SessionKind::Profile).expect("live score");
        assert!(early.total > 55.0 && early.total < 95.0, "early {}", early.total);
        assert!(early.completion < 15.0, "early completion {}", early.completion);
        // Extend the trace to 30 s of the same plan: completion (and total) must climb.
        let mut mid: Vec<TracePoint> = partial.clone();
        let mut t = 11.0;
        while t <= 30.0 {
            mid.push(TracePoint { t, target_f: 490.0, actual_f: 490.0 });
            t += 1.0;
        }
        let later = live_score(&mid, 40.0, 30.0, SessionKind::Profile).expect("live score");
        assert!(later.total > early.total + 5.0, "later {} vs early {}", later.total, early.total);
        assert!(later.completion > early.completion, "completion should grow");
        assert_eq!(later.samples, mid.len() as u32);
        assert!(later.grade == "S+" || later.grade == "S" || later.grade == "A");
        // Too little data or elapsed time yields None.
        assert!(live_score(&[], 40.0, 5.0, SessionKind::Profile).is_none());
        assert!(live_score(&partial, 40.0, 0.1, SessionKind::Profile).is_none());
        partial.truncate(1);
        assert!(live_score(&partial, 40.0, 2.0, SessionKind::Profile).is_none());
    }

    #[test]
    fn live_score_penalises_sloppy_heating() {
        let sloppy = flat_trace(10.0, 540.0, |t| 540.0 + (t * 2.1).sin() * 45.0 + t * 1.5);
        let ls = live_score(&sloppy, 30.0, 10.0, SessionKind::Profile).unwrap();
        assert!(ls.total < 70.0, "sloppy live {}", ls.total);
        assert!(ls.stability < 20.0, "stability {}", ls.stability);
    }

    #[test]
    fn empty_trace_is_safe() {
        let s = score_session(&[], 40.0, SessionKind::Profile);
        assert_eq!(s.total, 0.0);
        assert_eq!(s.grade, "D");
        assert_eq!(s.xp, 0);
    }

    struct Lcg(u64);

    impl Lcg {
        fn next_u32(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) as u32
        }

        fn unit(&mut self) -> f64 {
            self.next_u32() as f64 / u32::MAX as f64
        }

        fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.unit()
        }
    }

    fn assert_breakdown_sane(s: &ScoreBreakdown) {
        assert!(s.total.is_finite() && (0.0..=100.0).contains(&s.total), "{s:?}");
        assert!(s.stability.is_finite() && (0.0..=30.0).contains(&s.stability), "{s:?}");
        assert!(s.precision.is_finite() && (0.0..=30.0).contains(&s.precision), "{s:?}");
        assert!(s.extraction.is_finite() && (0.0..=15.0).contains(&s.extraction), "{s:?}");
        assert!(s.completion.is_finite() && (0.0..=15.0).contains(&s.completion), "{s:?}");
        assert!(s.smoothness.is_finite() && (0.0..=10.0).contains(&s.smoothness), "{s:?}");
        let sum = s.stability + s.precision + s.extraction + s.completion + s.smoothness;
        assert!((sum - s.total).abs() < 1e-9, "components {sum} vs total {}", s.total);
        assert_eq!(s.grade, grade_for(s.total), "{s:?}");
        assert_eq!(s.xp, s.total.round() as u32, "{s:?}");
        assert!(s.xp <= 100);
        assert!(s.tags.len() <= 5, "{s:?}");
        assert!(!s.summary.is_empty());
        let m = &s.metrics;
        for (name, v) in [
            ("duration", m.duration_s),
            ("planned", m.planned_duration_s),
            ("avg", m.avg_temp_f),
            ("min", m.min_temp_f),
            ("max", m.max_temp_f),
            ("avg_target", m.avg_target_f),
            ("start", m.start_temp_f),
            ("end", m.end_temp_f),
            ("mae", m.mean_abs_error_f),
            ("stability", m.stability_f),
            ("overshoot", m.overshoot_f),
            ("stable", m.stable_pct),
            ("extraction", m.extraction_pct),
            ("completion", m.completion_pct),
        ] {
            assert!(v.is_finite(), "metric {name} not finite: {s:?}");
        }
    }

    #[test]
    fn non_finite_points_are_dropped_without_poisoning() {
        let clean = flat_trace(20.0, 480.0, |_| 480.0);
        let mut dirty = clean.clone();
        dirty.push(TracePoint { t: f64::NAN, target_f: 480.0, actual_f: 480.0 });
        dirty.push(TracePoint { t: 5.5, target_f: f64::NAN, actual_f: 480.0 });
        dirty.push(TracePoint { t: 6.5, target_f: 480.0, actual_f: f64::INFINITY });
        dirty.push(TracePoint { t: f64::NEG_INFINITY, target_f: 480.0, actual_f: f64::NAN });
        let a = score_session(&clean, 20.0, SessionKind::Profile);
        let b = score_session(&dirty, 20.0, SessionKind::Profile);
        assert_breakdown_sane(&b);
        assert_eq!(b, a);
        assert_eq!(b.metrics.samples, clean.len() as u32);

        let all_bad = vec![
            TracePoint { t: f64::NAN, target_f: 0.0, actual_f: 0.0 },
            TracePoint { t: 1.0, target_f: f64::INFINITY, actual_f: 1.0 },
            TracePoint { t: 2.0, target_f: 1.0, actual_f: f64::NAN },
        ];
        let empty = score_session(&[], 20.0, SessionKind::Profile);
        let bad = score_session(&all_bad, 20.0, SessionKind::Profile);
        assert_breakdown_sane(&bad);
        assert_eq!(bad, empty);
        assert_eq!(bad.metrics.samples, 0);
        let m = compute_metrics(&all_bad, 20.0);
        assert_eq!(m.samples, 0);
        assert_eq!(m.min_temp_f, 0.0);
        assert_eq!(m.max_temp_f, 0.0);
    }

    #[test]
    fn degenerate_and_huge_inputs_stay_sane() {
        let cases: [Vec<TracePoint>; 6] = [
            vec![TracePoint { t: 0.0, target_f: 490.0, actual_f: 490.0 }],
            vec![
                TracePoint { t: 0.0, target_f: 490.0, actual_f: 490.0 },
                TracePoint { t: 0.0, target_f: 490.0, actual_f: 490.0 },
            ],
            vec![TracePoint { t: 5.0, target_f: 490.0, actual_f: 490.0 }; 10],
            vec![
                TracePoint { t: 10.0, target_f: 490.0, actual_f: 500.0 },
                TracePoint { t: 0.0, target_f: 490.0, actual_f: 470.0 },
                TracePoint { t: 5.0, target_f: 490.0, actual_f: 495.0 },
            ],
            vec![
                TracePoint { t: 1.0e308, target_f: 1.0e308, actual_f: -1.0e308 },
                TracePoint { t: -1.0e308, target_f: -1.0e308, actual_f: 1.0e308 },
            ],
            vec![
                TracePoint { t: 0.0, target_f: 500.0, actual_f: 500.0 },
                TracePoint { t: 1.0e7, target_f: 500.0, actual_f: 500.0 },
            ],
        ];
        for planned in [0.0, -5.0, 1.0e-9, 0.5, 1.0e12, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for trace in &cases {
                let s = score_session(trace, planned, SessionKind::Profile);
                assert_breakdown_sane(&s);
                assert!(s.metrics.planned_duration_s.is_finite());
                let m = compute_metrics(trace, planned);
                assert!(m.duration_s.is_finite() && m.completion_pct.is_finite());
            }
        }

        let sorted = flat_trace(15.0, 490.0, |t| 470.0 + t * 1.5);
        let mut reversed = sorted.clone();
        reversed.reverse();
        let mut shuffled = sorted.clone();
        shuffled.swap(1, 9);
        shuffled.swap(3, 12);
        shuffled.swap(0, 14);
        let base = score_session(&sorted, 15.0, SessionKind::Profile);
        assert_breakdown_sane(&base);
        assert_eq!(score_session(&reversed, 15.0, SessionKind::Profile), base);
        assert_eq!(score_session(&shuffled, 15.0, SessionKind::Profile), base);

        let full = score_session(&sorted, 0.0, SessionKind::Profile);
        assert_eq!(full.completion, 15.0);
        assert_eq!(score_session(&sorted, f64::NAN, SessionKind::Profile).completion, 15.0);
        let huge = score_session(&sorted, 1.0e12, SessionKind::Profile);
        assert_eq!(huge.completion, 0.0);
        assert_breakdown_sane(&huge);
    }

    #[test]
    fn fuzz_random_traces_stay_bounded_and_consistent() {
        let mut rng = Lcg(0x5eed_1234_abcd_9876);
        for _ in 0..250 {
            let n = (rng.next_u32() % 70) as usize;
            let mut trace = Vec::with_capacity(n);
            let mut t = rng.range(-5.0, 5.0);
            let mut target = rng.range(380.0, 620.0);
            let actual0 = rng.range(50.0, 650.0);
            for _ in 0..n {
                t += rng.range(-0.5, 4.0);
                target = (target + rng.range(-15.0, 15.0)).clamp(350.0, 650.0);
                let actual = actual0 + rng.range(-60.0, 60.0);
                trace.push(TracePoint { t, target_f: target, actual_f: actual });
            }
            let planned = match rng.next_u32() % 6 {
                0 => 0.0,
                1 => rng.range(0.0, 1.0),
                2 => rng.range(1.0, 30.0),
                3 => rng.range(30.0, 120.0),
                4 => rng.range(120.0, 1.0e6),
                _ => rng.range(-10.0, 0.0),
            };
            let kind = if rng.next_u32() % 2 == 0 { SessionKind::Profile } else { SessionKind::Curve };
            let s = score_session(&trace, planned, kind);
            assert_breakdown_sane(&s);
            let m = &s.metrics;
            assert!(m.min_temp_f <= m.max_temp_f);
            assert!((0.0..=100.0).contains(&m.stable_pct));
            assert!((0.0..=100.0).contains(&m.extraction_pct));
            assert!((0.0..=100.0).contains(&m.completion_pct));
            assert!(m.mean_abs_error_f >= 0.0 && m.stability_f >= 0.0 && m.overshoot_f >= 0.0);
            assert!(m.duration_s >= 0.0);
            if n == 0 {
                assert_eq!((s.total, s.grade.as_str(), s.xp), (0.0, "D", 0));
            }
            if kind == SessionKind::Curve && s.total >= 82.0 {
                assert!(s.tags.iter().any(|x| x == "Curve Wizard"));
            }
            if s.total >= 95.0 {
                assert!(s.tags.iter().any(|x| x == "Perfect Session"));
            }
        }
    }

    #[test]
    fn preheat_only_trace_falls_back_to_first_sample() {
        let climb: Vec<TracePoint> = (0..=20)
            .map(|i| TracePoint { t: i as f64, target_f: 490.0, actual_f: 100.0 + i as f64 * 19.5 })
            .collect();
        assert_eq!(meaningful_start(&climb), 19);
        let preheat: Vec<TracePoint> = (0..=20)
            .map(|i| TracePoint { t: i as f64, target_f: 490.0, actual_f: 100.0 + i as f64 * 10.0 })
            .collect();
        assert_eq!(meaningful_start(&preheat), 0);
        let s = score_session(&preheat, 20.0, SessionKind::Profile);
        assert_breakdown_sane(&s);
        assert_eq!(s.metrics.start_temp_f, 100.0);
        assert!(s.precision < 2.0, "precision {}", s.precision);
        let c = score_session(&climb, 20.0, SessionKind::Profile);
        assert_breakdown_sane(&c);
        assert_eq!(c.metrics.start_temp_f, 470.5);
    }

    #[test]
    fn overshoot_and_jitter_reduce_smoothness() {
        let steady = flat_trace(40.0, 490.0, |_| 490.0);
        let base = score_session(&steady, 40.0, SessionKind::Profile);
        assert_breakdown_sane(&base);
        assert_eq!(base.smoothness, 10.0);
        assert_eq!(base.metrics.overshoot_f, 0.0);

        let mut over = steady.clone();
        for p in over.iter_mut().skip(10).take(5) {
            p.actual_f = 690.0;
        }
        let s = score_session(&over, 40.0, SessionKind::Profile);
        assert_breakdown_sane(&s);
        assert!(s.metrics.overshoot_f >= 199.0, "overshoot {}", s.metrics.overshoot_f);
        assert!(s.smoothness < 1.0, "smoothness {}", s.smoothness);
        assert!(s.total < base.total - 20.0);

        let zig = flat_trace(40.0, 490.0, |t| if (t as i64) % 2 == 0 { 470.0 } else { 510.0 });
        let z = score_session(&zig, 40.0, SessionKind::Profile);
        assert_breakdown_sane(&z);
        assert!(z.smoothness < 3.0, "smoothness {}", z.smoothness);
        assert!(z.total < base.total);

        let alt = |step: f64| -> Vec<TracePoint> {
            (0..=(40.0 / step) as i64)
                .map(|i| TracePoint {
                    t: i as f64 * step,
                    target_f: 530.0,
                    actual_f: if i % 2 == 0 { 480.0 } else { 520.0 },
                })
                .collect()
        };
        let sparse = score_session(&alt(4.0), 40.0, SessionKind::Profile);
        assert_breakdown_sane(&sparse);
        assert_eq!(sparse.metrics.overshoot_f, 0.0);
        assert_eq!(sparse.smoothness, 10.0, "{sparse:?}");
        let dense = score_session(&alt(1.0), 40.0, SessionKind::Profile);
        assert!(dense.smoothness < 1.0, "dense smoothness {}", dense.smoothness);
    }

    #[test]
    fn tag_thresholds_and_truncation_priority() {
        let has = |s: &ScoreBreakdown, t: &str| s.tags.iter().any(|x| x == t);

        let busy = flat_trace(90.0, 545.0, |_| 545.0);
        let s = score_session(&busy, 90.0, SessionKind::Curve);
        assert_breakdown_sane(&s);
        assert_eq!(s.tags.len(), 5, "{:?}", s.tags);
        for want in ["Perfect Session", "Curve Wizard", "Cloud Chaser", "Hot Start", "Marathon"] {
            assert!(has(&s, want), "missing {want} in {:?}", s.tags);
        }
        assert!(!has(&s, "Terp Purist"));

        let quick = score_session(&flat_trace(25.0, 500.0, |_| 500.0), 25.0, SessionKind::Profile);
        assert!(has(&quick, "Quick Rip"), "{:?}", quick.tags);
        let quick_edge = score_session(&flat_trace(26.0, 500.0, |_| 500.0), 26.0, SessionKind::Profile);
        assert!(!has(&quick_edge, "Quick Rip"));

        let few: Vec<TracePoint> = (0..3).map(|i| TracePoint { t: i as f64, target_f: 500.0, actual_f: 500.0 }).collect();
        let few_s = score_session(&few, 3.0, SessionKind::Profile);
        assert!(!has(&few_s, "Steady Hand") && !has(&few_s, "Precision Artist"), "{:?}", few_s.tags);
        let many = score_session(&flat_trace(10.0, 500.0, |_| 500.0), 10.0, SessionKind::Profile);
        assert!(has(&many, "Steady Hand") && has(&many, "Precision Artist"));

        let almost = score_session(&flat_trace(49.0, 500.0, |_| 500.0), 50.0, SessionKind::Profile);
        assert_eq!(almost.metrics.completion_pct, 98.0);
        assert!(has(&almost, "Full Extraction"), "{:?}", almost.tags);
        let short = score_session(&flat_trace(48.0, 500.0, |_| 500.0), 50.0, SessionKind::Profile);
        assert!(!has(&short, "Full Extraction"));

        let hot = score_session(&flat_trace(20.0, 540.0, |_| 540.0), 20.0, SessionKind::Profile);
        assert!(has(&hot, "Cloud Chaser") && has(&hot, "Hot Start"), "{:?}", hot.tags);
        let warm = score_session(&flat_trace(20.0, 520.0, |_| 520.0), 20.0, SessionKind::Profile);
        assert!(has(&warm, "Cloud Chaser") && !has(&warm, "Hot Start"), "{:?}", warm.tags);
        let cooler = score_session(&flat_trace(20.0, 519.0, |_| 519.0), 20.0, SessionKind::Profile);
        assert!(!has(&cooler, "Cloud Chaser") && !has(&cooler, "Hot Start"));

        let terp = score_session(&flat_trace(20.0, 460.0, |_| 460.0), 20.0, SessionKind::Profile);
        assert!(has(&terp, "Terp Purist") && !has(&terp, "Cloud Chaser"));
        let drift: Vec<TracePoint> = (0..100)
            .map(|i| TracePoint { t: i as f64, target_f: 470.0, actual_f: if i < 60 { 440.0 } else { 490.0 } })
            .collect();
        let drift_s = score_session(&drift, 100.0, SessionKind::Profile);
        assert!(drift_s.metrics.max_temp_f > 470.0);
        assert!(has(&drift_s, "Terp Purist"), "{:?} {:?}", drift_s.tags, drift_s.metrics);

        let rising: Vec<TracePoint> = (0..=20)
            .map(|i| TracePoint { t: i as f64, target_f: 490.0, actual_f: 470.0 + i as f64 * 2.5 })
            .collect();
        let rs = score_session(&rising, 20.0, SessionKind::Profile);
        assert!(has(&rs, "Rising Heat"), "{:?}", rs.tags);
        let falling: Vec<TracePoint> = (0..=20)
            .map(|i| TracePoint { t: i as f64, target_f: 500.0 - i as f64 * 3.0, actual_f: 500.0 - i as f64 * 3.0 })
            .collect();
        let fs = score_session(&falling, 20.0, SessionKind::Profile);
        assert_breakdown_sane(&fs);
        assert!(has(&fs, "Cooldown Artist"), "{:?}", fs.tags);
        assert!(!has(&fs, "Rising Heat"));
        // A 40 F target drop is not enough for Cooldown Artist.
        let shallow: Vec<TracePoint> = (0..=20)
            .map(|i| TracePoint { t: i as f64, target_f: 490.0 + (1.0 - i as f64 / 20.0) * 40.0, actual_f: 490.0 })
            .collect();
        let sh = score_session(&shallow, 20.0, SessionKind::Profile);
        assert!(!has(&sh, "Cooldown Artist"), "{:?}", sh.tags);
    }

    #[test]
    fn live_score_edges_and_monotonic_projection() {
        let trace = flat_trace(40.0, 490.0, |_| 490.0);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, 0.4, -3.0] {
            assert!(live_score(&trace, 40.0, bad, SessionKind::Profile).is_none(), "elapsed {bad}");
        }
        let filtered = vec![
            TracePoint { t: 0.0, target_f: 490.0, actual_f: 490.0 },
            TracePoint { t: 5.0, target_f: 490.0, actual_f: f64::NAN },
            TracePoint { t: f64::NAN, target_f: 490.0, actual_f: 490.0 },
        ];
        assert!(live_score(&filtered, 40.0, 5.0, SessionKind::Profile).is_none());
        let two = vec![
            TracePoint { t: 0.0, target_f: 490.0, actual_f: f64::INFINITY },
            TracePoint { t: 5.0, target_f: 490.0, actual_f: 490.0 },
        ];
        assert!(live_score(&two, 40.0, 5.0, SessionKind::Profile).is_none());

        let mut jittered = trace.clone();
        for p in jittered.iter_mut().take(21) {
            p.actual_f += if (p.t as i64) % 2 == 0 { -35.0 } else { 35.0 };
        }
        let clean_ls = live_score(&trace, 40.0, 20.0, SessionKind::Profile).unwrap();
        let dirty_ls = live_score(&jittered, 40.0, 20.0, SessionKind::Profile).unwrap();
        assert!(dirty_ls.total < clean_ls.total, "{} vs {}", dirty_ls.total, clean_ls.total);
        assert!(dirty_ls.smoothness < clean_ls.smoothness);
        assert!(dirty_ls.stability_f > clean_ls.stability_f);

        let mut prev_total = -1.0;
        let mut prev_completion = -1.0;
        for end in [2.0, 5.0, 10.0, 20.0, 35.0, 40.0] {
            let partial: Vec<TracePoint> = trace.iter().cloned().filter(|p| p.t <= end).collect();
            let ls = live_score(&partial, 40.0, end, SessionKind::Profile).expect("live");
            assert!(ls.total.is_finite() && (0.0..=100.0).contains(&ls.total));
            assert!(ls.completion >= prev_completion, "completion dropped at {end}");
            assert!(ls.total >= prev_total, "total dropped at {end}: {prev_total} -> {}", ls.total);
            assert_eq!(ls.elapsed_s, end);
            assert_eq!(ls.planned_s, 40.0);
            assert_eq!(ls.trend, 0.0);
            assert_eq!(ls.samples, partial.len() as u32);
            prev_total = ls.total;
            prev_completion = ls.completion;
        }
        assert_eq!(prev_total, 100.0);
        assert_eq!(prev_completion, 15.0);

        let ls = live_score(&trace, f64::NAN, 999.0, SessionKind::Profile).unwrap();
        assert_eq!(ls.planned_s, 1.0);
        assert_eq!(ls.elapsed_s, 1.0);
        assert!(ls.total.is_finite() && !ls.grade.is_empty());
        let ls = live_score(&trace, f64::INFINITY, 10.0, SessionKind::Curve).unwrap();
        assert!(ls.planned_s.is_finite() && ls.total.is_finite() && ls.elapsed_s.is_finite());
    }

    #[test]
    fn extraction_band_is_time_weighted_and_metrics_are_consistent() {
        let mut trace = Vec::new();
        for i in 0..=10 {
            trace.push(TracePoint { t: i as f64, target_f: 450.0, actual_f: 400.0 });
        }
        for i in 11..=20 {
            trace.push(TracePoint { t: i as f64, target_f: 450.0, actual_f: 500.0 });
        }
        let m = compute_metrics(&trace, 20.0);
        assert!((m.extraction_pct - 50.0).abs() < 1e-9, "extraction {}", m.extraction_pct);
        assert!((m.avg_temp_f - (8.0 * 400.0 + 10.0 * 500.0) / 18.0).abs() < 1e-9, "avg {}", m.avg_temp_f);
        assert_eq!(m.min_temp_f, 400.0);
        assert_eq!(m.max_temp_f, 500.0);
        assert_eq!(m.duration_s, 20.0);
        assert_eq!(m.completion_pct, 100.0);
        assert_eq!(m.samples, 21);
        let s = score_session(&trace, 20.0, SessionKind::Profile);
        assert_eq!(s.extraction, 7.5);
        let edge = [
            TracePoint { t: 0.0, target_f: 430.0, actual_f: 430.0 },
            TracePoint { t: 10.0, target_f: 560.0, actual_f: 560.0 },
        ];
        assert!((compute_metrics(&edge, 10.0).extraction_pct - 100.0).abs() < 1e-9);
        let outside = [
            TracePoint { t: 0.0, target_f: 400.0, actual_f: 400.0 },
            TracePoint { t: 10.0, target_f: 400.0, actual_f: 400.0 },
        ];
        assert_eq!(compute_metrics(&outside, 10.0).extraction_pct, 0.0);
        let instant = [TracePoint { t: 5.0, target_f: 450.0, actual_f: 450.0 }; 4];
        assert_eq!(compute_metrics(&instant, 10.0).extraction_pct, 0.0);
    }
}
