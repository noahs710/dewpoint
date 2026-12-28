//! Headless-only synthetic scored modal fixture, no actual record, device or store.
//! Numbers reproduce the existing visual reference's layout and are not measured telemetry.
use dewpoint_core::{
    achievements::{ACHIEVEMENTS, AchievementView},
    scoring::{DrawEstimate, ScoreBreakdown, SessionMetrics},
    session::SessionRecord,
    snapshot::Snapshot,
};
pub fn scored_result_fixture(mut s: Snapshot) -> Snapshot {
    let stamp = "2000-01-01T19:38:00+00:00";
    let mut record = SessionRecord::new(
        "synthetic-scored-result",
        stamp,
        "2000-01-01T19:38:15+00:00",
    );
    record.profile_name = "Synthetic result fixture".into();
    record.planned_duration_s = 15.0;
    record.target_temp_f = 500.0;
    record.score=Some(ScoreBreakdown{total:98.4,grade:"S+".into(),xp:98,stability:4.8,precision:0.0,extraction:9.9,completion:10.0,smoothness:5.0,consistency:44.2,pull:24.5,scoring_version:2,tags:["Perfect Session","Quick Rip","Steady Hand","Big Pull","Full Extraction"].iter().map(|x|x.to_string()).collect(),summary:"Synthetic scored fixture — representative score layout only; no physical device or recorded session.".into(),metrics:SessionMetrics{duration_s:15.0,planned_duration_s:15.0,avg_temp_f:500.0,mean_abs_error_f:12.0,pull_f:78.2,stability_f:1.0,extraction_pct:99.0,completion_pct:100.0,..Default::default()},draw_estimate:Some(DrawEstimate{events:2,consistency_pct:98.2}),..Default::default()});
    s.celebrations = ACHIEVEMENTS
        .iter()
        .filter(|d| matches!(d.id, "quick_rip" | "s_plus"))
        .map(|d| AchievementView {
            id: d.id.into(),
            name: d.name.into(),
            description: d.description.into(),
            icon: d.icon.into(),
            tier: d.tier,
            category: d.category,
            goal: d.goal,
            progress: d.goal,
            unlocked_at: Some(stamp.into()),
            unlocked: true,
        })
        .collect();
    s.last_result = Some(record);
    s
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scored_fixture_is_explicitly_synthetic_and_no_store() {
        let s = scored_result_fixture(Snapshot::default());
        let r = s.last_result.unwrap();
        assert_eq!(r.grade(), "S+");
        assert_eq!(r.total(), 98.4);
        assert_eq!(r.tags().len(), 5);
        assert_eq!(s.celebrations.len(), 2);
        assert!(r.display_title().contains("Synthetic"));
        assert!(r.trace.is_empty());
        assert!(s.device.is_none());
    }
}
