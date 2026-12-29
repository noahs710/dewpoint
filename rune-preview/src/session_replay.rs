//! Session Replay 2.0: offline analysis and interactive replay of recorded traces.
use crate::{DIM, MUTED, Palette, State, TEXT, c, ca, label, mono};
use crate::experience::{Experience, chip};
use dewpoint_core::{scoring::TracePoint, session::SessionRecord};
use rune::{Drag, El, Path, Shape, Tx, col, el, row};
use std::time::{Duration, Instant};

pub const SPEEDS: [f64; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];
const DEFAULT_SPEED: usize = 2;
const MAX_ZOOM: f64 = 8.0;
pub(crate) const GAP_S: f64 = 1.6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayPhase {
    Warmup,
    Active,
    Interrupted,
    Cooling,
}
impl ReplayPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Warmup => "Warmup",
            Self::Active => "Active",
            Self::Interrupted => "Interrupted",
            Self::Cooling => "Cooling",
        }
    }
    fn color(self, p: Palette) -> u32 {
        match self {
            Self::Warmup => 0x6ad7ff,
            Self::Active => p.primary,
            Self::Interrupted => 0xffb86b,
            Self::Cooling => 0x8aa9ff,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhaseSpan {
    pub phase: ReplayPhase,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplayDrawMarker {
    pub start_t: f64,
    pub end_t: f64,
    pub confidence_pct: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReplayAnalysis {
    pub duration: f64,
    pub phases: Vec<PhaseSpan>,
    pub markers: Vec<ReplayDrawMarker>,
    pub has_power: bool,
}

#[derive(Debug, Clone)]
pub struct ReplayState {
    pub id: String,
    pub position_s: f64,
    pub playing: bool,
    pub speed_index: usize,
    pub last_tick: Option<Instant>,
    pub zoom: f64,
    pub center: f64,
    pub hover_s: Option<f64>,
}
impl ReplayState {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            position_s: 0.,
            playing: false,
            speed_index: DEFAULT_SPEED,
            last_tick: None,
            zoom: 1.,
            center: 0.5,
            hover_s: None,
        }
    }
    pub fn speed(&self) -> f64 {
        SPEEDS[self.speed_index.min(SPEEDS.len() - 1)]
    }
    pub fn window(&self) -> (f64, f64) {
        normalized_window(self.zoom, self.center)
    }
    pub fn cycle_speed(&mut self) {
        self.speed_index = (self.speed_index + 1) % SPEEDS.len();
        self.last_tick = Some(Instant::now());
    }
    pub fn zoom_in(&mut self) {
        self.zoom = (self.zoom * 2.).min(MAX_ZOOM);
        self.center = clamp_center(self.center, self.zoom);
    }
    pub fn zoom_out(&mut self) {
        self.zoom = (self.zoom / 2.).max(1.);
        self.center = clamp_center(self.center, self.zoom);
    }
    pub fn pan(&mut self, delta: f64) {
        self.center = clamp_center(self.center + delta, self.zoom);
    }
    pub fn reset_zoom(&mut self) {
        self.zoom = 1.;
        self.center = 0.5;
    }
}

fn clamp_center(center: f64, zoom: f64) -> f64 {
    let z = if zoom.is_finite() { zoom.clamp(1., MAX_ZOOM) } else { 1. };
    let half = 0.5 / z;
    if half >= 0.5 { 0.5 } else { center.clamp(half, 1. - half) }
}

pub fn normalized_window(zoom: f64, center: f64) -> (f64, f64) {
    let z = if zoom.is_finite() { zoom.clamp(1., MAX_ZOOM) } else { 1. };
    let span = 1. / z;
    let center = clamp_center(center, z);
    (center - span / 2., center + span / 2.)
}

/// Find the nearest actual reading within a validated, time-ordered trace.
/// Never extend a reading outside the recorded interval or across a telemetry gap.
pub fn sample_index_at(trace: &[TracePoint], t: f64) -> Option<usize> {
    if !t.is_finite() || t < trace.first()?.t || t > trace.last()?.t { return None; }
    let next = trace.partition_point(|p| p.t < t);
    let right = trace.get(next)?;
    if right.t == t { return Some(next); }
    let left_index = next.checked_sub(1)?;
    let left = trace.get(left_index)?;
    if right.t - left.t > GAP_S || !left.t.is_finite() || !right.t.is_finite() {
        return None;
    }
    Some(if t - left.t <= right.t - t { left_index } else { next })
}

/// Index ranges of contiguous readings inside the visible plot window.
/// Shared by temperature and power charts so neither chart connects missing time.
pub(crate) fn visible_trace_runs(trace: &[TracePoint], start: f64, end: f64) -> Vec<std::ops::Range<usize>> {
    let first = trace.partition_point(|p| p.t < start);
    let last = trace.partition_point(|p| p.t <= end);
    if first >= last { return Vec::new(); }
    let mut ranges = Vec::new();
    let mut begin = first;
    for i in first + 1..last {
        if trace[i].t - trace[i - 1].t > GAP_S {
            ranges.push(begin..i);
            begin = i;
        }
    }
    ranges.push(begin..last);
    ranges
}

pub fn phase_at(analysis: &ReplayAnalysis, t: f64) -> Option<ReplayPhase> {
    analysis.phases.iter().find(|s| t >= s.start && t <= s.end).map(|s| s.phase)
}

fn flush_draw_marker(
    markers: &mut Vec<ReplayDrawMarker>,
    load: &mut Vec<f64>,
    start: &mut Option<f64>,
    end: &mut f64,
    dip: &mut bool,
) {
    if *dip && load.len() >= 3 {
        let mean = load.iter().sum::<f64>() / load.len() as f64;
        let variation = load.iter().map(|v| (v - mean).abs()).sum::<f64>() / load.len() as f64;
        let quality = (1. - variation / mean).clamp(0., 1.);
        if quality.is_finite() {
            if let Some(start_t) = *start {
                markers.push(ReplayDrawMarker {
                    start_t,
                    end_t: (*end).max(start_t),
                    confidence_pct: (quality * 1000.).round() / 10.,
                });
            }
        }
    }
    load.clear();
    *start = None;
    *end = 0.;
    *dip = false;
}

/// Estimated draw events from heater load correlated with a chamber temperature dip.
/// These are estimates from recorded telemetry, never measured airflow.
pub fn draw_markers(record: &SessionRecord) -> Vec<ReplayDrawMarker> {
    if record.trace.len() != record.heater_power.len() { return Vec::new(); }
    let mut baseline = Vec::<(f64, f64)>::new();
    let mut load = Vec::<f64>::new();
    let mut start = None;
    let mut end = 0.;
    let mut dip = false;
    let mut markers = Vec::new();
    let mut prev: Option<&TracePoint> = None;
    for (point, &reading) in record.trace.iter().zip(&record.heater_power) {
        let valid = reading.is_some_and(|p| p.is_finite() && p > 0.)
            && point.t.is_finite() && point.actual_f.is_finite() && point.target_f.is_finite()
            && (point.actual_f - point.target_f).abs() <= 30.;
        let continuous = prev.is_some_and(|p| (0.05..=1.5).contains(&(point.t - p.t))
            && (point.target_f - p.target_f).abs() <= 0.5);
        prev = Some(point);
        if !valid || !continuous {
            baseline.clear();
            flush_draw_marker(&mut markers, &mut load, &mut start, &mut end, &mut dip);
            if !valid { continue; }
        }
        let Some(power) = reading else { continue };
        if baseline.len() == 4 {
            let idle = baseline.iter().map(|b| b.0).sum::<f64>() / 4.;
            let temp = baseline.iter().map(|b| b.1).sum::<f64>() / 4.;
            let stable = baseline.iter().all(|b| (b.0 - idle).abs() <= idle * 0.15 && (b.1 - temp).abs() <= 2.);
            if stable && power > idle * 1.18 {
                if start.is_none() { start = Some(point.t); }
                load.push(power / idle - 1.);
                end = point.t;
                dip |= temp - point.actual_f >= 2.;
                continue;
            }
            if !load.is_empty() {
                flush_draw_marker(&mut markers, &mut load, &mut start, &mut end, &mut dip);
                baseline.clear();
            } else {
                baseline.remove(0);
            }
        }
        baseline.push((power, point.actual_f));
    }
    flush_draw_marker(&mut markers, &mut load, &mut start, &mut end, &mut dip);
    markers
}

fn cooling_start(trace: &[TracePoint], active_idx: usize) -> Option<usize> {
    if active_idx + 3 >= trace.len() { return None; }
    let tail = &trace[active_idx..];
    let (peak_i, _) = tail.iter().enumerate()
        .max_by(|a, b| a.1.actual_f.total_cmp(&b.1.actual_f))?;
    let peak = tail[peak_i].actual_f;
    let last = tail.last()?.actual_f;
    if peak_i >= tail.len().saturating_sub(3) || peak - last < 15. { return None; }
    let falling = tail[peak_i..].windows(2)
        .filter(|w| w[1].actual_f <= w[0].actual_f + 0.5 && w[1].target_f <= w[0].target_f + 0.5)
        .count() >= (tail.len() - peak_i) / 2;
    falling.then_some(active_idx + peak_i)
}

/// Shared replay/comparison/export admission. Duplicate timestamps have no
/// unambiguous reading order and cannot be scrubbed without inventing one.
pub(crate) fn trace_duration(trace: &[TracePoint]) -> Option<f64> {
    if trace.len() < 2 || trace.iter().any(|v| {
        !v.t.is_finite() || v.t < 0. || !v.actual_f.is_finite() || !v.target_f.is_finite()
    }) || trace.windows(2).any(|w| w[1].t <= w[0].t) {
        return None;
    }
    let duration = trace.last()?.t;
    (duration > 0.).then_some(duration)
}

pub fn analyze(record: &SessionRecord) -> Option<ReplayAnalysis> {
    let trace = &record.trace;
    let duration = trace_duration(trace)?;
    // No observed arrival near (or above) a positive target means there is
    // no evidence of an active phase. In particular, an aborted cold warmup
    // must not be reported as active for its entire recorded duration.
    let active_idx = trace.iter().position(|p| p.target_f > 0. && p.actual_f >= p.target_f - 35.);
    let cooling = active_idx.and_then(|i| cooling_start(trace, i));
    let mut phases: Vec<PhaseSpan> = Vec::new();
    for i in 0..trace.len() - 1 {
        let a = trace[i].t;
        let b = trace[i + 1].t;
        if b <= a { continue; }
        let phase = if b - a > GAP_S {
            ReplayPhase::Interrupted
        } else if active_idx.is_none_or(|active| i < active) {
            ReplayPhase::Warmup
        } else if cooling.is_some_and(|start| i >= start) {
            ReplayPhase::Cooling
        } else {
            ReplayPhase::Active
        };
        if let Some(last) = phases.last_mut().filter(|s| s.phase == phase && (s.end - a).abs() < 1e-6) {
            last.end = b;
        } else {
            phases.push(PhaseSpan { phase, start: a, end: b });
        }
    }
    let has_power = record.heater_power.len() == trace.len()
        && record.heater_power.iter().flatten().any(|v| v.is_finite() && *v >= 0.);
    Some(ReplayAnalysis { duration, phases, markers: draw_markers(record), has_power })
}

// Keep at most one selected trace's derived analysis. Exact bitwise checks
// deliberately avoid pointer identity, weak hashes and NaN equality, so an
// edited record with the same ID (or an invalid trace) never reuses stale data.
// Very large records still use the existing analysis path without retention.
const MAX_CACHED_REPLAY_POINTS: usize = 16_384;

#[derive(Default, Debug)]
pub(crate) struct ReplayAnalysisCache {
    entry: std::cell::RefCell<Option<CachedAnalysis>>,
}

#[derive(Debug)]
struct CachedAnalysis {
    id: String,
    trace: Vec<TracePoint>,
    power: Vec<Option<f64>>,
    result: Option<std::sync::Arc<ReplayAnalysis>>,
}

impl CachedAnalysis {
    fn matches(&self, record: &SessionRecord) -> bool {
        self.id == record.id && self.trace.len() == record.trace.len()
            && self.power.len() == record.heater_power.len()
            && self.trace.iter().zip(&record.trace).all(|(a,b)|
                a.t.to_bits() == b.t.to_bits()
                    && a.target_f.to_bits() == b.target_f.to_bits()
                    && a.actual_f.to_bits() == b.actual_f.to_bits())
            && self.power.iter().zip(&record.heater_power).all(|(a,b)|
                a.map(f64::to_bits) == b.map(f64::to_bits))
    }
}

impl ReplayAnalysisCache {
    pub(crate) fn get(&self, record: &SessionRecord) -> Option<std::sync::Arc<ReplayAnalysis>> {
        let mut entry = self.entry.borrow_mut();
        if record.trace.len() > MAX_CACHED_REPLAY_POINTS || record.heater_power.len() > MAX_CACHED_REPLAY_POINTS
            || record.id.len() > 4096
        {
            *entry = None;
            return analyze(record).map(std::sync::Arc::new);
        }
        if let Some(cached) = entry.as_ref().filter(|cached| cached.matches(record)) {
            return cached.result.clone();
        }
        let result = analyze(record).map(std::sync::Arc::new);
        *entry = Some(CachedAnalysis { id: record.id.clone(), trace: record.trace.clone(),
            power: record.heater_power.clone(), result: result.clone() });
        result
    }
    pub(crate) fn clear(&self) { *self.entry.borrow_mut() = None; }
}

fn ensure_state<'a>(x: &'a mut Experience, id: &str) -> &'a mut ReplayState {
    if x.replay.as_ref().is_none_or(|s| s.id != id) {
        x.replay = Some(ReplayState::new(id));
    }
    x.replay.as_mut().expect("replay state initialized")
}

pub fn tick(s: &mut State, tx: &mut Tx) -> bool {
    if s.page != 4 || !matches!(s.experience.lab.tab,crate::intelligence::Tab::Recent|crate::intelligence::Tab::Detail)
        || s.selected_session_detail.is_none()
    {
        s.experience.lab.clear_replay_analysis();
    }
    let duration = s.selected_session_detail.as_ref()
        .filter(|r| r.trace.len() >= 2)
        .and_then(|r| r.trace.last().map(|p| p.t));
    let Some(duration) = duration.filter(|d| d.is_finite() && *d > 0.) else {
        s.experience.replay = None;
        return false;
    };
    let Some(replay) = s.experience.replay.as_mut() else { return false; };
    let selected = s.page == 4 && matches!(s.experience.lab.tab,crate::intelligence::Tab::Recent|crate::intelligence::Tab::Detail) && s.selected_session_detail.as_ref().is_some_and(|r| r.id == replay.id);
    if !selected {
        s.experience.replay = None;
        return false;
    }
    if !replay.playing {
        replay.last_tick = None;
        return false;
    }
    let now = Instant::now();
    let dt = replay.last_tick.replace(now)
        .map_or(0., |prev| now.saturating_duration_since(prev).as_secs_f64());
    replay.position_s += dt * replay.speed();
    if replay.position_s >= duration {
        replay.position_s = duration;
        replay.playing = false;
        replay.last_tick = None;
        return true;
    }
    tx.wake_after(Duration::from_millis(16));
    true
}

fn control(p: Palette, key: impl Into<String>, text: impl Into<String>, cb: impl Fn(&mut State) + 'static) -> El {
    let key = key.into();
    let text = text.into();
    chip(p, text.clone())
        .key(key)
        .label(text)
        .on_press(cb)
}

fn phase_legend(p: Palette, analysis: &ReplayAnalysis) -> El {
    let mut legend = row().w_full().gap(10.).flex_wrap();
    for phase in [ReplayPhase::Warmup, ReplayPhase::Active, ReplayPhase::Interrupted, ReplayPhase::Cooling] {
        let total: f64 = analysis.phases.iter().filter(|s| s.phase == phase).map(|s| s.end - s.start).sum();
        if total <= 0. { continue; }
        legend = legend.child(row().gap(4.).center_y()
            .child(el().size(8., 8.).radius(4.).fill(c(phase.color(p))))
            .child(label(format!("{} {:.0}s", phase.label(), total), 10.5, 500., MUTED)));
    }
    legend
}

pub(crate) fn disc(center: [f32; 2], r: f32) -> Vec<[f32; 2]> {
    (0..=18).map(|i| {
        let a = std::f32::consts::TAU * i as f32 / 18.;
        [center[0] + a.cos() * r, center[1] + a.sin() * r]
    }).collect()
}

fn window_range(analysis: &ReplayAnalysis, state: Option<&ReplayState>) -> (f64, f64) {
    match state {
        Some(s) => { let (a, b) = s.window(); (a * analysis.duration, b * analysis.duration) }
        None => (0., analysis.duration.max(0.001)),
    }
}

fn temp_chart_shape(p: Palette, record: &SessionRecord, analysis: &ReplayAnalysis, accent: u32, state: Option<&ReplayState>) -> Shape {
    let w = 600.0;
    let h = 200.0;
    let (start, end) = window_range(analysis, state);
    let span = (end - start).max(0.001);
    let x = |t: f64| ((t - start) / span).clamp(0., 1.) as f32 * w;
    let y = |v: f64| h * (1. - ((v - 70.) / (644. - 70.)).clamp(0., 1.) as f32);
    let mut sh = Shape::new();
    for phase in &analysis.phases {
        let a = phase.start.max(start);
        let b = phase.end.min(end);
        if b <= a { continue; }
        let xa = x(a);
        let xb = x(b);
        sh = sh.rect([xa, 0., (xb - xa).max(0.5), 5.], ca(phase.phase.color(p), 0.85));
        sh = sh.rect([xa, 5., (xb - xa).max(0.5), h - 5.], ca(phase.phase.color(p), 0.025));
    }
    for v in [100., 200., 300., 400., 500., 600.] {
        sh = sh.stroke(vec![[0., y(v)], [w, y(v)]], 0.8, ca(0xffffff, 24. / 255.));
    }
    let step = [5., 10., 15., 20., 30., 40., 60.].into_iter()
        .find(|step| span / step <= 7.).unwrap_or(60.);
    let mut tick = (start / step).ceil() * step;
    let mut count = 0;
    while tick < end && count < 9 {
        sh = sh.stroke(vec![[x(tick), 0.], [x(tick), h]], 0.8, ca(0xffffff, 12. / 255.));
        tick += step;
        count += 1;
    }
    for m in &analysis.markers {
        if m.end_t < start || m.start_t > end { continue; }
        let a = m.start_t.max(start);
        let b = m.end_t.min(end).max(a);
        let xa = x(a);
        let xb = x(b).max(xa + 2.);
        let confidence = (m.confidence_pct / 100.).clamp(0., 1.) as f32;
        sh = sh.rect([xa, 0., (xb - xa).max(2.), h], ca(0xffd36e, 0.05 + 0.05 * confidence));
        sh = sh.rect([xa, h - 15., (xb - xa).max(2.), 3. + 7. * confidence], ca(0xffd36e, 0.45 + 0.45 * confidence));
    }
    let mut last_actual = None;
    for range in visible_trace_runs(&record.trace, start, end) {
        let points = &record.trace[range];
        let actual: Vec<_> = points.iter().map(|v| [x(v.t), y(v.actual_f)]).collect();
        let target: Vec<_> = points.iter().map(|v| [x(v.t), y(v.target_f)]).collect();
        last_actual = actual.last().copied();
        if target.len() >= 2 {
            let mut phase = 0.0_f32;
            for pair in target.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                if len <= 0. { continue; }
                let mut offset = 0.0_f32;
                while offset < len {
                    let on = phase < 5.;
                    let limit = if on { 5. - phase } else { 9. - phase };
                    let d = limit.min(len - offset);
                    if d <= 0. { phase = 0.; continue; }
                    let point = |o: f32| [a[0] + (b[0] - a[0]) * (o / len), a[1] + (b[1] - a[1]) * (o / len)];
                    if on { sh = sh.stroke(vec![point(offset), point(offset + d)], 1.5, ca(p.primary, 0.83)); }
                    offset += d;
                    phase = (phase + d) % 9.;
                }
            }
        }
        if actual.len() >= 2 {
            let mut area = actual.clone();
            area.push([actual.last().map_or(0., |p| p[0]), h]);
            area.push([actual.first().map_or(0., |p| p[0]), h]);
            sh = sh.fill_path(&Path::new().polygon(area), ca(accent, 0.07))
                .stroke(actual, 2.1, c(accent));
        } else if let Some(point) = actual.first() {
            // Preserve an isolated observation without drawing an invented line.
            sh = sh.fill_path(&Path::new().polygon(disc(*point, 2.)), c(accent));
        }
    }
    if let Some(state) = state {
        if state.position_s >= start && state.position_s <= end {
            let px = x(state.position_s);
            sh = sh.stroke(vec![[px, 5.], [px, h]], 1.4, ca(0xffffff, 0.72));
            if let Some(i) = sample_index_at(&record.trace, state.position_s) {
                let pt = record.trace[i];
                if pt.t >= start && pt.t <= end {
                    sh = sh.fill_path(&Path::new().polygon(disc([x(pt.t), y(pt.actual_f)], 5.)), ca(accent, 0.9));
                }
            }
        }
        if let Some(hover) = state.hover_s.filter(|t| *t >= start && *t <= end) {
            let hx = x(hover);
            sh = sh.stroke(vec![[hx, 5.], [hx, h]], 1.1, ca(p.secondary, 0.65));
        }
    } else if let Some(last) = last_actual {
        sh = sh.fill_path(&Path::new().polygon(disc(last, 4.)), ca(0xffffff, 0.9));
    }
    sh.view_box(w, h)
}

fn power_extent(record: &SessionRecord) -> Option<f64> {
    if record.heater_power.len() != record.trace.len() { return None; }
    record.heater_power.iter().flatten().filter(|v| v.is_finite() && **v >= 0.)
        .fold(None, |m: Option<f64>, v| Some(m.map_or(*v, |x| x.max(*v))))
}

fn power_chart_shape(p: Palette, record: &SessionRecord, analysis: &ReplayAnalysis, state: Option<&ReplayState>) -> Option<Shape> {
    let max = power_extent(record)?;
    let w = 600.0;
    let h = 64.0;
    let (start, end) = window_range(analysis, state);
    let span = (end - start).max(0.001);
    let x = |t: f64| ((t - start) / span).clamp(0., 1.) as f32 * w;
    let y = |v: f64| h * (1. - (v / (max * 1.08).max(0.001)).clamp(0., 1.) as f32);
    let mut sh = Shape::new();
    sh = sh.stroke(vec![[0., y(max / 2.)], [w, y(max / 2.)]], 0.8, ca(0xffffff, 0.10))
        .stroke(vec![[0., y(0.)], [w, y(0.)]], 0.8, ca(0xffffff, 0.16));
    let mut out_segments: Vec<Vec<[f32; 2]>> = Vec::new();
    for range in visible_trace_runs(&record.trace, start, end) {
        let mut seg = Vec::new();
        for i in range {
            let point = &record.trace[i];
            if let Some(power) = record.heater_power[i].filter(|v| v.is_finite() && *v >= 0.) {
                seg.push([x(point.t), y(power)]);
            } else if !seg.is_empty() {
                out_segments.push(std::mem::take(&mut seg));
            }
        }
        if !seg.is_empty() { out_segments.push(seg); }
    }
    for seg in out_segments {
        if seg.len() >= 2 {
            sh = sh.stroke(seg, 1.8, ca(p.secondary, 0.92));
        } else if let Some(point) = seg.first() {
            sh = sh.fill_path(&Path::new().polygon(disc(*point, 2.)), ca(p.secondary, 0.92));
        }
    }
    if let Some(state) = state {
        if state.position_s >= start && state.position_s <= end {
            let px = x(state.position_s);
            sh = sh.stroke(vec![[px, 0.], [px, h]], 1.2, ca(0xffffff, 0.62));
        }
        if let Some(hover) = state.hover_s.filter(|t| *t >= start && *t <= end) {
            let hx = x(hover);
            sh = sh.stroke(vec![[hx, 0.], [hx, h]], 1.0, ca(p.secondary, 0.5));
        }
    }
    Some(sh.view_box(w, h))
}

fn readout(record: &SessionRecord, analysis: &ReplayAnalysis, state: Option<&ReplayState>) -> String {
    let t = state.and_then(|s| s.hover_s.or(Some(s.position_s))).unwrap_or(0.);
    let phase = phase_at(analysis, t).map(ReplayPhase::label).unwrap_or("Recorded");
    let Some(i) = sample_index_at(&record.trace, t) else {
        return format!("{t:.1}s · {phase} · No recorded sample");
    };
    let point = record.trace[i];
    let power = (record.heater_power.len() == record.trace.len())
        .then(|| record.heater_power.get(i).copied().flatten())
        .flatten()
        .filter(|v| v.is_finite() && *v >= 0.)
        .map(|v| format!("heater {v:.1}"))
        .unwrap_or_else(|| "heater not recorded".into());
    let marker = analysis.markers.iter().find(|m| t >= m.start_t && t <= m.end_t)
        .map(|m| format!(" · estimated draw {:.0}% confidence", m.confidence_pct))
        .unwrap_or_default();
    format!("{t:.1}s · {phase} · sample at {:.2}s · {:.0}°F actual / {:.0}°F target · {power}{marker}", point.t, point.actual_f, point.target_f)
}

fn meter(y: f32, h: f32) -> El {
    el().absolute(0., y).w_full().h(h).radius(h / 2.).fill(ca(0xffffff, 0.12))
}

pub fn view(p: Palette, x: &Experience, record: &SessionRecord, accent: u32) -> El {
    let Some(analysis) = x.lab.replay_analysis(record) else {
        return label("Recorded temperature trace unavailable", 12.5, 400., DIM);
    };
    let id = record.id.clone();
    let duration = analysis.duration;
    let state = x.replay.as_ref().filter(|s| s.id == record.id);
    let (position, playing, speed, zoom, center) = state.map_or((0., false, 1., 1., 0.5), |s| (s.position_s, s.playing, s.speed(), s.zoom, s.center));
    let id_play = id.clone();
    let play_label = if playing { "Pause" } else if position >= duration - 0.01 { "Replay" } else { "Play" };
    let play = control(p, "session-replay", play_label, move |s| {
        let st = ensure_state(&mut s.experience, &id_play);
        if !st.playing && st.position_s >= duration - 0.01 { st.position_s = 0.; }
        st.playing = !st.playing;
        st.last_tick = Some(Instant::now());
    }).fill(ca(p.primary, 0.18)).border(1.,ca(p.primary,0.32));
    let id_speed = id.clone();
    let speed_btn = control(p, "replay-speed", format!("Speed {speed}x"), move |s| {
        ensure_state(&mut s.experience, &id_speed).cycle_speed();
    });
    let id_zi = id.clone();
    let zoom_in = control(p, "replay-zoom-in", "Zoom +", move |s| ensure_state(&mut s.experience, &id_zi).zoom_in());
    let id_zo = id.clone();
    let zoom_out = control(p, "replay-zoom-out", "Zoom -", move |s| ensure_state(&mut s.experience, &id_zo).zoom_out());
    let id_pl = id.clone();
    let pan_left = control(p, "replay-pan-left", "Pan left", move |s| {
        let st = ensure_state(&mut s.experience, &id_pl);
        let step = 0.25 / st.zoom.max(1.);
        st.pan(-step);
    });
    let id_pr = id.clone();
    let pan_right = control(p, "replay-pan-right", "Pan right", move |s| {
        let st = ensure_state(&mut s.experience, &id_pr);
        let step = 0.25 / st.zoom.max(1.);
        st.pan(step);
    });
    let id_fit = id.clone();
    let fit = control(p, "replay-zoom-reset", "Fit", move |s| ensure_state(&mut s.experience, &id_fit).reset_zoom());
    let mut controls = row().key("replay-toolbar").w_full().min_w(0.).gap(6.).center_y().flex_wrap()
        .padding(5.).radius(9.).fill(ca(0xffffff,0.045))
        .child(play)
        .child(speed_btn)
        .child(zoom_out)
        .child(label(format!("{:.0}%", 100. / zoom.max(1.)), 11., 500., MUTED))
        .child(zoom_in);
    if zoom > 1.001 {
        controls = controls.child(pan_left).child(pan_right).child(fit);
    }

    let u = (position / duration).clamp(0., 1.) as f32;
    let id_scrub = id.clone();
    let id_keyboard = id.clone();
    let scrubber = row().key("replay-scrubber").role("slider")
        .label(format!("Replay timeline, {position:.1} of {duration:.1} seconds"))
        .help("Drag or use arrow keys to seek; Home and End move to the start or end")
        .focusable(true).focus_ring(2.,1.,ca(p.primary,0.8))
        .w_full().h(28.).center_y().no_window_drag()
        .on_key(move |s: &mut State, e: &rune::KeyEvent, tx: &mut Tx| {
            if e.mods != rune::Mods::NONE { return false; }
            let key = &e.key;
            if !matches!(key, rune::Key::Left | rune::Key::Right | rune::Key::Home | rune::Key::End) { return false; }
            let st = ensure_state(&mut s.experience, &id_keyboard);
            let next = match key {
                rune::Key::Home => 0.,
                rune::Key::End => duration,
                rune::Key::Left => st.position_s-1.,
                rune::Key::Right => st.position_s+1.,
                _ => unreachable!(),
            };
            st.position_s = next.clamp(0.,duration);
            st.hover_s = None;
            st.last_tick = Some(Instant::now());
            if st.position_s >= duration { st.playing = false; }
            tx.instant();
            true
        })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.cancelled() || !d.x.is_finite() || d.w <= 0. { return; }
            let st = ensure_state(&mut s.experience, &id_scrub);
            let f = (d.x / d.w).clamp(0., 1.) as f64;
            st.position_s = (f * duration).clamp(0., duration);
            st.hover_s = None;
            st.last_tick = Some(Instant::now());
            if st.position_s >= duration { st.playing = false; }
            tx.instant();
        })
        .child(meter(11., 6.))
        .child(el().grow(u.clamp(0.0001, 0.9999)))
        .child(el().size(14., 14.).radius(7.).fill(c(p.primary)).border(1.5, ca(0xffffff, 0.85)))
        .child(el().grow((1. - u).clamp(0.0001, 0.9999)));

    let id_hover = id.clone();
    let id_leave = id.clone();
    let id_pan = id.clone();
    let (win_start, win_end) = normalized_window(zoom, center);
    let plot = col().key("replay-plot").w_full().min_w(0.).gap(6.).no_window_drag()
        .on_pointer_move_local(move |s: &mut State, pe: rune::PointerEvent, tx: &mut Tx| {
            if pe.w <= 0. || !pe.x.is_finite() { return; }
            let st = ensure_state(&mut s.experience, &id_hover);
            let (a, b) = st.window();
            let f = (pe.x / pe.w).clamp(0., 1.) as f64;
            st.hover_s = Some(((a + f * (b - a)) * duration).clamp(0., duration));
            tx.instant();
        })
        .on_hover_change(move |s: &mut State, inside: bool, tx: &mut Tx| {
            if !inside {
                if let Some(st) = s.experience.replay.as_mut().filter(|st| st.id == id_leave) {
                    st.hover_s = None;
                    tx.instant();
                }
            }
        })
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let Some(st) = s.experience.replay.as_mut().filter(|st| st.id == id_pan) else { return; };
            if d.w <= 0. || st.zoom <= 1.001 || !d.x.is_finite() { return; }
            match d.phase {
                rune::Phase::Down => { d.data = st.center as f32; d.data_xy[0] = d.x; }
                rune::Phase::Move | rune::Phase::Up => {
                    let span = 1. / st.zoom.max(1.);
                    let next = d.data as f64 - ((d.x - d.data_xy[0]) as f64 / d.w as f64) * span;
                    st.center = clamp_center(next, st.zoom);
                    tx.instant();
                }
            }
        })
        .child(col().w_full().gap(3.)
            .child(row().w_full().min_w(0.).center_y().flex_wrap().gap(5.)
                .child(label("Temperature (°F)", 13., 600., TEXT))
                .child(el().grow(1.))
                .child(mono(format!("{:.0}-{:.0}s · {:.0}% window", win_start * duration, win_end * duration, 100. / zoom.max(1.)), 10., DIM)))
            .child(row().w_full().min_w(0.).gap(10.).flex_wrap().center_y()
                .child(row().gap(4.).center_y().child(el().size(18.,2.).fill(c(accent)))
                    .child(label("Actual",12.,500.,TEXT)))
                .child(row().gap(4.).center_y().child(row().gap(3.).child(el().size(7.,2.).fill(c(p.primary))).child(el().size(7.,2.).fill(c(p.primary))))
                    .child(label("Target",12.,500.,TEXT)))
                .child(label("Vertical scale: 70–644 °F",11.,400.,MUTED).wrap()))
            .child(el().key("replay-temperature-chart").w_full().h(220.).shape(temp_chart_shape(p, record, &analysis, accent, state))
                .role("img").label("Temperature line chart, actual solid, target dashed, vertical scale 70 to 644 degrees Fahrenheit. Gaps are missing data."))
            .child(row().w_full().min_w(0.).justify_between()
                .child(mono(format!("{:.1} s",win_start*duration),11.,MUTED))
                .child(mono(format!("{:.1} s",win_end*duration),11.,MUTED))))
        .child(col().w_full().gap(3.)
            .child(row().w_full().min_w(0.).center_y().flex_wrap().gap(5.)
                .child(label("Heater power (recorded)", 13., 500., TEXT))
                .child(el().grow(1.))
                .child(mono(power_extent(record).map_or("not recorded".into(), |v| format!("peak {v:.1}")), 10., DIM)))
            .child(match power_chart_shape(p, record, &analysis, state) {
                Some(shape) => el().key("replay-power-chart").w_full().h(64.).shape(shape)
                    .role("img").label("Recorded heater power over the same time range; gaps are missing data."),
                None => el().key("replay-power-chart").w_full().min_h(34.).padding(5.).radius(8.).center().fill(ca(0xffffff, 0.04))
                    .child(label("Heater power was not recorded for this session.", 12., 400., MUTED).w_full().wrap()),
            }));

    let draw_note = if analysis.markers.is_empty() {
        if analysis.has_power {
            "No estimated draw event met the correlation threshold. Draw events are estimates, not measured airflow.".into()
        } else {
            "Estimated draw markers need recorded heater power; this session has none. No airflow is inferred.".into()
        }
    } else {
        let mean = analysis.markers.iter().map(|m| m.confidence_pct).sum::<f64>() / analysis.markers.len() as f64;
        format!("~{} estimated draw{} · mean confidence {:.0}% · inferred from heater power and chamber temperature dip, not measured airflow.",
            analysis.markers.len(), if analysis.markers.len() == 1 { "" } else { "s" }, mean)
    };

    col().key("replay-section").w_full().min_w(0.).gap(10.)
        .child(label("Recorded heat curve", 16., 600., TEXT))
        .child(controls)
        .child(scrubber)
        .child(row().w_full().min_w(0.).gap(8.).center_y().flex_wrap()
            .child(mono(if playing { "PLAYING" } else if position <= 0.001 { "READY" } else if position >= duration - 0.01 { "END" } else { "PAUSED" }, 10., if playing { p.primary } else { DIM }))
            .child(label(format!("{position:.1} / {duration:.1}s · {speed}x speed"), 11., 500., MUTED))
            .child(el().grow(1.))
            .child(mono(format!("{} recorded samples · {:.0}s", record.trace.len(), duration), 10., DIM)))
        .child(plot)
        .child(col().w_full().gap(4.).padding(10.).radius(8.).fill(ca(0xffffff,0.04))
            .child(label("Recorded value", 12., 600., MUTED))
            .child(label(readout(record, &analysis, state), 12., 550., TEXT).key("replay-readout").w_full().min_w(0.).wrap())
            .child(phase_legend(p, &analysis)))
        .child(label(draw_note, 10.5, 400., DIM).w_full().wrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::scoring::{estimate_draw, TracePoint};
    use rune::{Env, Runtime};

    pub(super) fn fixture() -> SessionRecord {
        let mut r = SessionRecord::new("replay-fixture", "2026-12-26T10:00:00Z", "2026-12-26T10:00:40Z");
        r.planned_duration_s = 40.;
        r.target_temp_f = 500.;
        let mut t: f64 = 0.0;
        while t <= 40.0001 {
            if (18.4..=19.9).contains(&t) {
                t += 0.5;
                continue;
            }
            let actual = if t < 7. {
                300. + t * 25.
            } else if (10.0..=13.0).contains(&t) {
                495.
            } else if t <= 30. {
                498.
            } else {
                (498. - (t - 30.) * 6.).max(300.)
            };
            let power = if (10.0..=13.0).contains(&t) {
                Some(if (t - 11.5).abs() < 0.1 { 1.42 } else { 1.4 })
            } else {
                Some(1.0)
            };
            r.trace.push(TracePoint { t, target_f: 500., actual_f: actual });
            r.heater_power.push(power);
            t += 0.5;
        }
        r
    }

    fn synthetic_long_replay(points: usize) -> SessionRecord {
        let mut r = SessionRecord::new("memo-record", "fixture", "fixture");
        for i in 0..points {
            let position = i as f64;
            let t = position * 0.25 + if i >= points / 2 { 2.0 } else { 0.0 };
            let target = 500.0;
            let actual = if i < 5 { 100.0 + position * 70.0 }
                else if i % 37 >= 19 && i % 37 <= 22 { 493.0 }
                else { 500.0 };
            r.trace.push(TracePoint { t, actual_f: actual, target_f: target });
            r.heater_power.push(if i % 91 == 0 { None }
                else { Some(if i % 37 >= 19 && i % 37 <= 22 { 1.5 } else { 1.0 }) });
        }
        r
    }

    #[test]
    fn replay_memoization_reuses_exact_analysis_and_invalidates_edited_records() {
        let cache = ReplayAnalysisCache::default();
        for points in [20, 300, 2000] {
            let mut record = synthetic_long_replay(points);
            let first = cache.get(&record).unwrap();
            assert_eq!(*first, analyze(&record).unwrap());
            let mut state = ReplayState::new(&record.id);
            for position in [0., first.duration/2., first.duration] {
                state.position_s = position;
                state.playing = !state.playing;
                let warm = cache.get(&record).unwrap();
                assert!(std::sync::Arc::ptr_eq(&first,&warm));
                assert_eq!(readout(&record,&warm,Some(&state)),
                    readout(&record,&analyze(&record).unwrap(),Some(&state)));
            }
            // Same record ID, length and allocation, edited interior data.
            record.trace[7].actual_f -= 3.0;
            let edited = cache.get(&record).unwrap();
            assert!(!std::sync::Arc::ptr_eq(&first,&edited));
            assert_eq!(*edited, analyze(&record).unwrap());
            record.heater_power[7] = Some(2.5);
            let edited_power = cache.get(&record).unwrap();
            assert!(!std::sync::Arc::ptr_eq(&edited,&edited_power));
            assert_eq!(*edited_power, analyze(&record).unwrap());
            record.trace[7].t = record.trace[6].t;
            assert!(cache.get(&record).is_none());
            assert!(cache.get(&record).is_none());
            record.trace[7].t += 0.25;
            assert_eq!(*cache.get(&record).unwrap(),analyze(&record).unwrap());
        }
        cache.clear();
        assert!(cache.entry.borrow().is_none());
        let oversized = synthetic_long_replay(MAX_CACHED_REPLAY_POINTS + 1);
        assert_eq!(*cache.get(&oversized).unwrap(), analyze(&oversized).unwrap());
        assert!(cache.entry.borrow().is_none());
    }

    #[test]
    #[ignore = "explicit device-free microbenchmark; timings are not assertions"]
    fn replay_memoization_cpu_receipt() {
        use std::hint::black_box;
        for points in [20, 300, 2000] {
            let r = synthetic_long_replay(points);
            let cache = ReplayAnalysisCache::default();
            assert_eq!(*cache.get(&r).unwrap(),analyze(&r).unwrap());
            let iterations = 4000;
            let start = Instant::now();
            for _ in 0..iterations { black_box(analyze(black_box(&r))); }
            let baseline = start.elapsed();
            let start = Instant::now();
            for _ in 0..iterations { black_box(cache.get(black_box(&r))); }
            let warm = start.elapsed();
            println!("replay points={points} n={iterations} baseline_ns={} memoized_ns={}",
                baseline.as_nanos()/iterations, warm.as_nanos()/iterations);
        }
    }

    #[test]
    fn analysis_marks_phases_gap_and_estimated_draw_confidence() {
        let record = fixture();
        let analysis = analyze(&record).expect("valid trace");
        assert!((analysis.duration - 40.).abs() < 1e-9);
        let total = |phase: ReplayPhase| analysis.phases.iter().filter(|s| s.phase == phase).map(|s| s.end - s.start).sum::<f64>();
        assert!(total(ReplayPhase::Warmup) > 6.);
        assert!(total(ReplayPhase::Active) > 10.);
        assert!((total(ReplayPhase::Interrupted) - 2.).abs() < 0.01);
        assert!(total(ReplayPhase::Cooling) > 8.);
        assert_eq!(analysis.markers.len(), 1, "{:?}", analysis.markers);
        assert!(analysis.markers[0].confidence_pct > 85.);
        let estimate = estimate_draw(&record.trace, &record.heater_power).expect("existing estimate");
        assert_eq!(estimate.events as usize, analysis.markers.len());
        assert!((estimate.consistency_pct - analysis.markers[0].confidence_pct).abs() < 0.2);
        assert!(analysis.has_power);
        assert_eq!(phase_at(&analysis, 5.), Some(ReplayPhase::Warmup));
    }

    #[test]
    fn gaps_preserve_real_endpoints_without_fabricated_readings_or_connections() {
        let trace: Vec<_> = [1., 2., 5., 6., 9.].into_iter()
            .map(|t| TracePoint { t, target_f: 500., actual_f: 460. }).collect();
        assert_eq!(visible_trace_runs(&trace, 0., 10.), vec![0..2, 2..4, 4..5]);
        assert_eq!(visible_trace_runs(&trace, 1.5, 5.5), vec![1..2, 2..3]);
        assert!(visible_trace_runs(&trace, 2.1, 4.9).is_empty());
        assert_eq!(sample_index_at(&trace, 0.9), None);
        assert_eq!(sample_index_at(&trace, 1.), Some(0));
        assert_eq!(sample_index_at(&trace, 1.75), Some(1));
        assert_eq!(sample_index_at(&trace, 2.), Some(1));
        assert_eq!(sample_index_at(&trace, 2.01), None);
        assert_eq!(sample_index_at(&trace, 3.5), None);
        assert_eq!(sample_index_at(&trace, 4.99), None);
        assert_eq!(sample_index_at(&trace, 5.), Some(2));
        assert_eq!(sample_index_at(&trace, 9.), Some(4));
        assert_eq!(sample_index_at(&trace, 9.1), None);
        let mut record = fixture();
        record.trace = trace;
        record.heater_power = vec![Some(1.); record.trace.len()];
        let analysis = analyze(&record).unwrap();
        let mut state = ReplayState::new(&record.id);
        state.position_s = 2.01;
        let gap = readout(&record, &analysis, Some(&state));
        assert!(gap.contains("Interrupted") && gap.contains("No recorded sample"));
        assert!(!gap.contains("actual") && !gap.contains("heater"));
        state.position_s = 1.75;
        let recorded = readout(&record, &analysis, Some(&state));
        assert!(recorded.contains("sample at 2.00s") && recorded.contains("heater 1.0"));
        record.heater_power.pop();
        assert!(readout(&record, &analysis, Some(&state)).contains("heater not recorded"));
    }

    #[test]
    fn interrupted_warmup_without_observed_target_does_not_become_active() {
        let mut record = fixture();
        record.trace.iter_mut().for_each(|p| p.actual_f = 300.);
        let analysis = analyze(&record).unwrap();
        assert!(analysis.phases.iter().any(|p| p.phase == ReplayPhase::Warmup));
        assert!(analysis.phases.iter().any(|p| p.phase == ReplayPhase::Interrupted));
        assert!(!analysis.phases.iter().any(|p| matches!(p.phase, ReplayPhase::Active | ReplayPhase::Cooling)));
    }

    #[test]
    fn analysis_rejects_invalid_trace_and_missing_power_does_not_invent_draws() {
        let mut bad = fixture();
        bad.trace[2].actual_f = f64::NAN;
        assert!(analyze(&bad).is_none());
        let mut no_power = fixture();
        no_power.heater_power.clear();
        let analysis = analyze(&no_power).expect("trace still valid");
        assert!(!analysis.has_power && analysis.markers.is_empty());
    }

    #[test]
    fn duplicate_or_reversed_timestamps_are_rejected_without_rewriting_samples() {
        let mut record = fixture();
        let original = record.trace[0].t;
        record.trace[1].t = original;
        assert_eq!(trace_duration(&record.trace), None);
        assert!(analyze(&record).is_none());
        assert_eq!(record.trace[1].t, original);
        record.trace[1].t = record.trace[2].t + 0.01;
        assert!(analyze(&record).is_none());
    }

    #[test]
    fn recorded_zero_power_is_not_missing_telemetry() {
        let mut record = fixture();
        record.heater_power.fill(Some(0.));
        let analysis = analyze(&record).unwrap();
        assert!(analysis.has_power);
        assert!(analysis.markers.is_empty());
        assert_eq!(power_extent(&record), Some(0.));
        assert!(power_chart_shape(crate::THEMES[0], &record, &analysis, None).is_some());
        assert!(readout(&record, &analysis, None).contains("heater 0.0"));
        record.heater_power.fill(None);
        assert_eq!(power_extent(&record), None);
        assert!(!analyze(&record).unwrap().has_power);
    }

    #[test]
    fn replay_speeds_cover_quarter_to_eight_and_zoom_pan_clamps() {
        assert_eq!(SPEEDS[0], 0.25);
        assert_eq!(*SPEEDS.last().unwrap(), 8.0);
        let mut state = ReplayState::new("x");
        let mut seen = Vec::new();
        for _ in 0..SPEEDS.len() {
            seen.push(state.speed());
            state.cycle_speed();
        }
        assert_eq!(seen, [1.0, 2.0, 4.0, 8.0, 0.25, 0.5]);
        state.zoom_in();
        state.zoom_in();
        assert_eq!(state.zoom, 4.);
        let (a, b) = state.window();
        assert!((a - 0.375).abs() < 1e-9 && (b - 0.625).abs() < 1e-9);
        state.pan(5.);
        let (a, _) = state.window();
        assert!((a - 0.75).abs() < 1e-9, "bounded right edge: {a}");
        state.pan(-5.);
        let (a, _) = state.window();
        assert!(a.abs() < 1e-9, "bounded left edge: {a}");
        for _ in 0..8 { state.zoom_in(); }
        assert_eq!(state.zoom, MAX_ZOOM);
        state.reset_zoom();
        assert_eq!(state.window(), (0., 1.));
    }

    thread_local! {
        static TEST_RECORD: std::cell::RefCell<Option<SessionRecord>> = const { std::cell::RefCell::new(None) };
    }
    fn test_view(s: &State, _: &mut rune::Cx<State>) -> El {
        TEST_RECORD.with(|record| {
            let record = record.borrow();
            view(crate::THEMES[0], &s.experience, record.as_ref().expect("record"), 0x79ebdd)
        })
    }

    #[test]
    fn replay_keyboard_seek_has_explicit_axis_legend_without_device_actions() {
        let record = fixture();
        let duration = analyze(&record).unwrap().duration;
        TEST_RECORD.with(|slot| *slot.borrow_mut() = Some(record));
        let mut rt = Runtime::new(State::default(), test_view, (440., 1000.), Env::new(true, 1.));
        rt.frame(0.);
        let elements = rt.elements();
        for legend in ["Actual", "Target", "Vertical scale: 70–644 °F"] {
            assert!(elements.iter().any(|e| e.text.as_deref()==Some(legend)), "missing legend {legend}");
        }
        rt.focus_by_role("slider", &format!("Replay timeline, 0.0 of {duration:.1} seconds"));
        for (key, expected) in [(rune::Key::Right,1.),(rune::Key::End,duration),(rune::Key::Home,0.)] {
            rt.key(rune::KeyEvent {key, mods:rune::Mods::NONE});
            rt.frame(0.1);
            assert_eq!(rt.state.experience.replay.as_ref().unwrap().position_s, expected);
        }
        assert_eq!(rt.state.bridge.pending_count(),0);
    }

    #[test]
    fn replay_view_controls_scrub_hover_zoom_and_advance_playback() {
        let record = fixture();
        TEST_RECORD.with(|slot| *slot.borrow_mut() = Some(record.clone()));
        let mut rt = Runtime::new(
            State::default(),
            test_view,
            (900., 1400.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        for key in ["session-replay", "replay-speed", "replay-scrubber", "replay-plot", "replay-readout", "replay-temperature-chart", "replay-power-chart"] {
            assert!(rt.find(key).is_some(), "missing {key}");
        }
        let click = |rt: &mut Runtime<State>, key: &str| {
            let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.1);
        };
        click(&mut rt, "session-replay");
        let before = rt.state.experience.replay.as_ref().unwrap().position_s;
        rt.update(|s, _| {
            s.page = 4;
            s.selected_session_detail = Some(record.clone());
            let st = s.experience.replay.as_mut().unwrap();
            st.playing = true;
            st.position_s = 5.;
            st.last_tick = Some(Instant::now() - Duration::from_millis(120));
        });
        rt.update(|s, tx| { assert!(super::tick(s, tx)); });
        let pos = rt.state.experience.replay.as_ref().unwrap().position_s;
        assert!(pos > 5.05 && before == 0., "playback advanced: {pos}");
        let mut speeds = Vec::new();
        for _ in 0..6 {
            click(&mut rt, "replay-speed");
            speeds.push(rt.state.experience.replay.as_ref().unwrap().speed());
        }
        assert!(speeds.contains(&2.) && speeds.contains(&8.) && speeds.contains(&0.25), "{speeds:?}");
        click(&mut rt, "replay-zoom-in");
        assert_eq!(rt.state.experience.replay.as_ref().unwrap().zoom, 2.);
        click(&mut rt, "replay-pan-right");
        assert!(rt.state.experience.replay.as_ref().unwrap().center > 0.5);
        click(&mut rt, "replay-zoom-reset");
        assert_eq!(rt.state.experience.replay.as_ref().unwrap().zoom, 1.);
        let rect = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("replay-scrubber")).unwrap().rect;
        let y = rect[1] + rect[3] * 0.5;
        rt.pointer_down(rect[0] + rect[2] * 0.1, y);
        rt.pointer_move(rect[0] + rect[2] * 0.5, y);
        rt.pointer_up(rect[0] + rect[2] * 0.5, y);
        rt.frame(0.2);
        let pos = rt.state.experience.replay.as_ref().unwrap().position_s;
        assert!((pos - 20.).abs() < 3., "scrubbed position: {pos}");
        let plot = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("replay-plot")).unwrap().rect;
        // Hover well inside a contiguous sample run, rather than its gap boundary.
        rt.pointer_move(plot[0] + plot[2] * 0.6, plot[1] + plot[3] * 0.5);
        rt.frame(0.2);
        let hover = rt.state.experience.replay.as_ref().unwrap().hover_s.expect("hover readout");
        assert!((hover - 24.).abs() < 3., "hover time: {hover}");
        let readout_text = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("replay-readout")).and_then(|e| e.text).unwrap_or_default();
        assert!(readout_text.contains("actual") && readout_text.contains("target"), "{readout_text}");
    }
}

