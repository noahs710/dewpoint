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
    pub pull_f: f64,
    pub samples: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ScoreBreakdown {
    pub draw_estimate: Option<DrawEstimate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<MeasuredSessionQuality>,
    pub total: f64,
    pub grade: String,
    pub xp: u32,
    pub stability: f64,
    /// Legacy pre-v2 precision component, retained only so old records stay readable.
    pub precision: f64,
    pub extraction: f64,
    pub completion: f64,
    pub smoothness: f64,
    pub consistency: f64,
    pub pull: f64,
    pub scoring_version: u32,
    pub tags: Vec<String>,
    pub summary: String,
    pub metrics: SessionMetrics,
}

/// Live projection of a session's score while it is still heating.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct LiveScore {
    #[serde(default)]
    pub draw_estimate: Option<DrawEstimate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement: Option<MeasuredSessionQuality>,
    pub total: f64,
    pub grade: String,
    pub xp: u32,
    pub trend: f64,
    pub stability: f64,
    pub precision: f64,
    pub extraction: f64,
    pub completion: f64,
    pub smoothness: f64,
    #[serde(default)]
    pub consistency: f64,
    #[serde(default)]
    pub pull: f64,
    #[serde(default)]
    pub scoring_version: u32,
    pub stability_f: f64,
    pub mean_abs_error_f: f64,
    #[serde(default)]
    pub pull_f: f64,
    pub extraction_pct: f64,
    pub elapsed_s: f64,
    pub planned_s: f64,
    pub samples: u32,
}

/// V3 measurements describe the recorded device telemetry, not the user,
/// material, vapor, inhalation, or extraction. Missing observations remain
/// None; zero is only meaningful for an actually measured quantity.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MeasuredSessionQuality {
    /// Optional playful grade of the device's measured target tracking, never
    /// a rating of the user, material, vapor or extraction. Legacy records lack it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thermal_grade: Option<ThermalGrade>,
    pub valid_samples: u32,
    /// Span between first and last admitted temperature samples. Does not
    /// imply that every interval in the span was observed.
    pub observed_window_s: Option<f64>,
    /// Sum of consecutive admitted intervals at most two seconds long.
    pub covered_s: Option<f64>,
    pub coverage_pct: Option<f64>,
    pub avg_temp_f: Option<f64>,
    pub min_temp_f: Option<f64>,
    pub max_temp_f: Option<f64>,
    pub mean_abs_error_f: Option<f64>,
    /// Population standard deviation of recorded error (actual - target).
    pub stability_f: Option<f64>,
    /// Percent of recorded, admitted samples within +/- 10 F of their target.
    /// Not continuous time in a band or any measure of substance consumed.
    pub target_tracking_pct: Option<f64>,
    pub overshoot_f: Option<f64>,
    /// Aligned, finite nonnegative reported power observations only. No
    /// wattage, draw, or material inference is made.
    pub reported_power_samples: u32,
    /// Last explicitly observed active device timer; not trace span or guessed.
    pub observed_elapsed_s: Option<f64>,
    /// Recorded requested plan, rather than a measured physical result.
    pub planned_s: Option<f64>,
    pub planned_elapsed_pct: Option<f64>,
}

/// Device-controller target tracking only. It awards no XP or other benefit.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThermalGrade {
    /// 0–100 points, based exclusively on post-warm-up tracking errors.
    pub total: f64,
    pub grade: ThermalLetterGrade,
}

impl ThermalGrade {
    /// Imported or stale data must not render a letter inconsistent with its score.
    pub fn valid(self) -> bool {
        self.total.is_finite() && (0.0..=100.).contains(&self.total)
            && self.grade == ThermalLetterGrade::from_total(self.total)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThermalLetterGrade {
    #[serde(rename = "S+")]
    SPlus,
    S,
    A,
    B,
    C,
    D,
}

impl ThermalLetterGrade {
    fn from_total(total: f64) -> Self {
        if total == 100. { Self::SPlus }
        else if total >= 90. { Self::S }
        else if total >= 80. { Self::A }
        else if total >= 65. { Self::B }
        else if total >= 45. { Self::C }
        else { Self::D }
    }
}

impl std::fmt::Display for ThermalLetterGrade {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SPlus => "S+",
            Self::S => "S",
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
        })
    }
}

const THERMAL_GRADE_MIN_SAMPLES: usize = 8;
const THERMAL_GRADE_MIN_WINDOW_S: f64 = 4.0;
const THERMAL_GRADE_MIN_COVERAGE: f64 = 0.8;
const THERMAL_GRADE_TRACKING_BAND_F: f64 = 10.0;

/// The initial under-target warm-up is not penalized. Once an observation
/// enters the band from below (or begins above it), all subsequent observed
/// targets count, including changes. Never re-arm the warm-up exemption.
#[derive(Default)]
struct ThermalAccumulator {
    first: Option<f64>,
    last: Option<f64>,
    previous: Option<TracePoint>,
    samples: usize,
    covered: f64,
    // Time-weighted bounded error beyond the tolerance, plus worst observed
    // excess, so a dense burst of samples cannot drown out a real deviation.
    penalty_integral: f64,
    worst_penalty: f64,
}

impl ThermalAccumulator {
    fn gap(&mut self) {
        self.previous = None;
    }

    fn observe(&mut self, p: TracePoint) {
        let error = p.actual_f - p.target_f;
        if self.first.is_none() {
            if error < -THERMAL_GRADE_TRACKING_BAND_F {
                return;
            }
            self.first = Some(p.t);
        }
        // A 10 F tolerance means ordinary measurement variation is not a
        // penalty; larger deviations gradually reduce the tracking grade.
        let penalty = |error: f64| ((error.abs() - THERMAL_GRADE_TRACKING_BAND_F).max(0.) / 60.).min(1.);
        let loss = penalty(error);
        self.worst_penalty = self.worst_penalty.max(loss);
        if let Some(prev) = self.previous {
            let dt = p.t - prev.t;
            if dt <= COVERAGE_MAX_GAP_S {
                self.covered += dt;
                self.penalty_integral += dt * (loss + penalty(prev.actual_f - prev.target_f)) / 2.;
            }
        }
        self.previous = Some(p);
        self.last = Some(p.t);
        self.samples += 1;
    }

    fn finish(&self, whole_coverage: Option<f64>) -> Option<ThermalGrade> {
        let window = self.last? - self.first?;
        let coverage = self.covered / window;
        if self.samples < THERMAL_GRADE_MIN_SAMPLES
            || self.covered < THERMAL_GRADE_MIN_WINDOW_S
            || coverage < THERMAL_GRADE_MIN_COVERAGE
            || whole_coverage? < THERMAL_GRADE_MIN_COVERAGE * 100.
        {
            return None;
        }
        // S+ is attainable without any deviation outside the deadband.
        // Missing intervals cannot certify perfect tracking. No positive
        // reward for elapsed duration, temperature, power or number of samples.
        let perfect_coverage = coverage >= 1. - 1e-9 && whole_coverage? >= 100. - 1e-7;
        let mean = self.penalty_integral / self.covered;
        let total = (100. * (1. - 0.75 * mean - 0.25 * self.worst_penalty)).clamp(0., 100.);
        let total = if perfect_coverage && self.worst_penalty == 0. { 100. } else { total.min(99.) };
        let grade = ThermalLetterGrade::from_total(total);
        Some(ThermalGrade { total, grade })
    }
}

impl MeasuredSessionQuality {
    pub(crate) fn finite(&self) -> bool {
        self.thermal_grade.is_none_or(ThermalGrade::valid)
            && [self.observed_window_s, self.covered_s, self.coverage_pct, self.avg_temp_f,
            self.min_temp_f, self.max_temp_f, self.mean_abs_error_f, self.stability_f,
            self.target_tracking_pct, self.overshoot_f, self.observed_elapsed_s,
            self.planned_s, self.planned_elapsed_pct].into_iter().flatten().all(f64::is_finite)
    }
}

const COVERAGE_MAX_GAP_S: f64 = 2.0;

pub fn measure_session(trace: &[TracePoint], power: &[Option<f64>], planned_s: f64, active_s: Option<f64>) -> MeasuredSessionQuality {
    let planned_s = (planned_s.is_finite() && planned_s > 0.5 && planned_s <= MAX_TRACE_T).then_some(planned_s);
    let observed_elapsed_s = active_s.filter(|t| t.is_finite() && (0.0..=MAX_TRACE_T).contains(t));
    let mut m = MeasuredSessionQuality {
        planned_s, observed_elapsed_s,
        planned_elapsed_pct: observed_elapsed_s.zip(planned_s).map(|(elapsed, planned)| elapsed / planned * 100.0),
        ..Default::default()
    };
    let mut accepted = Vec::new();
    let mut previous_t: Option<f64> = None;
    let mut last_accepted: Option<f64> = None;
    let mut covered_s = 0.0;
    let mut thermal = ThermalAccumulator::default();
    for (i, p) in trace.iter().enumerate() {
        // Reject, do not clamp or reorder missing or impossible data. A gap,
        // invalid record or duplicate cannot bridge two observed intervals.
        if !p.t.is_finite() || !(0.0..=MAX_TRACE_T).contains(&p.t)
            || !p.actual_f.is_finite() || !(0.0..=1000.0).contains(&p.actual_f)
            || !p.target_f.is_finite()
            || !(crate::fields::SAFE_TEMP_MIN_F..=crate::fields::SAFE_TEMP_MAX_F).contains(&p.target_f)
            || last_accepted.is_some_and(|t| p.t <= t)
        {
            previous_t = None;
            thermal.gap();
            continue;
        }
        if let Some(dt) = previous_t.map(|t| p.t - t).filter(|dt| *dt <= COVERAGE_MAX_GAP_S) {
            covered_s += dt;
        }
        previous_t = Some(p.t);
        last_accepted = Some(p.t);
        if power.len() == trace.len() && power[i].is_some_and(|v| v.is_finite() && v >= 0.) {
            m.reported_power_samples = m.reported_power_samples.saturating_add(1);
        }
        thermal.observe(*p);
        accepted.push(p);
    }
    m.valid_samples = u32::try_from(accepted.len()).unwrap_or(u32::MAX);
    if accepted.is_empty() {
        return m;
    }
    let actuals = accepted.iter().map(|p| p.actual_f).collect::<Vec<_>>();
    let errors = accepted.iter().map(|p| p.actual_f - p.target_f).collect::<Vec<_>>();
    m.avg_temp_f = Some(mean(&actuals));
    m.min_temp_f = actuals.iter().copied().reduce(f64::min);
    m.max_temp_f = actuals.iter().copied().reduce(f64::max);
    m.overshoot_f = errors.iter().copied().reduce(f64::max).map(|v| v.max(0.));
    if accepted.len() >= 2 {
        let window = accepted.last().unwrap().t - accepted.first().unwrap().t;
        if window > 0. {
            m.observed_window_s = Some(window);
            m.covered_s = Some(covered_s);
            m.coverage_pct = Some((covered_s / window * 100.).clamp(0., 100.));
        }
        m.mean_abs_error_f = Some(mean(&errors.iter().map(|v| v.abs()).collect::<Vec<_>>()));
        m.stability_f = Some(stddev(&errors, mean(&errors)));
        m.target_tracking_pct = Some(100. * errors.iter().filter(|v| v.abs() <= 10.).count() as f64 / errors.len() as f64);
    }
    m.thermal_grade = thermal.finish(m.coverage_pct);
    m
}

/// New recording: no skill/vapor score, no points or XP, no consumption
/// estimate. Legacy fields are compatibility placeholders, never results.
pub(crate) fn measured_recording(trace: &[TracePoint], power: &[Option<f64>], planned_s: f64, active_s: Option<f64>) -> ScoreBreakdown {
    let m = measure_session(trace, power, planned_s, active_s);
    let metrics = SessionMetrics {
        duration_s: m.observed_elapsed_s.or(m.observed_window_s).unwrap_or(0.),
        planned_duration_s: m.planned_s.unwrap_or(0.),
        avg_temp_f: m.avg_temp_f.unwrap_or(0.),
        min_temp_f: m.min_temp_f.unwrap_or(0.),
        max_temp_f: m.max_temp_f.unwrap_or(0.),
        mean_abs_error_f: m.mean_abs_error_f.unwrap_or(0.),
        stability_f: m.stability_f.unwrap_or(0.),
        stable_pct: m.target_tracking_pct.unwrap_or(0.),
        overshoot_f: m.overshoot_f.unwrap_or(0.),
        samples: m.valid_samples,
        ..Default::default()
    };
    let summary = if m.valid_samples == 0 {
        "No valid temperature telemetry was recorded. No consumption or user score is measured."
    } else {
        "Recorded device telemetry only. No consumption or user score is measured."
    }.into();
    ScoreBreakdown {
        measurement: Some(m), scoring_version: SCORING_VERSION, grade: "-".into(),
        summary, metrics, ..Default::default()
    }
}

pub(crate) fn live_measurement(trace: &[TracePoint], power: &[Option<f64>], planned_s: f64, active_s: Option<f64>) -> LiveScore {
    let m = measure_session(trace, power, planned_s, active_s);
    LiveScore {
        measurement: Some(m), scoring_version: SCORING_VERSION, grade: "-".into(),
        elapsed_s: m.observed_elapsed_s.unwrap_or(0.),
        planned_s: m.planned_s.unwrap_or(0.),
        samples: m.valid_samples,
        stability_f: m.stability_f.unwrap_or(0.),
        mean_abs_error_f: m.mean_abs_error_f.unwrap_or(0.),
        ..Default::default()
    }
}

/// Legacy v2 compatibility helper for historical algorithm fixtures.
/// Do not use for new device sessions. Completion is scaled by how much of the planned duration has actually elapsed, so the projected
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
        measurement: None,
        total: breakdown.total,
        grade: breakdown.grade,
        xp: breakdown.xp,
        trend: 0.0,
        stability: breakdown.stability,
        precision: breakdown.precision,
        extraction: breakdown.extraction,
        completion: breakdown.completion,
        smoothness: breakdown.smoothness,
        consistency: breakdown.consistency,
        pull: breakdown.pull,
        scoring_version: breakdown.scoring_version,
        stability_f: breakdown.metrics.stability_f,
        mean_abs_error_f: breakdown.metrics.mean_abs_error_f,
        pull_f: breakdown.metrics.pull_f,
        extraction_pct: breakdown.metrics.extraction_pct,
        elapsed_s: elapsed_s.clamp(0.0, planned),
        planned_s: planned,
        samples: sorted.len() as u32,
    })
}

pub const EXTRACTION_LOW_F: f64 = 430.0;
pub const EXTRACTION_HIGH_F: f64 = 590.0;

pub const SCORING_VERSION: u32 = 3;
const LEGACY_SCORING_VERSION: u32 = 2;
pub const CONSISTENCY_MAX: f64 = 45.0;
pub const PULL_MAX: f64 = 25.0;
pub const STABILITY_MAX: f64 = 5.0;
pub const EXTRACTION_MAX: f64 = 10.0;
pub const COMPLETION_MAX: f64 = 10.0;
pub const SMOOTHNESS_MAX: f64 = 5.0;

const CONSISTENCY_SPREAD_F: f64 = 26.0;
const DRAW_CONSISTENCY_FLOOR: f64 = 0.35;
const PULL_CURVE_F: f64 = 8.0;
const COMPLETION_FLOOR: f64 = 0.35;
const OVERSHOOT_SMOOTH_F: f64 = 40.0;
const JITTER_SMOOTH_F: f64 = 22.0;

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
    // Under-target cooling only counts as pull while the chamber is warm enough to make vapor.
    let pull_f = mean(
        &steady
            .iter()
            .filter(|p| p.actual_f >= EXTRACTION_LOW_F)
            .map(|p| (p.target_f - p.actual_f).max(0.0))
            .collect::<Vec<_>>(),
    );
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
        pull_f,
        samples: sorted.len() as u32,
    }
}

/// Explicit legacy v2 compatibility/historical fixture calculation. New recordings use measured_recording.
pub fn score_session(trace: &[TracePoint], planned_duration_s: f64, kind: SessionKind) -> ScoreBreakdown {
    score_with_draw(trace, planned_duration_s, kind, None)
}

/// Legacy v2 compatibility only; new sessions never infer draw events.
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
            measurement: None,
            total: 0.0,
            grade: "D".into(),
            xp: 0,
            stability: 0.0,
            precision: 0.0,
            extraction: 0.0,
            completion: 0.0,
            smoothness: 0.0,
            consistency: 0.0,
            pull: 0.0,
            scoring_version: LEGACY_SCORING_VERSION,
            tags: Vec::new(),
            summary: "No telemetry was captured for this session.".into(),
            metrics: m,
        };
    }

    // Stability: a small guard for temperature spread (std dev in degrees F).
    let consistency_shape = (-(m.stability_f / CONSISTENCY_SPREAD_F).powi(2)).exp();
    let stability = round1((STABILITY_MAX * consistency_shape).clamp(0.0, STABILITY_MAX));
    // Cloud pull: under-target cooling is the pull signal. Reward harder pulls up to a cap;
    // overshoot above target earns nothing here and is still handled by smoothness.
    let pull = round1((PULL_MAX * (1.0 - (-m.pull_f / PULL_CURVE_F).exp())).clamp(0.0, PULL_MAX));
    // Consistency is the main score. Prefer measured draw consistency; without power data,
    // use temperature tracking consistency. A steady 2-8 F spread should still score well
    // instead of collapsing, and a noisy draw estimate keeps a small baseline.
    let temp_consistency = consistency_shape;
    let draw_consistency = draw
        .map(|d| if d.consistency_pct.is_finite() {
            DRAW_CONSISTENCY_FLOOR
                + (1.0 - DRAW_CONSISTENCY_FLOOR) * (d.consistency_pct / 100.0).clamp(0.0, 1.0)
        } else { 0.0 })
        .unwrap_or(temp_consistency);
    let consistency = round1((CONSISTENCY_MAX * draw_consistency).clamp(0.0, CONSISTENCY_MAX));
    // Extraction: scaled by time spent in the vaporization band.
    let extraction = round1((EXTRACTION_MAX * (m.extraction_pct.clamp(0.0, 100.0) / 100.0)).clamp(0.0, EXTRACTION_MAX));
    // Completion: rewards finishing the plan without crushing short real sessions.
    let completion_ratio = m.completion_pct.clamp(0.0, 100.0) / 100.0;
    let completion = round1((COMPLETION_MAX
        * (COMPLETION_FLOOR + (1.0 - COMPLETION_FLOOR) * completion_ratio.sqrt()))
        .clamp(0.0, COMPLETION_MAX));
    // Smoothness: small penalty for overshoot and zig-zag jitter.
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
    let smoothness = round1((SMOOTHNESS_MAX * (-(overshoot_pen / OVERSHOOT_SMOOTH_F + jitter / JITTER_SMOOTH_F)).exp()).clamp(0.0, SMOOTHNESS_MAX));

    let total = round1((consistency + pull + stability + extraction + completion + smoothness).clamp(0.0, 100.0));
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
    if m.pull_f >= 12.0 && m.samples >= 5 {
        push("Big Pull");
    }
    if m.completion_pct >= 98.0 {
        push("Full Extraction");
    }
    tags.truncate(5);

    let consistency_pct = if CONSISTENCY_MAX > 0.0 { consistency / CONSISTENCY_MAX * 100.0 } else { 0.0 };
    let summary = format!(
        "{} · held {:.0}°F on average with {:.1}°F pull dip and {:.0}% consistency, {:.0}% of the session in the vapor band.",
        grade_title(&grade), m.avg_temp_f, m.pull_f, consistency_pct, m.extraction_pct
    );

    ScoreBreakdown {
        draw_estimate: draw,
        measurement: None,
        total,
        grade,
        xp,
        stability,
        precision: 0.0,
        extraction,
        completion,
        smoothness,
        consistency,
        pull,
        scoring_version: LEGACY_SCORING_VERSION,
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
mod measured_tests {
    use super::*;

    fn sample(t: f64, actual_f: f64) -> TracePoint {
        TracePoint { t, actual_f, target_f: 500. }
    }

    #[test]
    fn measured_empty_and_single_samples_do_not_fabricate_coverage_or_timer() {
        let m = measure_session(&[], &[], f64::NAN, None);
        assert_eq!(m, MeasuredSessionQuality::default());
        let single = measure_session(&[sample(2., 500.)], &[Some(0.)], 60., Some(0.));
        assert_eq!(single.valid_samples, 1);
        assert_eq!(single.reported_power_samples, 1);
        assert_eq!(single.avg_temp_f, Some(500.));
        assert_eq!(single.coverage_pct, None);
        assert_eq!(single.target_tracking_pct, None);
        assert_eq!(single.planned_elapsed_pct, Some(0.));
    }

    #[test]
    fn measured_gaps_and_invalid_samples_are_not_covered() {
        let points = [sample(0., 500.), sample(1., 518.), sample(2., f64::NAN),
            sample(3., 490.), sample(10., 500.), sample(11., 500.),
            sample(11., 530.), sample(9., 530.)];
        let power = [Some(0.), None, Some(2.), Some(-1.), Some(1.), Some(1.), Some(1.), Some(1.)];
        let m = measure_session(&points, &power, 60., Some(30.));
        assert_eq!(m.valid_samples, 5);
        assert_eq!(m.reported_power_samples, 3);
        assert_eq!(m.observed_window_s, Some(11.));
        assert_eq!(m.covered_s, Some(2.));
        assert!((m.coverage_pct.unwrap() - 200. / 11.).abs() < 1e-9);
        assert_eq!(m.target_tracking_pct, Some(80.));
        assert_eq!(m.mean_abs_error_f, Some(5.6));
        assert_eq!(m.overshoot_f, Some(18.));
        assert_eq!(m.planned_elapsed_pct, Some(50.));
        assert_eq!(measure_session(&points, &power[..1], 60., None).reported_power_samples, 0);
    }

    #[test]
    fn implausible_temperature_samples_are_not_admitted_or_counted() {
        let m = measure_session(&[sample(0., -1.), sample(1., 500.), sample(2., 2000.)],
            &[Some(1.), Some(1.), Some(1.)], 60., None);
        assert_eq!(m.valid_samples, 1);
        assert_eq!(m.reported_power_samples, 1);
        assert_eq!(m.avg_temp_f, Some(500.));
        assert_eq!(m.coverage_pct, None);
    }

    #[test]
    fn forged_or_out_of_range_thermal_grade_is_not_valid() {
        assert!(ThermalGrade { total:100., grade:ThermalLetterGrade::SPlus }.valid());
        assert!(ThermalGrade { total:90., grade:ThermalLetterGrade::S }.valid());
        assert!(!ThermalGrade { total:99., grade:ThermalLetterGrade::SPlus }.valid());
        assert!(!ThermalGrade { total:0., grade:ThermalLetterGrade::SPlus }.valid());
        assert!(!ThermalGrade { total:f64::NAN, grade:ThermalLetterGrade::D }.valid());
        assert!(!ThermalGrade { total:101., grade:ThermalLetterGrade::S }.valid());
    }

    #[test]
    fn thermal_grade_is_forgiving_and_perfect_after_initial_warmup() {
        let mut points = vec![sample(0., 70.), sample(1., 200.), sample(2., 400.), sample(3., 485.)];
        points.extend((4..=13).map(|i| sample(f64::from(i), if i % 2 == 0 { 490. } else { 510. })));
        let measured = measure_session(&points, &[], 60., None);
        assert_eq!(measured.thermal_grade, Some(ThermalGrade { total: 100., grade: ThermalLetterGrade::SPlus }));
        assert!(measured.mean_abs_error_f.unwrap() > 50., "raw measurements still include warmup");
        let scored = measured_recording(&points, &[], 60., Some(60.));
        assert_eq!(scored.measurement.unwrap().thermal_grade, measured.thermal_grade);
        assert_eq!(scored.xp, 0);
        assert_eq!(scored.grade, "-");
        assert_eq!(scored.total, 0.);
        assert_eq!(serde_json::to_value(ThermalLetterGrade::SPlus).unwrap(), "S+");
    }

    #[test]
    fn thermal_grade_is_based_on_relative_tracking_not_time_or_temperature() {
        let trace = |target: f64, samples: u32, dt: f64| {
            (0..samples).map(|i| TracePoint {
                t: f64::from(i) * dt, target_f: target,
                actual_f: target + 15.,
            }).collect::<Vec<_>>()
        };
        let low = measure_session(&trace(400., 9, 0.5), &[], 60., Some(8.)).thermal_grade.unwrap();
        let high = measure_session(&trace(550., 40, 1.), &[], 180., Some(175.)).thermal_grade.unwrap();
        assert_eq!(low, high);
        assert_eq!(low.grade, ThermalLetterGrade::S);
        assert!((90.0..100.0).contains(&low.total));
        let changed_timers = measure_session(&trace(400., 9, 0.5), &[Some(10.); 9], 180., Some(180.));
        assert_eq!(changed_timers.thermal_grade, Some(low));
    }

    #[test]
    fn thermal_grade_withholds_insufficient_and_sparse_data_and_penalizes_noise() {
        let one = [sample(0., 500.)];
        assert_eq!(measure_session(&one, &[], 60., None).thermal_grade, None);
        let never_ready = (0..20).map(|i| sample(f64::from(i), 350.)).collect::<Vec<_>>();
        assert_eq!(measure_session(&never_ready, &[], 60., None).thermal_grade, None);
        let sparse = (0..20).map(|i| sample(f64::from(i) * 3., 500.)).collect::<Vec<_>>();
        assert_eq!(measure_session(&sparse, &[], 60., None).thermal_grade, None);
        let burst = (0..20).map(|i| sample(f64::from(i) * 0.1, 500.)).collect::<Vec<_>>();
        assert_eq!(measure_session(&burst, &[], 60., None).thermal_grade, None);
        let noisy = (0..20).map(|i| sample(f64::from(i), if i % 2 == 0 { 455. } else { 550. })).collect::<Vec<_>>();
        let grade = measure_session(&noisy, &[], 60., None).thermal_grade.unwrap();
        assert!(grade.total < 65. && grade.total >= 0.);
        let mut incomplete = (0..20).map(|i| sample(f64::from(i), 500.)).collect::<Vec<_>>();
        incomplete[10].actual_f = f64::NAN;
        let grade = measure_session(&incomplete, &[], 60., None).thermal_grade.unwrap();
        assert_ne!(grade.grade, ThermalLetterGrade::SPlus);
    }

    #[test]
    fn thermal_grade_does_not_rearm_on_curve_target_change_or_ignore_overshoot() {
        let ideal = (0..12).map(|i| sample(f64::from(i), 500.)).collect::<Vec<_>>();
        let mut shifted = ideal.clone();
        shifted[6..].iter_mut().for_each(|p| p.target_f = 550.);
        let grade = measure_session(&shifted, &[], 60., None).thermal_grade.unwrap();
        assert!(grade.total < 80.);
        let high = (0..12).map(|i| sample(f64::from(i), 575.)).collect::<Vec<_>>();
        assert!(measure_session(&high, &[], 60., None).thermal_grade.unwrap().total < 60.);
    }

    #[test]
    fn thermal_grade_is_optional_on_legacy_v3_and_roundtrips_when_present() {
        let old = serde_json::json!({"valid_samples":8,"coverage_pct":100.0,"target_tracking_pct":100.0});
        let m: MeasuredSessionQuality = serde_json::from_value(old).unwrap();
        assert_eq!(m.thermal_grade, None);
        assert!(serde_json::to_value(m).unwrap().get("thermal_grade").is_none());
        let trace = (0..10).map(|i| sample(f64::from(i), 500.)).collect::<Vec<_>>();
        let measured = measure_session(&trace, &[], 60., None);
        let back: MeasuredSessionQuality = serde_json::from_str(&serde_json::to_string(&measured).unwrap()).unwrap();
        assert_eq!(back, measured);
    }

    #[test]
    fn measured_perfect_or_hot_trace_does_not_award_extraction_draw_or_xp() {
        let full = [sample(0., 500.), sample(1., 500.), sample(2., 500.)];
        let scored = measured_recording(&full, &[Some(1.), Some(2.), Some(1.)], 60., Some(60.));
        let live = live_measurement(&full, &[], 60., Some(60.));
        assert_eq!(scored.scoring_version, SCORING_VERSION);
        assert_eq!((scored.total, scored.grade.as_str(), scored.xp), (0., "-", 0));
        assert_eq!((scored.extraction, scored.completion, scored.pull), (0., 0., 0.));
        assert!(scored.tags.is_empty() && scored.draw_estimate.is_none());
        assert_eq!(scored.measurement.unwrap().target_tracking_pct, Some(100.));
        assert_eq!(scored.measurement.unwrap().planned_elapsed_pct, Some(100.));
        assert_eq!((live.total, live.grade.as_str(), live.xp), (0., "-", 0));
        assert!(live.draw_estimate.is_none());
        let back: ScoreBreakdown = serde_json::from_str(&serde_json::to_string(&scored).unwrap()).unwrap();
        assert_eq!(back, scored);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::LEGACY_SCORING_VERSION as SCORING_VERSION;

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
    fn consistent_pull_gets_s_plus_and_flat_no_pull_is_b() {
        let trace = flat_trace(45.0, 500.0, |_| 465.0);
        let s = score_session(&trace, 45.0, SessionKind::Profile);
        assert_eq!(s.grade, "S+", "{s:?}");
        assert!(s.total >= 95.0);
        assert_eq!(s.scoring_version, SCORING_VERSION);
        assert_eq!(s.precision, 0.0);
        assert_eq!(s.consistency, 45.0);
        assert!(s.metrics.pull_f >= 34.9 && s.metrics.pull_f <= 35.1);
        assert!(s.pull >= 24.6 && s.pull <= 24.8, "pull {}", s.pull);
        assert!(s.metrics.stability_f < 1.0);
        assert!(s.tags.iter().any(|t| t == "Steady Hand"));
        assert!(s.tags.iter().any(|t| t == "Big Pull"));
        assert!(s.tags.iter().any(|t| t == "Full Extraction"));
        assert!(s.summary.contains("35.0°F pull dip") && s.summary.contains("100% consistency"), "{}", s.summary);
        assert_eq!(s.xp, s.total.round() as u32);

        let flat = score_session(&flat_trace(45.0, 490.0, |_| 490.0), 45.0, SessionKind::Profile);
        assert_eq!(flat.total, 75.0, "{flat:?}");
        assert_eq!(flat.grade, "B");
        assert_eq!(flat.pull, 0.0);
        assert_eq!(flat.consistency, 45.0);
        assert_eq!(flat.stability, 5.0);
        assert_eq!(flat.smoothness, 5.0);
    }

    #[test]
    fn harder_consistent_pull_improves_score_and_overshoot_earns_no_pull() {
        let calm = score_session(&flat_trace(40.0, 500.0, |_| 500.0), 40.0, SessionKind::Profile);
        let moderate = score_session(&flat_trace(40.0, 500.0, |_| 490.0), 40.0, SessionKind::Profile);
        let strong = score_session(&flat_trace(40.0, 500.0, |_| 470.0), 40.0, SessionKind::Profile);
        assert_eq!(calm.pull, 0.0);
        assert!(moderate.pull > calm.pull && strong.pull > moderate.pull);
        assert!(moderate.total > calm.total + 10.0, "{} vs {}", moderate.total, calm.total);
        assert!(strong.total > moderate.total + 4.0, "{} vs {}", strong.total, moderate.total);
        assert_eq!(moderate.grade, "S");
        assert_eq!(strong.grade, "S+");
        assert_eq!(calm.grade, "B");

        let over = score_session(&flat_trace(40.0, 500.0, |_| 540.0), 40.0, SessionKind::Profile);
        assert_eq!(over.pull, 0.0, "{over:?}");
        assert_eq!(over.metrics.pull_f, 0.0);
        assert!(over.total < moderate.total);

        let cold = score_session(&flat_trace(40.0, 500.0, |_| 400.0), 40.0, SessionKind::Profile);
        assert_eq!(cold.pull, 0.0, "below-band cooling is not vapor pull");
        assert_eq!(cold.metrics.pull_f, 0.0);
    }

    #[test]
    fn consistency_is_the_main_score_and_draw_rhythm_dominates() {
        assert_eq!(SCORING_VERSION, 2);
        assert_eq!(CONSISTENCY_MAX + PULL_MAX + STABILITY_MAX + EXTRACTION_MAX + COMPLETION_MAX + SMOOTHNESS_MAX, 100.0);
        assert!(CONSISTENCY_MAX > PULL_MAX && PULL_MAX > EXTRACTION_MAX);
        let trace = flat_trace(40.0, 500.0, |_| 470.0);
        let hi = score_with_draw(&trace, 40.0, SessionKind::Profile, Some(DrawEstimate { events: 3, consistency_pct: 95.0 }));
        let lo = score_with_draw(&trace, 40.0, SessionKind::Profile, Some(DrawEstimate { events: 3, consistency_pct: 45.0 }));
        assert_eq!(hi.consistency, 43.5);
        assert_eq!(lo.consistency, 28.9);
        assert!((hi.total - lo.total - 14.6).abs() < 0.11, "{} vs {}", hi.total, lo.total);
        assert!(hi.total > lo.total + 10.0);
        assert_eq!(hi.pull, lo.pull);
        let thermal = score_session(&trace, 40.0, SessionKind::Profile);
        assert_eq!(thermal.consistency, 45.0, "steady cooling fallback");
        assert!(thermal.total > lo.total + 10.0);
        let very_low = score_with_draw(&trace, 40.0, SessionKind::Profile, Some(DrawEstimate { events: 1, consistency_pct: 0.0 }));
        assert_eq!(very_low.consistency, 15.7, "noisy draw keeps a small baseline");
    }

    #[test]
    fn inconsistent_tracking_loses_consistency_more_than_steady_pull() {
        let steady = score_session(&flat_trace(40.0, 500.0, |_| 480.0), 40.0, SessionKind::Profile);
        let wobble = score_session(&flat_trace(40.0, 500.0, |t| if t as i64 % 2 == 0 { 460.0 } else { 500.0 }), 40.0, SessionKind::Profile);
        assert_eq!(steady.consistency, 45.0);
        assert!(wobble.metrics.stability_f > 15.0, "spread {}", wobble.metrics.stability_f);
        let expected = (45.0 * (-(wobble.metrics.stability_f / 26.0).powi(2)).exp() * 10.0).round() / 10.0;
        assert_eq!(wobble.consistency, expected);
        assert!(wobble.consistency < 30.0, "{}", wobble.consistency);
        assert!(wobble.total < steady.total - 20.0, "{} vs {}", wobble.total, steady.total);
    }

    #[test]
    fn sloppy_short_session_scores_low() {
        let trace = flat_trace(12.0, 540.0, |t| 540.0 + (t * 2.1).sin() * 45.0 + t * 1.5);
        let s = score_session(&trace, 60.0, SessionKind::Profile);
        assert!(s.total < 72.0, "{s:?}");
        assert!(matches!(s.grade.as_str(), "C" | "D"));
        assert!(s.completion >= 5.0 && s.completion < 7.0, "completion {}", s.completion);
    }

    #[test]
    fn intentional_target_changes_preserve_stability_and_smoothness() {
        let trace: Vec<_> = (0..=30).map(|i| {
            let target_f = 480. + (i as f64 * 0.4).sin() * 30.;
            TracePoint { t: i as f64, target_f, actual_f: target_f }
        }).collect();
        let score = score_session(&trace, 30., SessionKind::Curve);
        assert_eq!(score.stability, 5.);
        assert_eq!(score.smoothness, 5.);
        assert_eq!(score.total, 75.);
        assert_eq!(live_score(&trace, 30., 10., SessionKind::Curve).unwrap().completion, 7.3);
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
        let trace = flat_trace(50.0, 500.0, |_| 465.0);
        let c = score_session(&trace, 50.0, SessionKind::Curve);
        assert!(c.tags.iter().any(|t| t == "Curve Wizard"));
        let p = score_session(&trace, 50.0, SessionKind::Profile);
        assert!(!p.tags.iter().any(|t| t == "Curve Wizard"));
    }

    #[test]
    fn live_score_projects_and_grows_with_completion() {
        // Short partial trace of a steady 40 s session stopped at 10 s.
        let mut partial = flat_trace(10.0, 490.0, |_| 488.0);
        let early = live_score(&partial, 40.0, 10.0, SessionKind::Profile).expect("live score");
        assert!(early.total > 55.0 && early.total < 95.0, "early {}", early.total);
        assert!(early.completion < 10.0, "early completion {}", early.completion);
        // Extend the trace to 30 s of the same plan: completion (and total) must climb.
        let mut mid: Vec<TracePoint> = partial.clone();
        let mut t = 11.0;
        while t <= 30.0 {
            mid.push(TracePoint { t, target_f: 490.0, actual_f: 488.0 });
            t += 1.0;
        }
        let later = live_score(&mid, 40.0, 30.0, SessionKind::Profile).expect("live score");
        assert!(later.total > early.total + 2.0, "later {} vs early {}", later.total, early.total);
        assert!(later.completion > early.completion, "completion should grow");
        assert_eq!(later.samples, mid.len() as u32);
        assert!(matches!(later.grade.as_str(), "S+" | "S" | "A" | "B"));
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
        assert!(ls.stability < 2.5, "stability {}", ls.stability);
        assert!(ls.consistency < 25.0, "consistency {}", ls.consistency);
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
        assert!(s.consistency.is_finite() && (0.0..=CONSISTENCY_MAX).contains(&s.consistency), "{s:?}");
        assert!(s.pull.is_finite() && (0.0..=PULL_MAX).contains(&s.pull), "{s:?}");
        assert!(s.stability.is_finite() && (0.0..=STABILITY_MAX).contains(&s.stability), "{s:?}");
        assert!(s.precision.is_finite() && s.precision == 0.0, "{s:?}");
        assert!(s.extraction.is_finite() && (0.0..=EXTRACTION_MAX).contains(&s.extraction), "{s:?}");
        assert!(s.completion.is_finite() && (0.0..=COMPLETION_MAX).contains(&s.completion), "{s:?}");
        assert!(s.smoothness.is_finite() && (0.0..=SMOOTHNESS_MAX).contains(&s.smoothness), "{s:?}");
        assert_eq!(s.scoring_version, SCORING_VERSION);
        let sum = s.consistency + s.pull + s.stability + s.extraction + s.completion + s.smoothness;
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
            ("pull", m.pull_f),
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
        assert_eq!(full.completion, 10.0);
        assert_eq!(score_session(&sorted, f64::NAN, SessionKind::Profile).completion, 10.0);
        let huge = score_session(&sorted, 1.0e12, SessionKind::Profile);
        assert_eq!(huge.completion, 3.5);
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
        assert_eq!(s.precision, 0.0);
        assert!(s.consistency < 10.0, "consistency {}", s.consistency);
        assert_eq!(s.pull, 0.0);
        let c = score_session(&climb, 20.0, SessionKind::Profile);
        assert_breakdown_sane(&c);
        assert_eq!(c.metrics.start_temp_f, 470.5);
    }

    #[test]
    fn overshoot_and_jitter_reduce_smoothness() {
        let steady = flat_trace(40.0, 490.0, |_| 490.0);
        let base = score_session(&steady, 40.0, SessionKind::Profile);
        assert_breakdown_sane(&base);
        assert_eq!(base.smoothness, 5.0);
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
        assert_eq!(sparse.smoothness, 5.0, "{sparse:?}");
        let dense = score_session(&alt(1.0), 40.0, SessionKind::Profile);
        assert!(dense.smoothness < 1.0, "dense smoothness {}", dense.smoothness);
    }

    #[test]
    fn tag_thresholds_and_truncation_priority() {
        let has = |s: &ScoreBreakdown, t: &str| s.tags.iter().any(|x| x == t);

        let busy = flat_trace(90.0, 560.0, |_| 525.0);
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
        assert!(!has(&few_s, "Steady Hand") && !has(&few_s, "Big Pull"), "{:?}", few_s.tags);
        let many = score_session(&flat_trace(10.0, 500.0, |_| 500.0), 10.0, SessionKind::Profile);
        assert!(has(&many, "Steady Hand") && !has(&many, "Big Pull"));
        let pulled = score_session(&flat_trace(10.0, 500.0, |_| 485.0), 10.0, SessionKind::Profile);
        assert!(has(&pulled, "Big Pull"), "{:?}", pulled.tags);
        let barely = score_session(&flat_trace(10.0, 500.0, |_| 490.0), 10.0, SessionKind::Profile);
        assert!(!has(&barely, "Big Pull"), "{:?}", barely.tags);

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
        assert_eq!(prev_total, 75.0);
        assert_eq!(prev_completion, 10.0);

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
        assert_eq!(s.extraction, 5.0);
        let edge = [
            TracePoint { t: 0.0, target_f: 430.0, actual_f: 430.0 },
            TracePoint { t: 10.0, target_f: 590.0, actual_f: 590.0 },
        ];
        assert!((compute_metrics(&edge, 10.0).extraction_pct - 100.0).abs() < 1e-9);
        let high_temp = [
            TracePoint { t: 0.0, target_f: 575.0, actual_f: 568.0 },
            TracePoint { t: 10.0, target_f: 575.0, actual_f: 569.0 },
        ];
        assert!((compute_metrics(&high_temp, 10.0).extraction_pct - 100.0).abs() < 1e-9);
        let outside = [
            TracePoint { t: 0.0, target_f: 400.0, actual_f: 400.0 },
            TracePoint { t: 10.0, target_f: 400.0, actual_f: 400.0 },
        ];
        assert_eq!(compute_metrics(&outside, 10.0).extraction_pct, 0.0);
        let instant = [TracePoint { t: 5.0, target_f: 450.0, actual_f: 450.0 }; 4];
        assert_eq!(compute_metrics(&instant, 10.0).extraction_pct, 0.0);
    }

    #[test]
    fn score_spread_stays_fun_and_rewards_style_variety() {
        let flat = score_session(&flat_trace(60.0, 500.0, |_| 499.5), 60.0, SessionKind::Profile);
        let soft = score_session(&flat_trace(60.0, 500.0, |_| 495.0), 60.0, SessionKind::Profile);
        let medium = score_session(&flat_trace(60.0, 500.0, |_| 488.0), 60.0, SessionKind::Profile);
        let hard = score_session(&flat_trace(60.0, 500.0, |_| 482.0), 60.0, SessionKind::Profile);
        let rough = score_session(&flat_trace(90.0, 500.0, |t| if t as i64 % 2 == 0 { 460.0 } else { 500.0 }), 90.0, SessionKind::Profile);
        let short_hot = score_session(&flat_trace(20.0, 575.0, |_| 568.0), 75.0, SessionKind::Profile);
        assert_eq!(flat.grade, "B", "{flat:?}");
        assert!(flat.total >= 72.0, "a clean no-pull session is still a B");
        assert_eq!(soft.grade, "A", "{soft:?}");
        assert_eq!(medium.grade, "S", "{medium:?}");
        assert_eq!(hard.grade, "S+", "{hard:?}");
        assert!(matches!(rough.grade.as_str(), "B" | "C"), "{rough:?}");
        assert!(rough.total >= 60.0 && rough.total < 75.0, "{rough:?}");
        assert_eq!(short_hot.grade, "A", "{short_hot:?}");
        assert_eq!(short_hot.extraction, 10.0, "high-temp sessions stay in the vapor band");
        assert!(hard.total - rough.total >= 20.0);
        let scores = [flat.total, soft.total, medium.total, hard.total];
        assert!(scores.windows(2).all(|w| w[1] > w[0]), "{scores:?}");
        assert!(scores[3] - scores[0] >= 15.0, "scores vary with pull: {scores:?}");
    }
}
