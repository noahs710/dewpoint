use crate::scoring::SessionKind;
use crate::session::SessionRecord;
use chrono::{DateTime, Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Public JSON contract for the rotating daily challenge (consumed by the UI and REST API).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DailyInfo {
    pub date: String,
    pub id: String,
    pub title: String,
    pub description: String,
    pub icon: String,
    pub progress: f64,
    pub goal: f64,
    pub unit: String,
    pub completed: bool,
    pub reward_xp: u32,
    pub streak: u32,
    /// Current completed card is collapsed, not removed or forfeited.
    #[serde(default)]
    pub dismissed: bool,
    /// Another distinct challenge is already qualified by today's recorded history.
    #[serde(default)]
    pub can_reroll: bool,
    /// One-based number of the current completed round (the original is round 1).
    #[serde(default)]
    pub round: u32,
    /// Bonus XP actually credited today, independent of session-history deletion.
    #[serde(default)]
    pub earned_xp_today: u32,
    /// Retired rules apply only to already-recorded historical data, never
    /// a progress objective or encouragement for a new telemetry session.
    #[serde(default)]
    pub retired: bool,
}

impl DailyInfo {
    /// Runtime presentation preserves historical earned claims but exposes no
    /// impossible or heat-seeking objective for measured-only sessions.
    pub fn retired_presentation(mut self) -> Self {
        self.retired = true;
        if self.completed {
            self.description = "Historical scoring reward. New telemetry records do not qualify.".into();
        } else {
            self.title = "Legacy challenges retired".into();
            self.description = "New recordings show measured telemetry only. Previously earned XP is retained.".into();
            self.progress = 0.;
            self.goal = 0.;
            self.unit.clear();
            self.reward_xp = 0;
            self.can_reroll = false;
            self.dismissed = false;
            self.round = 0;
        }
        self
    }
}

/// A stable per-date reward identity: amount is always derived from the catalogue,
/// not stored as a caller-controlled number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyClaim {
    pub date: String,
    pub id: String,
}

/// Which completed challenge card the user last selected for this date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailySelection {
    pub date: String,
    pub id: String,
    #[serde(default)]
    pub dismissed: bool,
}

/// Additive daily ledger. The preexisting completed-date list credits the base
/// challenge and streak; only additional challenge IDs are stored here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyState {
    #[serde(default)]
    pub bonus_claims: Vec<DailyClaim>,
    #[serde(default)]
    pub selection: Option<DailySelection>,
}

/// Static definition of one challenge in the 7-day rotation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChallengeDef {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// Phosphor icon constant name.
    pub icon: &'static str,
    pub goal: f64,
    pub unit: &'static str,
    pub reward_xp: u32,
}

/// Rotation order is fixed: day index = date.num_days_from_ce() % 7.
pub const CHALLENGES: &[ChallengeDef] = &[
    ChallengeDef {
        id: "terp_tuesday",
        title: "Terp Tuesday",
        description: "Complete 2 sessions at or below 470 F or tagged Terp Purist.",
        icon: "LEAF",
        goal: 2.0,
        unit: "sessions",
        reward_xp: 50,
    },
    ChallengeDef {
        id: "cloud_day",
        title: "Cloud Day",
        description: "Finish a session averaging 520 F or hotter.",
        icon: "CLOUD",
        goal: 1.0,
        unit: "sessions",
        reward_xp: 50,
    },
    ChallengeDef {
        id: "curve_craft",
        title: "Curve Craft",
        description: "Complete a heat curve run with at least 90% completion.",
        icon: "CHART_LINE",
        goal: 1.0,
        unit: "runs",
        reward_xp: 60,
    },
    ChallengeDef {
        id: "steady_hands",
        title: "Steady Hands",
        description: "Earn an A or better with a temperature swing of 8 F or less.",
        icon: "WAVE_SINE",
        goal: 1.0,
        unit: "sessions",
        reward_xp: 60,
    },
    ChallengeDef {
        id: "full_spectrum",
        title: "Full Spectrum",
        description: "Historical score: 85% in the fixed temperature band and 95% of planned time.",
        icon: "GAUGE",
        goal: 1.0,
        unit: "sessions",
        reward_xp: 60,
    },
    ChallengeDef {
        id: "hot_start",
        title: "Hot Start",
        description: "Finish a profile session averaging 500 F or hotter with a B or better.",
        icon: "FLAME",
        goal: 1.0,
        unit: "sessions",
        reward_xp: 50,
    },
    ChallengeDef {
        id: "long_haul",
        title: "Long Haul",
        description: "Complete a session lasting 60 seconds or longer.",
        icon: "LIGHTNING",
        goal: 1.0,
        unit: "sessions",
        reward_xp: 60,
    },
];

/// Local calendar date as YYYY-MM-DD.
pub fn local_date(now: DateTime<Local>) -> String {
    now.format("%Y-%m-%d").to_string()
}

/// Local calendar date (YYYY-MM-DD) of a session's RFC3339 start timestamp.
pub fn session_local_date(started_at: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(started_at)
        .ok()
        .map(|d| local_date(d.with_timezone(&Local)))
}

/// The challenge definition and rotation index for a date.
pub fn challenge_for_date(date: NaiveDate) -> (&'static ChallengeDef, usize) {
    let index = date.num_days_from_ce().rem_euclid(7) as usize;
    (&CHALLENGES[index], index)
}

fn grade_at_least_b(grade: &str) -> bool {
    matches!(grade, "S+" | "S" | "A" | "B")
}

fn grade_at_least_a(grade: &str) -> bool {
    matches!(grade, "S+" | "S" | "A")
}

/// Whether a single finalized session satisfies the rule for the given rotation index.
fn session_counts(index: usize, r: &SessionRecord) -> bool {
    let Some(sc) = &r.score else {
        return false;
    };
    // V3 is telemetry, not consumption/skill evidence. Preserve historic
    // completed claims, but don't qualify new recordings for legacy rewards.
    if sc.scoring_version >= crate::scoring::SCORING_VERSION {
        return false;
    }
    let m = &sc.metrics;
    match index {
        0 => m.completion_pct >= 90.0 && (sc.tags.iter().any(|t| t == "Terp Purist") || m.max_temp_f <= 470.0),
        1 => m.completion_pct >= 90.0 && m.avg_temp_f >= 520.0,
        2 => r.kind == SessionKind::Curve && m.completion_pct >= 90.0,
        3 => grade_at_least_a(&sc.grade) && m.stability_f <= 8.0,
        4 => m.extraction_pct >= 85.0 && m.completion_pct >= 95.0,
        5 => r.kind == SessionKind::Profile && m.completion_pct >= 90.0 && m.avg_temp_f >= 500.0 && grade_at_least_b(&sc.grade),
        6 => m.duration_s >= 60.0 && m.completion_pct >= 90.0,
        _ => false,
    }
}

fn parse_completed_date(raw: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok()
}

fn streak_ending(today: NaiveDate, completed: bool, completed_dates: &[String]) -> u32 {
    let mut days: Vec<NaiveDate> = completed_dates.iter().filter_map(|d| parse_completed_date(d)).collect();
    if completed && !days.contains(&today) {
        days.push(today);
    }
    let mut cursor = if completed { today } else { today.pred_opt().unwrap_or(today) };
    let mut streak = 0u32;
    while days.contains(&cursor) {
        streak += 1;
        match cursor.pred_opt() {
            Some(prev) => cursor = prev,
            None => break,
        }
    }
    streak
}

/// Valid unique completed dates, optionally bounded by the observed local date.
fn completed_days(completed_dates: &[String], today: NaiveDate) -> BTreeSet<NaiveDate> {
    completed_dates.iter().filter_map(|d| parse_completed_date(d)).filter(|d| *d <= today).collect()
}

fn challenge_index(id: &str) -> Option<usize> {
    CHALLENGES.iter().position(|c| c.id == id)
}

/// Only known non-base IDs on a recorded base-completion date are rewardable.
/// A duplicate, malformed date, future claim, unknown ID or orphaned bonus
/// cannot inflate XP. Earned claims survive deletion of the source sessions.
fn valid_bonus_claims(state: &DailyState, days: &BTreeSet<NaiveDate>) -> BTreeSet<(NaiveDate, usize)> {
    state.bonus_claims.iter().filter_map(|claim| {
        let date = parse_completed_date(&claim.date)?;
        let index = challenge_index(&claim.id)?;
        (days.contains(&date) && index != challenge_for_date(date).1).then_some((date, index))
    }).collect()
}

/// The daily bonus was always advertised but previously did not contribute to
/// total XP. Legacy base-completion dates need no migration or duplicate credit.
pub fn total_reward_xp(completed_dates: &[String], state: &DailyState, today: NaiveDate) -> u32 {
    let days = completed_days(completed_dates, today);
    let mut xp = 0u32;
    for date in &days {
        xp = xp.saturating_add(challenge_for_date(*date).0.reward_xp);
    }
    for (_, index) in valid_bonus_claims(state, &days) {
        xp = xp.saturating_add(CHALLENGES[index].reward_xp);
    }
    xp
}

fn progress_by_challenge(sessions: &[SessionRecord], date: NaiveDate) -> [f64; CHALLENGES.len()] {
    // Parse each record's date only once, even when considering alternates for
    // the frequently published dashboard. Duplicate IDs cannot add progress.
    let mut ids = BTreeSet::new();
    let mut progress = [0.0; CHALLENGES.len()];
    for r in sessions {
        if r.id.trim().is_empty() || r.trace.is_empty() || r.score.is_none()
            || DateTime::parse_from_rfc3339(&r.started_at).ok().map(|d| d.with_timezone(&Local).date_naive()) != Some(date) || !ids.insert(r.id.trim()) {
            continue;
        }
        for (index, def) in CHALLENGES.iter().enumerate() {
            if progress[index] < def.goal && session_counts(index, r) {
                progress[index] = (progress[index] + 1.0).min(def.goal);
            }
        }
    }
    progress
}

fn credited_today(completed_dates: &[String], state: &DailyState, today: NaiveDate) -> BTreeSet<usize> {
    let (base, base_recorded) = (challenge_for_date(today).1,
        completed_dates.iter().filter_map(|d| parse_completed_date(d)).any(|d| d == today));
    let mut credited = BTreeSet::new();
    if base_recorded {
        credited.insert(base);
        for claim in &state.bonus_claims {
            if parse_completed_date(&claim.date) != Some(today) { continue; }
            if let Some(index) = challenge_index(&claim.id) {
                credited.insert(index);
            }
        }
    }
    credited
}

fn current_index(state: &DailyState, today: NaiveDate, credited: &BTreeSet<usize>) -> usize {
    let base = challenge_for_date(today).1;
    state.selection.as_ref().and_then(|selection| {
        if parse_completed_date(&selection.date) != Some(today) { return None; }
        let index = challenge_index(&selection.id)?;
        credited.contains(&index).then_some(index)
    }).unwrap_or(base)
}

/// Deterministically consider other distinct, already-earned objectives. We
/// never expose a rerolled target that would ask for additional device use.
fn next_eligible(progress: &[f64; CHALLENGES.len()], current: usize, credited: &BTreeSet<usize>) -> Option<usize> {
    if credited.is_empty() { return None; }
    (1..CHALLENGES.len()).map(|step| (current + step) % CHALLENGES.len())
        .find(|index| !credited.contains(index) && progress[*index] >= CHALLENGES[*index].goal)
}

/// Evaluate the current date/selection, including persistent credited rewards.
pub fn evaluate_with_state(sessions: &[SessionRecord], today: NaiveDate, completed_dates: &[String], state: &DailyState) -> DailyInfo {
    let (_, base_index) = challenge_for_date(today);
    let date = today.format("%Y-%m-%d").to_string();
    let credited = credited_today(completed_dates, state, today);
    let index = current_index(state, today, &credited);
    let def = &CHALLENGES[index];
    let all_progress = progress_by_challenge(sessions, today);
    let progress = all_progress[index];
    let completed = credited.contains(&index) || (index == base_index && progress >= def.goal);
    let streak = streak_ending(today, completed || credited.contains(&base_index), completed_dates);
    let dismissed = completed && credited.contains(&index) && state.selection.as_ref().is_some_and(|selection| {
        parse_completed_date(&selection.date) == Some(today) && selection.id == def.id && selection.dismissed
    });
    DailyInfo {
        date: date.clone(),
        id: def.id.to_string(),
        title: def.title.to_string(),
        description: def.description.to_string(),
        icon: def.icon.to_string(),
        progress,
        goal: def.goal,
        unit: def.unit.to_string(),
        completed,
        reward_xp: def.reward_xp,
        streak,
        dismissed,
        can_reroll: completed && next_eligible(&all_progress, index, &credited).is_some(),
        round: (credited.len() as u32).max(1),
        earned_xp_today: credited.iter().map(|index| CHALLENGES[*index].reward_xp).sum(),
        retired: false,
    }
}

/// Original public base-only evaluator; legacy callers need not supply a ledger.
pub fn evaluate(sessions: &[SessionRecord], today: NaiveDate, completed_dates: &[String]) -> DailyInfo {
    evaluate_with_state(sessions, today, completed_dates, &DailyState::default())
}

/// Record the rotation's base completion exactly once, for XP and streak.
/// The prior completed-date list includes legacy saves and is the sole base
/// reward identity; normalized duplicate dates do not create another credit.
pub fn record_base_completion(sessions: &[SessionRecord], today: NaiveDate, completed_dates: &mut Vec<String>) -> bool {
    if completed_dates.iter().filter_map(|d| parse_completed_date(d)).any(|d| d == today) { return false; }
    let (base, index) = challenge_for_date(today);
    let date = today.format("%Y-%m-%d").to_string();
    if progress_by_challenge(sessions, today)[index] < base.goal { return false; }
    completed_dates.push(date);
    true
}

/// Credit the next available *already qualified* alternate once. A failed reroll
/// leaves the current selection and ledger untouched.
pub fn reroll(sessions: &[SessionRecord], today: NaiveDate, completed_dates: &[String], state: &mut DailyState) -> Option<DailyInfo> {
    let credited = credited_today(completed_dates, state, today);
    let current = current_index(state, today, &credited);
    if !credited.contains(&current) { return None; }
    let date = today.format("%Y-%m-%d").to_string();
    let progress = progress_by_challenge(sessions, today);
    let index = next_eligible(&progress, current, &credited)?;
    let id = CHALLENGES[index].id.to_string();
    state.bonus_claims.push(DailyClaim { date: date.clone(), id: id.clone() });
    state.selection = Some(DailySelection { date, id, dismissed: false });
    Some(evaluate_with_state(sessions, today, completed_dates, state))
}

/// Collapse or restore a completed challenge card, without forfeiting any XP.
/// Returns None for an uncompleted current challenge; otherwise whether state changed.
pub fn set_dismissed(today: NaiveDate, completed_dates: &[String], state: &mut DailyState, dismissed: bool) -> Option<bool> {
    let credited = credited_today(completed_dates, state, today);
    let current = current_index(state, today, &credited);
    if !credited.contains(&current) { return None; }
    let selected = DailySelection {
        date: today.format("%Y-%m-%d").to_string(),
        id: CHALLENGES[current].id.to_string(),
        dismissed,
    };
    if state.selection.as_ref() == Some(&selected) { return Some(false); }
    state.selection = Some(selected);
    Some(true)
}

/// Convenience wrapper that takes the date as YYYY-MM-DD.
pub fn evaluate_for(sessions: &[SessionRecord], date_str: &str, completed_dates: &[String]) -> DailyInfo {
    let date = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d").unwrap_or_else(|_| Local::now().date_naive());
    evaluate(sessions, date, completed_dates)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::Family;
    use crate::scoring::TracePoint;

    const ICONS: [&str; 10] = ["LEAF", "FLAME", "CHART_LINE", "GAUGE", "LIGHTNING", "WAVE_SINE", "CLOUD", "STAR", "SUN", "MOON"];

    fn fmt_date(d: NaiveDate) -> String {
        d.format("%Y-%m-%d").to_string()
    }

    fn date_with_index(start: NaiveDate, want: usize) -> NaiveDate {
        (0..7)
            .map(|d| start + chrono::Duration::days(d))
            .find(|d| challenge_for_date(*d).1 == want)
            .expect("index in rotation")
    }

    fn traced(
        day: NaiveDate,
        hour: u32,
        kind: SessionKind,
        planned_s: f64,
        trace_s: f64,
        target_f: f64,
        actual: impl Fn(f64) -> f64,
    ) -> SessionRecord {
        let naive = day.and_hms_opt(hour, 0, 0).unwrap();
        let dt = naive.and_local_timezone(Local).earliest().expect("local time");
        let started = dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string();
        let ended = (dt + chrono::Duration::seconds(trace_s.round() as i64))
            .format("%Y-%m-%dT%H:%M:%S%:z")
            .to_string();
        let mut r = SessionRecord::new(format!("s-{}-{hour}-{}", fmt_date(day), trace_s as i64), started, ended);
        r.family = Family::Peak;
        r.kind = kind;
        r.planned_duration_s = planned_s;
        r.target_temp_f = target_f;
        let mut t = 0.0;
        while t <= trace_s + 1e-9 {
            r.trace.push(TracePoint { t, target_f, actual_f: actual(t) });
            t += 1.0;
        }
        r.score = Some(crate::scoring::score_session(&r.trace, r.planned_duration_s, r.kind));
        r
    }

    fn flat(day: NaiveDate, hour: u32, kind: SessionKind, planned_s: f64, temp_f: f64) -> SessionRecord {
        traced(day, hour, kind, planned_s, planned_s, temp_f, |_| temp_f)
    }

    #[test]
    fn retired_runtime_presentation_contains_no_active_objective_and_keeps_earned_rewards() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let raw = evaluate(&[], day, &[]);
        let retired = raw.retired_presentation();
        assert!(retired.retired && !retired.completed);
        assert_eq!(retired.title, "Legacy challenges retired");
        assert_eq!((retired.progress, retired.goal, retired.reward_xp), (0., 0., 0));
        assert!(!retired.can_reroll);
        assert!(retired.unit.is_empty());
        let dates = vec![fmt_date(day)];
        let original = evaluate(&[], day, &dates);
        let earned = original.clone().retired_presentation();
        assert!(earned.retired && earned.completed);
        assert_eq!(earned.earned_xp_today, original.earned_xp_today);
        assert_eq!(earned.streak, original.streak);
        assert_eq!(earned.reward_xp, original.reward_xp);
        assert_eq!(earned.id, original.id);
    }

    #[test]
    fn measured_v3_does_not_qualify_for_retired_daily_rewards() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let mut r = flat(day, 12, SessionKind::Curve, 60.0, 570.0);
        r.score = None;
        r.finalize_with_elapsed(Some(60.));
        assert!(r.score.as_ref().unwrap().measurement.is_some());
        for index in 0..7 {
            assert!(!session_counts(index, &r));
        }
    }

    #[test]
    fn base_reward_credits_once_and_duplicate_record_cannot_complete_two_sessions() {
        let day = date_with_index(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(), 0);
        let one = flat(day, 10, SessionKind::Profile, 40.0, 450.0);
        let two = flat(day, 11, SessionKind::Profile, 40.0, 460.0);
        let mut duplicate = one.clone();
        duplicate.id = format!(" {} ", one.id);
        let mut dates = vec![];
        let state = DailyState::default();
        assert!(!record_base_completion(&[one.clone(), duplicate], day, &mut dates));
        assert!(record_base_completion(&[one.clone(), two.clone()], day, &mut dates));
        assert!(!record_base_completion(&[one, two], day, &mut dates));
        assert_eq!(dates, vec![fmt_date(day)]);
        assert_eq!(total_reward_xp(&dates, &state, day), CHALLENGES[0].reward_xp);
        let sticky = evaluate_with_state(&[], day, &dates, &state);
        assert!(sticky.completed);
        assert_eq!(sticky.earned_xp_today, CHALLENGES[0].reward_xp);
        assert_eq!(sticky.streak, 1);
        assert!(!sticky.can_reroll);
    }

    #[test]
    fn reroll_credits_distinct_existing_history_until_exhausted_and_persists_selection() {
        let day = date_with_index(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(), 2);
        let sessions = vec![flat(day, 10, SessionKind::Curve, 60.0, 450.0), flat(day, 12, SessionKind::Profile, 60.0, 450.0)];
        let mut dates = vec![];
        let mut state = DailyState::default();
        assert!(record_base_completion(&sessions, day, &mut dates));
        let base = evaluate_with_state(&sessions, day, &dates, &state);
        assert!(base.completed && base.can_reroll);
        assert_eq!(base.round, 1);
        let mut seen = BTreeSet::from([base.id]);
        let mut xp = base.reward_xp;
        while let Some(info) = reroll(&sessions, day, &dates, &mut state) {
            assert!(info.completed && !info.dismissed && seen.insert(info.id.clone()));
            assert_eq!(info.round as usize, seen.len());
            assert_eq!(info.streak, 1);
            xp += info.reward_xp;
            assert_eq!(info.earned_xp_today, xp);
            let index = challenge_index(&info.id).unwrap();
            assert!(progress_by_challenge(&sessions, day)[index] >= CHALLENGES[index].goal);
        }
        assert!(seen.len() > 1 && seen.len() <= CHALLENGES.len());
        let exhausted = state.clone();
        assert!(reroll(&sessions, day, &dates, &mut state).is_none());
        assert_eq!(state, exhausted);
        assert_eq!(total_reward_xp(&dates, &state, day), xp);
        assert_eq!(dates.len(), 1);

        assert_eq!(set_dismissed(day, &dates, &mut state, true), Some(true));
        assert_eq!(set_dismissed(day, &dates, &mut state, true), Some(false));
        let serialized = serde_json::to_string(&state).unwrap();
        let mut reloaded: DailyState = serde_json::from_str(&serialized).unwrap();
        let hidden = evaluate_with_state(&[], day, &dates, &reloaded);
        assert!(hidden.dismissed && hidden.completed);
        assert_eq!(hidden.earned_xp_today, xp);
        assert_eq!(hidden.round as usize, seen.len());
        assert_eq!(set_dismissed(day, &dates, &mut reloaded, false), Some(true));
        assert!(!evaluate_with_state(&[], day, &dates, &reloaded).dismissed);
        let tomorrow = day.succ_opt().unwrap();
        let fresh = evaluate_with_state(&sessions, tomorrow, &dates, &reloaded);
        assert_eq!(fresh.id, challenge_for_date(tomorrow).0.id);
        assert!(!fresh.completed && !fresh.dismissed && !fresh.can_reroll);
        assert_eq!(fresh.round, 1);
        assert_eq!(fresh.earned_xp_today, 0);
        assert_eq!(fresh.streak, 1);
        assert_eq!(total_reward_xp(&dates, &reloaded, tomorrow), xp);
    }

    #[test]
    fn daily_ledger_ignores_duplicate_unknown_base_orphan_and_future_bonus_claims() {
        let day = date_with_index(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(), 0);
        let date = fmt_date(day);
        let future = fmt_date(day.succ_opt().unwrap());
        let orphan = fmt_date(day.pred_opt().unwrap());
        let dates = vec![date.clone(), format!(" {date} "), "bad".into(), future.clone()];
        let claim = |date: &str, id: &str| DailyClaim { date: date.into(), id: id.into() };
        let state = DailyState {
            bonus_claims: vec![claim(&date, "steady_hands"), claim(&date, "steady_hands"),
                claim(&format!(" {date} "), "steady_hands"), claim(&date, CHALLENGES[0].id),
                claim(&date, "unknown"), claim(&future, "long_haul"), claim(&orphan, "long_haul"), claim("invalid", "long_haul")],
            selection: Some(DailySelection { date: date.clone(), id: "unclaimed-or-invalid".into(), dismissed: true }),
        };
        let xp = CHALLENGES[0].reward_xp + CHALLENGES[3].reward_xp;
        assert_eq!(total_reward_xp(&dates, &state, day), xp);
        let info = evaluate_with_state(&[], day, &dates, &state);
        assert_eq!(info.id, CHALLENGES[0].id);
        assert!(info.completed && !info.dismissed && !info.can_reroll);
        assert_eq!(info.round, 2);
        assert_eq!(info.earned_xp_today, xp);
    }

    #[test]
    fn legacy_daily_fields_decode_and_no_eligible_alternate_does_not_mutate() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let dates = vec![fmt_date(day)];
        let old: crate::achievements::Counters = serde_json::from_value(serde_json::json!({"challenges_completed": dates.clone()})).unwrap();
        assert_eq!(old.daily, DailyState::default());
        let mut state = old.daily;
        let before = state.clone();
        assert!(reroll(&[], day, &dates, &mut state).is_none());
        assert_eq!(set_dismissed(day, &[], &mut state, true), None);
        assert_eq!(state, before);
        let info = evaluate_with_state(&[], day, &dates, &state);
        assert!(info.completed && !info.can_reroll);
        let mut json = serde_json::to_value(&info).unwrap();
        for key in ["dismissed", "can_reroll", "round", "earned_xp_today"] { json.as_object_mut().unwrap().remove(key); }
        let old_info: DailyInfo = serde_json::from_value(json).unwrap();
        assert!(!old_info.dismissed && !old_info.can_reroll);
        assert_eq!(old_info.earned_xp_today, 0);
        assert_eq!(total_reward_xp(&dates, &state, day), challenge_for_date(day).0.reward_xp);
    }

    #[test]
    fn rotation_is_deterministic_and_cycles_every_seven_days() {
        let base = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let mut seen = Vec::new();
        for offset in 0..7 {
            let d = base + chrono::Duration::days(offset);
            let (def, idx) = challenge_for_date(d);
            assert_eq!(idx, CHALLENGES.iter().position(|c| c.id == def.id).unwrap());
            assert!(!seen.contains(&idx));
            seen.push(idx);
            let (again, idx2) = challenge_for_date(d);
            assert_eq!(idx, idx2);
            assert_eq!(def.id, again.id);
            let (wrapped, wrapped_idx) = challenge_for_date(d + chrono::Duration::days(7));
            assert_eq!(wrapped_idx, idx);
            assert_eq!(wrapped.id, def.id);
        }
        seen.sort();
        assert_eq!(seen, vec![0, 1, 2, 3, 4, 5, 6]);

        // Static table sanity: ASCII copy, allowed icons, positive goals.
        for c in CHALLENGES {
            assert!(c.goal > 0.0);
            assert!(c.reward_xp > 0);
            assert!(ICONS.contains(&c.icon), "unexpected icon {}", c.icon);
            for text in [c.id, c.title, c.description, c.unit, c.icon] {
                assert!(text.is_ascii(), "non-ASCII text: {text}");
                assert!(!text.contains('\u{2014}') && !text.contains('\u{2026}') && !text.contains('\u{2192}'));
            }
        }
    }

    #[test]
    fn local_date_helpers() {
        let now = Local::now();
        assert_eq!(local_date(now), now.format("%Y-%m-%d").to_string());
        let day = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let s = flat(day, 12, SessionKind::Profile, 40.0, 470.0);
        assert_eq!(session_local_date(&s.started_at), Some(fmt_date(day)));
        assert_eq!(session_local_date("not a timestamp"), None);
        assert_eq!(session_local_date(""), None);
    }

    #[test]
    fn terp_tuesday_counts_low_temp_sessions_today_only() {
        let start = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let day = date_with_index(start, 0);
        let other = day + chrono::Duration::days(1);
        let date = fmt_date(day);

        let one = vec![flat(day, 10, SessionKind::Profile, 40.0, 450.0)];
        let info = evaluate_for(&one, &date, &[]);
        assert_eq!(info.id, "terp_tuesday");
        assert_eq!(info.title, "Terp Tuesday");
        assert_eq!(info.icon, "LEAF");
        assert_eq!(info.unit, "sessions");
        assert_eq!(info.goal, 2.0);
        assert_eq!(info.progress, 1.0);
        assert!(!info.completed);
        assert_eq!(info.streak, 0);
        assert_eq!(info.date, date);
        assert!(info.reward_xp > 0);
        assert!(!info.description.is_empty());

        // Two qualifying today completes it, plus one from another day ignored.
        let two = vec![
            flat(day, 10, SessionKind::Profile, 40.0, 450.0),
            flat(day, 12, SessionKind::Curve, 35.0, 465.0),
            flat(other, 12, SessionKind::Profile, 40.0, 450.0),
            flat(day, 14, SessionKind::Profile, 40.0, 540.0),
        ];
        let info = evaluate_for(&two, &date, &[]);
        assert_eq!(info.progress, 2.0);
        assert!(info.completed);
        assert_eq!(info.streak, 1);

        // Progress clamps at the goal.
        let three = vec![
            flat(day, 10, SessionKind::Profile, 40.0, 450.0),
            flat(day, 11, SessionKind::Profile, 40.0, 455.0),
            flat(day, 12, SessionKind::Profile, 40.0, 460.0),
        ];
        assert_eq!(evaluate_for(&three, &date, &[]).progress, 2.0);

        // A session with no finalized score does not count.
        let mut unscored = flat(day, 15, SessionKind::Profile, 40.0, 450.0);
        unscored.score = None;
        assert_eq!(evaluate_for(&[unscored], &date, &[]).progress, 0.0);
    }

    #[test]
    fn cloud_day_and_curve_craft() {
        let start = NaiveDate::from_ymd_opt(2026, 4, 1).unwrap();
        let cloud_day = date_with_index(start, 1);
        let cloud_date = fmt_date(cloud_day);
        let hot = flat(cloud_day, 12, SessionKind::Profile, 40.0, 530.0);
        assert!(hot.score.as_ref().unwrap().metrics.avg_temp_f >= 520.0);
        let info = evaluate_for(&[hot.clone()], &cloud_date, &[]);
        assert_eq!(info.id, "cloud_day");
        assert_eq!(info.icon, "CLOUD");
        assert_eq!(info.progress, 1.0);
        assert!(info.completed);
        // Too cool does not count.
        let cool = flat(cloud_day, 13, SessionKind::Profile, 40.0, 490.0);
        assert_eq!(evaluate_for(&[cool], &cloud_date, &[]).progress, 0.0);
        // Short truncated trace does not count as completed.
        let partial = traced(cloud_day, 14, SessionKind::Profile, 100.0, 40.0, 530.0, |_| 530.0);
        assert_eq!(evaluate_for(&[partial], &cloud_date, &[]).progress, 0.0);

        let curve_day = date_with_index(start, 2);
        let curve_date = fmt_date(curve_day);
        let curve = traced(curve_day, 12, SessionKind::Curve, 40.0, 40.0, 480.0, |t| 480.0 + t * 0.5);
        assert!(curve.score.as_ref().unwrap().metrics.completion_pct >= 90.0);
        let info = evaluate_for(&[curve], &curve_date, &[]);
        assert_eq!(info.id, "curve_craft");
        assert_eq!(info.icon, "CHART_LINE");
        assert_eq!(info.progress, 1.0);
        assert!(info.completed);
        // Profile sessions do not count toward Curve Craft.
        let profile = flat(curve_day, 13, SessionKind::Profile, 40.0, 480.0);
        assert_eq!(evaluate_for(&[profile], &curve_date, &[]).progress, 0.0);
        // Curve stopped early does not count.
        let stopped = traced(curve_day, 14, SessionKind::Curve, 100.0, 40.0, 480.0, |_| 480.0);
        assert_eq!(evaluate_for(&[stopped], &curve_date, &[]).progress, 0.0);
    }

    #[test]
    fn steady_hands_and_full_spectrum() {
        let start = NaiveDate::from_ymd_opt(2026, 5, 1).unwrap();
        let steady_day = date_with_index(start, 3);
        let steady_date = fmt_date(steady_day);
        let calm = traced(steady_day, 12, SessionKind::Profile, 40.0, 40.0, 500.0, |_| 450.0);
        let info = evaluate_for(&[calm.clone()], &steady_date, &[]);
        assert_eq!(info.id, "steady_hands");
        assert_eq!(info.icon, "WAVE_SINE");
        assert_eq!(info.progress, 1.0);
        assert!(info.completed);
        // A steady pull above the vapor band is rewarded; flat cooling below it is not an A.
        let pulled = traced(steady_day, 13, SessionKind::Profile, 40.0, 40.0, 540.0, |_| 450.0);
        assert!(pulled.score.as_ref().unwrap().metrics.stability_f <= 8.0);
        assert!(grade_at_least_a(&pulled.grade()), "grade {}", pulled.grade());
        assert_eq!(evaluate_for(&[pulled], &steady_date, &[]).progress, 1.0);
        let cold = flat(steady_day, 14, SessionKind::Profile, 40.0, 400.0);
        assert!(cold.score.as_ref().unwrap().metrics.stability_f <= 8.0);
        assert!(!grade_at_least_a(&cold.grade()), "grade {}", cold.grade());
        assert_eq!(evaluate_for(&[cold], &steady_date, &[]).progress, 0.0);
        // Oscillating hot profile: decent grade not guaranteed; use wildly swinging trace.
        let wild = traced(steady_day, 14, SessionKind::Profile, 40.0, 40.0, 490.0, |t| {
            if (t as i64) % 2 == 0 { 460.0 } else { 520.0 }
        });
        assert!(wild.score.as_ref().unwrap().metrics.stability_f > 8.0);
        assert_eq!(evaluate_for(&[wild], &steady_date, &[]).progress, 0.0);

        let full_day = date_with_index(start, 4);
        let full_date = fmt_date(full_day);
        let clean = flat(full_day, 12, SessionKind::Profile, 40.0, 450.0);
        let m = clean.score.as_ref().unwrap().metrics;
        assert!(m.extraction_pct >= 85.0 && m.completion_pct >= 95.0);
        let info = evaluate_for(&[clean], &full_date, &[]);
        assert_eq!(info.id, "full_spectrum");
        assert_eq!(info.icon, "GAUGE");
        assert_eq!(info.progress, 1.0);
        assert!(info.completed);
        // Low extraction (way outside the vapor band) does not count.
        let waste = flat(full_day, 13, SessionKind::Profile, 40.0, 400.0);
        assert!(waste.score.as_ref().unwrap().metrics.extraction_pct < 85.0);
        assert_eq!(evaluate_for(&[waste], &full_date, &[]).progress, 0.0);
        // High extraction but cut short does not count.
        let cut = traced(full_day, 14, SessionKind::Profile, 100.0, 40.0, 450.0, |_| 450.0);
        assert_eq!(evaluate_for(&[cut], &full_date, &[]).progress, 0.0);
    }

    #[test]
    fn hot_start_and_long_haul() {
        let start = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let hot_day = date_with_index(start, 5);
        let hot_date = fmt_date(hot_day);
        let good = flat(hot_day, 12, SessionKind::Profile, 40.0, 520.0);
        let info = evaluate_for(&[good], &hot_date, &[]);
        assert_eq!(info.id, "hot_start");
        assert_eq!(info.icon, "FLAME");
        assert_eq!(info.progress, 1.0);
        assert!(info.completed);
        // Curve run does not count even if hot and well graded.
        let curve = flat(hot_day, 13, SessionKind::Curve, 40.0, 520.0);
        assert_eq!(evaluate_for(&[curve], &hot_date, &[]).progress, 0.0);
        // Profile averaging 550 F but graded D (swings between 580 and 520) does not count.
        let sloppy = traced(hot_day, 14, SessionKind::Profile, 40.0, 40.0, 520.0, |t| {
            if (t as i64) % 2 == 0 { 580.0 } else { 520.0 }
        });
        let sc = sloppy.score.as_ref().unwrap();
        assert!(sc.metrics.avg_temp_f >= 500.0, "avg {}", sc.metrics.avg_temp_f);
        assert!(!grade_at_least_b(&sc.grade), "grade {}", sc.grade);
        assert_eq!(evaluate_for(&[sloppy], &hot_date, &[]).progress, 0.0);
        // Cool profile does not count.
        let cool = flat(hot_day, 15, SessionKind::Profile, 40.0, 480.0);
        assert_eq!(evaluate_for(&[cool], &hot_date, &[]).progress, 0.0);

        let long_day = date_with_index(start, 6);
        let long_date = fmt_date(long_day);
        let long = flat(long_day, 12, SessionKind::Profile, 60.0, 480.0);
        assert!(long.score.as_ref().unwrap().metrics.duration_s >= 60.0);
        let info = evaluate_for(&[long], &long_date, &[]);
        assert_eq!(info.id, "long_haul");
        assert_eq!(info.icon, "LIGHTNING");
        assert_eq!(info.progress, 1.0);
        assert!(info.completed);
        // Too short.
        let short = flat(long_day, 13, SessionKind::Profile, 30.0, 480.0);
        assert_eq!(evaluate_for(&[short], &long_date, &[]).progress, 0.0);
        // Long enough trace but stopped well before planned end (60/100 = 60% completion).
        let quit = traced(long_day, 14, SessionKind::Profile, 100.0, 60.0, 480.0, |_| 480.0);
        assert!(quit.score.as_ref().unwrap().metrics.duration_s >= 60.0);
        assert!(quit.score.as_ref().unwrap().metrics.completion_pct < 90.0);
        assert_eq!(evaluate_for(&[quit], &long_date, &[]).progress, 0.0);
        // Just over 90% completion at 60 s counts.
        let nearly = traced(long_day, 15, SessionKind::Profile, 65.0, 60.0, 480.0, |_| 480.0);
        assert_eq!(evaluate_for(&[nearly], &long_date, &[]).progress, 1.0);
    }

    #[test]
    fn streak_and_completion_dates() {
        let start = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();
        let d = date_with_index(start, 0);
        let day = fmt_date(d);
        let prev1 = fmt_date(d.pred_opt().unwrap());
        let prev2 = fmt_date(d.pred_opt().unwrap().pred_opt().unwrap());
        let prev3 = fmt_date(d.pred_opt().unwrap().pred_opt().unwrap().pred_opt().unwrap());
        let next = d.succ_opt().unwrap();
        let next_date = fmt_date(next);

        // Today recorded in completed_dates counts even with zero progress.
        let recorded = vec![prev2.clone(), prev1.clone(), day.clone()];
        let info = evaluate_for(&[], &day, &recorded);
        assert_eq!(info.progress, 0.0);
        assert!(info.completed);
        assert_eq!(info.streak, 3);

        // Tomorrow, not yet completed: streak anchors on yesterday and does not include today.
        let info = evaluate_for(&[], &next_date, &recorded);
        assert!(!info.completed);
        assert_eq!(info.streak, 3);

        // Gap breaks the streak.
        let gapped = vec![prev3.clone(), day.clone()];
        let info = evaluate_for(&[], &next_date, &gapped);
        assert_eq!(info.streak, 1);
        assert!(!info.completed);

        // Only yesterday completed -> streak 1 when today is not completed.
        let info = evaluate_for(&[], &next_date, &[day.clone()]);
        assert_eq!(info.streak, 1);
        assert!(!info.completed);

        // Today completed through sessions extends the streak even before it is recorded.
        let sessions = vec![
            flat(d, 10, SessionKind::Profile, 40.0, 450.0),
            flat(d, 11, SessionKind::Profile, 40.0, 460.0),
        ];
        let info = evaluate_for(&sessions, &day, &[prev2.clone(), prev1.clone()]);
        assert!(info.completed);
        assert_eq!(info.progress, 2.0);
        assert_eq!(info.streak, 3);

        // Empty history.
        let info = evaluate_for(&[], &day, &[]);
        assert!(!info.completed);
        assert_eq!(info.streak, 0);

        // Unrelated future dates in completed_dates do not inflate the streak.
        let future = fmt_date(d + chrono::Duration::days(2));
        let info = evaluate_for(&[], &day, &[prev1.clone(), day.clone(), future]);
        assert!(info.completed);
        assert_eq!(info.streak, 2);
    }

    #[test]
    fn evaluate_matches_evaluate_for_and_reports_streak_from_sessions() {
        let day = NaiveDate::from_ymd_opt(2026, 8, 15).unwrap();
        let (def, _) = challenge_for_date(day);
        let info = evaluate_for(&[], &fmt_date(day), &[]);
        assert_eq!(info.id, def.id);
        assert_eq!(info.title, def.title);
        assert_eq!(info.description, def.description);
        assert_eq!(info.icon, def.icon);
        assert_eq!(info.goal, def.goal);
        assert_eq!(info.unit, def.unit);
        assert_eq!(info.reward_xp, def.reward_xp);
        assert_eq!(info, evaluate(&[], day, &[]));
        // Default DailyInfo is a serializable zero value.
        let empty = DailyInfo::default();
        let round: DailyInfo = serde_json::from_str(&serde_json::to_string(&empty).unwrap()).unwrap();
        assert_eq!(round, empty);
    }

    #[test]
    fn offset_timestamps_midnight_and_dst_boundaries() {
        use chrono::{FixedOffset, Utc};
        let day = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let next = day.succ_opt().unwrap();
        let noon = day.and_hms_opt(12, 0, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
        for secs in [0, 5 * 3600 + 1800, -8 * 3600, 14 * 3600, -12 * 3600] {
            let fixed = FixedOffset::east_opt(secs).unwrap();
            let stamp = noon.with_timezone(&fixed).to_rfc3339();
            assert_eq!(session_local_date(&stamp), Some(fmt_date(day)), "offset {secs} stamp {stamp}");
        }
        let early = day.and_hms_opt(0, 15, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
        let z = early.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        assert_eq!(session_local_date(&z), Some(fmt_date(day)));
        let next_early = next.and_hms_opt(0, 15, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
        let z_next = next_early.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        assert_eq!(session_local_date(&z_next), Some(fmt_date(next)));

        // A curve run starting at 23:55 belongs to the day it started, not the day it ended.
        let curve_day = date_with_index(NaiveDate::from_ymd_opt(2026, 4, 1).unwrap(), 2);
        let start = curve_day.and_hms_opt(23, 55, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
        let mut r = SessionRecord::new("midnight", start.to_rfc3339(), (start + chrono::Duration::seconds(40)).to_rfc3339());
        r.kind = SessionKind::Curve;
        r.planned_duration_s = 40.0;
        for i in 0..=40 {
            r.trace.push(TracePoint { t: i as f64, target_f: 480.0, actual_f: 480.0 });
        }
        r.score = Some(crate::scoring::score_session(&r.trace, r.planned_duration_s, r.kind));
        assert_eq!(session_local_date(&r.started_at), Some(fmt_date(curve_day)));
        assert_eq!(evaluate(&[r.clone()], curve_day, &[]).progress, 1.0);
        assert_eq!(evaluate(&[r], curve_day.succ_opt().unwrap(), &[]).progress, 0.0);

        // Find a local DST transition day (if the machine timezone has one) and check both ends.
        let mut found = None;
        'outer: for year in 2025..=2028 {
            let mut d = NaiveDate::from_ymd_opt(year, 1, 1).unwrap();
            while d.year() == year {
                let a = d.and_hms_opt(0, 30, 0).unwrap().and_local_timezone(Local).earliest();
                let b = d.and_hms_opt(23, 30, 0).unwrap().and_local_timezone(Local).earliest();
                if let (Some(a), Some(b)) = (a, b) {
                    if a.offset().local_minus_utc() != b.offset().local_minus_utc() {
                        found = Some(d);
                        break 'outer;
                    }
                }
                d = d.succ_opt().unwrap();
            }
        }
        if let Some(d) = found {
            let a = d.and_hms_opt(0, 30, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
            let b = d.and_hms_opt(23, 30, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
            assert_eq!(session_local_date(&a.to_rfc3339()), Some(fmt_date(d)));
            assert_eq!(session_local_date(&b.to_rfc3339()), Some(fmt_date(d)));
            let n = d.succ_opt().unwrap();
            let c = n.and_hms_opt(0, 30, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
            assert_eq!(session_local_date(&c.to_rfc3339()), Some(fmt_date(n)));
        }
    }

    #[test]
    fn unfinalized_malformed_and_empty_sessions_never_count() {
        let start = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let terp_day = date_with_index(start, 0);
        let terp_date = fmt_date(terp_day);

        let dt = terp_day.and_hms_opt(10, 0, 0).unwrap().and_local_timezone(Local).earliest().unwrap();
        let mut empty = SessionRecord::new("empty", dt.to_rfc3339(), (dt + chrono::Duration::seconds(1)).to_rfc3339());
        empty.planned_duration_s = 40.0;
        empty.target_temp_f = 450.0;
        empty.finalize();
        assert_eq!(session_local_date(&empty.started_at), Some(terp_date.clone()));
        let sc = empty.score.as_ref().unwrap();
        assert_eq!(sc.metrics.max_temp_f, 0.0);
        assert_eq!(sc.metrics.completion_pct, 0.0);
        assert_eq!(evaluate_for(&[empty.clone()], &terp_date, &[]).progress, 0.0);
        assert!(!evaluate_for(&[empty], &terp_date, &[]).completed);

        let mut unscored = flat(terp_day, 10, SessionKind::Profile, 40.0, 450.0);
        unscored.score = None;
        let mut bad_time = flat(terp_day, 11, SessionKind::Profile, 40.0, 450.0);
        bad_time.started_at = "yesterday-ish".into();
        let good = flat(terp_day, 12, SessionKind::Profile, 40.0, 450.0);
        let info = evaluate_for(&[unscored, bad_time, good], &terp_date, &[]);
        assert_eq!(info.progress, 1.0);
        assert!(!info.completed);
    }

    #[test]
    fn streak_month_year_leap_duplicates_and_future_dates() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let check = |today: NaiveDate, dates: &[&str]| {
            let owned: Vec<String> = dates.iter().map(|s| s.to_string()).collect();
            evaluate(&[], today, &owned).streak
        };

        let boundary = ["2026-12-30", "2026-12-31", "2027-01-01", "2027-01-02"];
        assert_eq!(check(d(2027, 1, 2), &boundary), 4);
        assert_eq!(check(d(2027, 1, 3), &boundary), 4);
        assert_eq!(check(d(2027, 1, 4), &boundary), 0);

        let dup = ["2027-01-01", " 2027-01-01 ", "2027-01-01", "2027-01-02", "garbage", "", "2027-13-40"];
        assert_eq!(check(d(2027, 1, 2), &dup), 2);
        assert_eq!(check(d(2027, 1, 3), &dup), 2);
        assert_eq!(check(d(2027, 1, 4), &dup), 0);

        let with_future = ["2027-01-01", "2027-01-02", "2027-01-03", "2027-01-04", "2027-01-10"];
        assert_eq!(check(d(2027, 1, 2), &with_future), 2);
        assert_eq!(check(d(2027, 1, 3), &with_future), 3);

        assert_eq!(check(d(2024, 3, 1), &["2024-02-28", "2024-02-29", "2024-03-01"]), 3);
        assert_eq!(check(d(2025, 3, 1), &["2025-02-28", "2025-03-01"]), 2);
        assert_eq!(check(d(2025, 3, 1), &["2025-02-28", "2025-02-29", "2025-03-01"]), 2);
        assert_eq!(check(d(2024, 1, 1), &["2023-12-31", "2024-01-01"]), 2);
        assert_eq!(check(d(2024, 1, 2), &["2023-12-31", "2024-01-01"]), 2);
    }

    #[test]
    fn terp_and_hot_start_require_completion() {
        let start = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let terp_day = date_with_index(start, 0);
        let terp_date = fmt_date(terp_day);
        let partial = traced(terp_day, 10, SessionKind::Profile, 100.0, 40.0, 450.0, |_| 450.0);
        let sc = partial.score.as_ref().unwrap();
        assert!(sc.metrics.max_temp_f <= 470.0 && sc.metrics.completion_pct < 90.0);
        assert_eq!(evaluate_for(&[partial], &terp_date, &[]).progress, 0.0);
        assert_eq!(evaluate_for(&[flat(terp_day, 11, SessionKind::Profile, 40.0, 450.0)], &terp_date, &[]).progress, 1.0);

        let tag_trace = |t: f64| if t < 55.0 { 440.0 } else { 490.0 };
        let partial_tag = traced(terp_day, 12, SessionKind::Profile, 200.0, 100.0, 470.0, tag_trace);
        let sc = partial_tag.score.as_ref().unwrap();
        assert!(sc.tags.iter().any(|t| t == "Terp Purist"), "{:?} {:?}", sc.tags, sc.metrics);
        assert!(sc.metrics.completion_pct < 90.0 && sc.metrics.max_temp_f > 470.0);
        assert_eq!(evaluate_for(&[partial_tag], &terp_date, &[]).progress, 0.0);
        let full_tag = traced(terp_day, 13, SessionKind::Profile, 100.0, 100.0, 470.0, tag_trace);
        let sc = full_tag.score.as_ref().unwrap();
        assert!(sc.tags.iter().any(|t| t == "Terp Purist") && sc.metrics.max_temp_f > 470.0);
        assert_eq!(evaluate_for(&[full_tag], &terp_date, &[]).progress, 1.0);

        let hot_day = date_with_index(start, 5);
        let hot_date = fmt_date(hot_day);
        let hot_partial = traced(hot_day, 10, SessionKind::Profile, 100.0, 40.0, 520.0, |_| 500.0);
        let sc = hot_partial.score.as_ref().unwrap();
        assert!(sc.metrics.avg_temp_f >= 500.0 && grade_at_least_b(&sc.grade), "{:?} {}", sc.metrics, sc.grade);
        assert!(sc.metrics.completion_pct < 90.0);
        assert_eq!(evaluate_for(&[hot_partial], &hot_date, &[]).progress, 0.0);
        assert_eq!(evaluate_for(&[flat(hot_day, 11, SessionKind::Profile, 40.0, 520.0)], &hot_date, &[]).progress, 1.0);
    }

    #[test]
    fn recorded_completion_is_sticky_and_bad_dates_fall_back() {
        let day = NaiveDate::from_ymd_opt(2026, 9, 9).unwrap();
        let date = fmt_date(day);
        let yesterday = fmt_date(day.pred_opt().unwrap());
        let info = evaluate_for(&[], &date, &[yesterday.clone(), date.clone(), date.clone()]);
        assert!(info.completed);
        assert_eq!(info.streak, 2);
        let info = evaluate_for(&[], &date, &["".into(), "not-a-date".into(), "  ".into(), date.clone(), yesterday]);
        assert!(info.completed);
        assert_eq!(info.streak, 2);

        let fallback = evaluate_for(&[], "2026-99-99", &[]);
        let today = Local::now().date_naive();
        let (def, _) = challenge_for_date(today);
        assert_eq!(fallback.date, fmt_date(today));
        assert_eq!(fallback.id, def.id);
        assert_eq!(fallback.progress, 0.0);
        assert!(!fallback.completed);

        let start = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let terp_day = date_with_index(start, 0);
        let many: Vec<SessionRecord> = (0..6).map(|h| flat(terp_day, 8 + h, SessionKind::Profile, 40.0, 450.0)).collect();
        let info = evaluate(&many, terp_day, &[]);
        assert_eq!(info.progress, info.goal);
        assert!(info.completed);
        assert_eq!(info.unit, "sessions");
    }
}
