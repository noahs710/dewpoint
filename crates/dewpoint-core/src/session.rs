use crate::fields::Family;
use crate::scoring::{measured_recording, ScoreBreakdown, SessionKind, TracePoint};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRecord {
    pub id: String,
    pub started_at: String,
    pub ended_at: String,
    pub device_name: String,
    pub device_serial: String,
    pub family: Family,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamber: Option<crate::fields::ChamberType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_start: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_end: Option<u8>,
    #[serde(default)]
    pub kind: SessionKind,
    #[serde(default)]
    pub profile_slot: Option<u8>,
    #[serde(default)]
    pub profile_name: String,
    #[serde(default)]
    pub curve_id: Option<String>,
    #[serde(default)]
    pub curve_name: Option<String>,
    pub planned_duration_s: f64,
    pub target_temp_f: f64,
    #[serde(default)]
    pub trace: Vec<TracePoint>,
    #[serde(default)]
    pub heater_power: Vec<Option<f64>>,
    #[serde(default)]
    pub score: Option<ScoreBreakdown>,
}

#[derive(Debug)]
pub struct SessionIndex {
    pub summary: crate::snapshot::SessionSummary,
    pub serial: String,
    pub chamber: Option<crate::fields::ChamberType>,
    pub battery_drop: Option<u8>,
    pub version: Option<u32>,
    pub overshoot: Option<f64>,
}

impl From<&SessionRecord> for SessionIndex {
    fn from(r: &SessionRecord) -> Self {
        Self {
            summary: r.into(),
            serial: r.device_serial.clone(),
            chamber: r.chamber,
            battery_drop: r.battery_start.zip(r.battery_end).and_then(|(a,b)| (a <= 100).then(|| a.checked_sub(b)).flatten()),
            version: r.score.as_ref().map(|s| s.scoring_version),
            overshoot: r.score.as_ref().filter(|s| s.metrics.samples >= 2 && r.trace.len() >= 2)
                .map(|s| s.metrics.overshoot_f).filter(|n| n.is_finite()),
        }
    }
}

impl SessionRecord {
    pub fn new(id: impl Into<String>, started_at: impl Into<String>, ended_at: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            started_at: started_at.into(),
            ended_at: ended_at.into(),
            device_name: String::new(),
            device_serial: String::new(),
            family: Family::Peak,
            chamber: None,
            battery_start: None,
            battery_end: None,
            kind: SessionKind::Profile,
            profile_slot: None,
            profile_name: String::new(),
            curve_id: None,
            curve_name: None,
            planned_duration_s: 0.0,
            target_temp_f: 0.0,
            trace: Vec::new(),
            heater_power: Vec::new(),
            score: None,
        }
    }

    pub fn finalize(&mut self) {
        self.finalize_with_elapsed(None);
    }

    pub(crate) fn finalize_with_elapsed(&mut self, active_s: Option<f64>) {
        // Never silently replace a stored historical v0-v2 score.
        if self.score.as_ref().is_some_and(|s| s.scoring_version < crate::scoring::SCORING_VERSION) {
            return;
        }
        self.score = Some(measured_recording(&self.trace, &self.heater_power, self.planned_duration_s, active_s));
    }

    pub fn grade(&self) -> &str {
        self.score.as_ref().map(|s| s.grade.as_str()).unwrap_or("-")
    }

    pub fn total(&self) -> f64 {
        self.score.as_ref().map(|s| s.total).unwrap_or(0.0)
    }

    pub fn xp(&self) -> u32 {
        self.score.as_ref().map(|s| s.xp).unwrap_or(0)
    }

    pub fn tags(&self) -> &[String] {
        self.score.as_ref().map(|s| s.tags.as_slice()).unwrap_or(&[])
    }

    pub fn duration_s(&self) -> f64 {
        if let Some(m) = self.score.as_ref().and_then(|s| s.measurement) {
            return m.observed_elapsed_s.or(m.observed_window_s).unwrap_or(0.);
        }
        self.score
            .as_ref()
            .map(|s| s.metrics.duration_s)
            .filter(|d| *d > 0.5)
            .unwrap_or(self.planned_duration_s)
    }

    pub fn display_title(&self) -> String {
        if let Some(c) = &self.curve_name {
            if !c.trim().is_empty() {
                return c.clone();
            }
        }
        if !self.profile_name.trim().is_empty() {
            return self.profile_name.clone();
        }
        if let Some(s) = self.profile_slot {
            return format!("Slot {}", s + 1);
        }
        "Quick session".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finalize_scores_and_roundtrips() {
        let mut rec = SessionRecord::new("abc", "2026-12-26T10:00:00Z", "2026-12-26T10:00:45Z");
        rec.planned_duration_s = 45.0;
        rec.target_temp_f = 500.0;
        for i in 0..=45 {
            rec.trace.push(TracePoint { t: i as f64, target_f: 500.0, actual_f: 465.0 });
        }
        rec.finalize();
        assert_eq!(rec.grade(), "-", "{:?}", rec.score);
        assert_eq!(rec.xp(), 0);
        let score = rec.score.as_ref().unwrap();
        assert_eq!(score.scoring_version, 3);
        assert_eq!(score.measurement.unwrap().mean_abs_error_f, Some(35.0));
        assert_eq!(score.measurement.unwrap().target_tracking_pct, Some(0.0));
        let json = serde_json::to_string(&rec).unwrap();
        let back: SessionRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, "abc");
        assert_eq!(back.grade(), "-");
        assert_eq!(back.score, rec.score);
    }

    #[test]
    fn finalize_empty_and_non_finite_traces_score_zero() {
        let mut rec = SessionRecord::new("empty", "2026-12-26T10:00:00Z", "2026-12-26T10:00:01Z");
        rec.planned_duration_s = 0.0;
        rec.finalize();
        let score = rec.score.as_ref().expect("empty trace still stores a breakdown");
        assert_eq!((score.total, score.grade.as_str(), score.xp), (0.0, "-", 0));
        assert_eq!(score.metrics.planned_duration_s, 0.0);
        assert_eq!(score.measurement.unwrap().planned_s, None);
        assert!(score.tags.is_empty());
        assert!(!score.summary.is_empty());
        assert_eq!(rec.grade(), "-");
        assert_eq!(rec.total(), 0.0);
        assert_eq!(rec.xp(), 0);
        assert!(rec.tags().is_empty());

        rec.planned_duration_s = f64::NAN;
        rec.finalize();
        assert_eq!(rec.score.as_ref().unwrap().measurement.unwrap().planned_s, None);
        rec.planned_duration_s = -10.0;
        rec.finalize();
        assert_eq!(rec.score.as_ref().unwrap().measurement.unwrap().planned_s, None);

        let mut bad = SessionRecord::new("bad", "2026-12-26T10:00:00Z", "2026-12-26T10:00:01Z");
        bad.planned_duration_s = 30.0;
        bad.trace = vec![
            TracePoint { t: f64::NAN, target_f: 490.0, actual_f: 490.0 },
            TracePoint { t: 1.0, target_f: 490.0, actual_f: f64::INFINITY },
        ];
        bad.finalize();
        let s = bad.score.as_ref().unwrap();
        assert_eq!((s.total, s.grade.as_str(), s.xp, s.metrics.samples), (0.0, "-", 0, 0));
        assert_eq!(s.metrics.planned_duration_s, 30.0);
    }

    #[test]
    fn legacy_score_is_not_recomputed_by_finalize() {
        let mut r = SessionRecord::new("legacy", "2026-12-26T10:00:00Z", "2026-12-26T10:00:45Z");
        r.trace.push(TracePoint { t: 0., target_f: 500., actual_f: 480. });
        let legacy: ScoreBreakdown = serde_json::from_str(r#"{"scoring_version":2,"total":89.5,"grade":"A","xp":90,"extraction":10.0,"completion":9.0}"#).unwrap();
        r.score = Some(legacy.clone());
        r.finalize();
        assert_eq!(r.score, Some(legacy));
    }

    #[test]
    fn fallbacks_before_finalize() {
        let mut rec = SessionRecord::new("raw", "2026-12-26T10:00:00Z", "2026-12-26T10:00:20Z");
        rec.planned_duration_s = 37.0;
        assert!(rec.score.is_none());
        assert_eq!(rec.grade(), "-");
        assert_eq!(rec.total(), 0.0);
        assert_eq!(rec.xp(), 0);
        assert!(rec.tags().is_empty());
        assert_eq!(rec.duration_s(), 37.0);
    }

    #[test]
    fn display_title_prefers_named_curve_then_profile_then_slot() {
        let mut rec = SessionRecord::new("t", "2026-12-26T10:00:00Z", "2026-12-26T10:00:01Z");
        assert_eq!(rec.display_title(), "Quick session");
        rec.profile_slot = Some(0);
        assert_eq!(rec.display_title(), "Slot 1");
        rec.profile_slot = Some(3);
        assert_eq!(rec.display_title(), "Slot 4");
        rec.profile_name = "   ".into();
        assert_eq!(rec.display_title(), "Slot 4");
        rec.profile_name = "Low Temp".into();
        assert_eq!(rec.display_title(), "Low Temp");
        rec.curve_name = Some(String::new());
        assert_eq!(rec.display_title(), "Low Temp");
        rec.curve_name = Some("  ".into());
        assert_eq!(rec.display_title(), "Low Temp");
        rec.curve_name = Some("Ramp to Mars".into());
        assert_eq!(rec.display_title(), "Ramp to Mars");
        rec.profile_slot = None;
        rec.profile_name.clear();
        rec.curve_name = Some("".into());
        assert_eq!(rec.display_title(), "Quick session");
    }

    #[test]
    fn legacy_store_json_loads_with_defaults() {
        let mut rec = SessionRecord::new("old", "2026-01-02T03:04:05Z", "2026-01-02T03:04:50Z");
        rec.device_name = "Peak Pro".into();
        rec.device_serial = "PPX123".into();
        rec.planned_duration_s = 45.0;
        rec.target_temp_f = 490.0;
        rec.trace.push(TracePoint { t: 0.0, target_f: 490.0, actual_f: 490.0 });
        rec.score = Some(crate::scoring::score_session(&rec.trace, rec.planned_duration_s, rec.kind));

        let mut value = serde_json::to_value(&rec).unwrap();
        let obj = value.as_object_mut().unwrap();
        for newer in ["kind", "profile_slot", "profile_name", "curve_id", "curve_name", "trace", "score"] {
            obj.remove(newer);
        }
        let legacy: SessionRecord = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(legacy.kind, SessionKind::Profile);
        assert_eq!(legacy.profile_slot, None);
        assert_eq!(legacy.profile_name, "");
        assert_eq!(legacy.curve_id, None);
        assert_eq!(legacy.curve_name, None);
        assert!(legacy.trace.is_empty());
        assert!(legacy.score.is_none());
        assert_eq!(legacy.grade(), "-");
        assert_eq!(legacy.planned_duration_s, 45.0);

        let mut score_value = serde_json::to_value(rec.score.as_ref().unwrap()).unwrap();
        let score_obj = score_value.as_object_mut().unwrap();
        for newer in ["tags", "xp", "smoothness", "completion", "summary", "metrics", "extraction", "precision", "stability"] {
            score_obj.remove(newer);
        }
        let score: ScoreBreakdown = serde_json::from_value(score_value).unwrap();
        assert_eq!(score.total, rec.total());
        assert_eq!(score.grade, rec.grade());
        assert!(score.tags.is_empty() && score.xp == 0 && score.summary.is_empty());
        assert_eq!(score.metrics, crate::scoring::SessionMetrics::default());

        let old_score_json = r#"{"total":88.5,"grade":"A","xp":89}"#;
        let score: ScoreBreakdown = serde_json::from_str(old_score_json).unwrap();
        assert_eq!((score.total, score.grade.as_str(), score.xp), (88.5, "A", 89));
        assert!(score.tags.is_empty());
        assert_eq!((score.scoring_version, score.consistency, score.pull), (0, 0.0, 0.0));
        let legacy_v1 = r#"{"total":88.5,"grade":"A","xp":89,"stability":28.0,"precision":27.5,"extraction":13.0,"completion":12.0,"smoothness":8.0,"metrics":{}}"#;
        let legacy: ScoreBreakdown = serde_json::from_str(legacy_v1).unwrap();
        assert_eq!(legacy.scoring_version, 0);
        assert_eq!((legacy.stability, legacy.precision, legacy.extraction, legacy.completion, legacy.smoothness), (28.0, 27.5, 13.0, 12.0, 8.0));
        assert_eq!((legacy.consistency, legacy.pull, legacy.metrics.pull_f), (0.0, 0.0, 0.0));
        let metrics: crate::scoring::SessionMetrics = serde_json::from_str("{}").unwrap();
        assert_eq!(metrics, crate::scoring::SessionMetrics::default());

        let round: SessionRecord = serde_json::from_str(&serde_json::to_string(&rec).unwrap()).unwrap();
        assert_eq!(round, rec);
    }
}
