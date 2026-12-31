use crate::session::SessionRecord;
use chrono::{DateTime, Local, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Bronze,
    Silver,
    Gold,
    Platinum,
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Tier::Bronze => "Bronze",
            Tier::Silver => "Silver",
            Tier::Gold => "Gold",
            Tier::Platinum => "Platinum",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Sessions,
    Skill,
    Curves,
    Lighting,
    Collector,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Sessions => "Sessions",
            Category::Skill => "Skill",
            Category::Curves => "Curves",
            Category::Lighting => "Lighting",
            Category::Collector => "Collector",
        }
    }
}

pub struct AchievementDef {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Phosphor icon constant name.
    pub icon: &'static str,
    pub tier: Tier,
    pub category: Category,
    pub goal: f64,
}

/// Mutable counters the engine bumps for things that are not sessions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Counters {
    #[serde(default)]
    pub profiles_saved: u32,
    #[serde(default)]
    pub curves_shared: u32,
    #[serde(default)]
    pub curves_imported: u32,
    #[serde(default)]
    pub lantern_effects: Vec<String>,
    #[serde(default)]
    pub lantern_on_seconds: f64,
    #[serde(default)]
    pub devices: Vec<String>,
    /// Local dates (YYYY-MM-DD) on which the daily challenge was completed.
    #[serde(default)]
    pub challenges_completed: Vec<String>,
    /// Distinct already-qualified alternate daily challenges and card selection.
    #[serde(default)]
    pub daily: crate::daily::DailyState,
}

/// Everything achievements are evaluated against, derived from stored sessions + counters.
#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub sessions: u32,
    pub completed_sessions: u32,
    pub total_xp: u32,
    pub best_score: f64,
    pub grade_s_plus: u32,
    pub grade_s: u32,
    pub grade_a_plus: u32,
    pub curve_runs: u32,
    pub curve_runs_90: u32,
    pub custom_curves: u32,
    pub total_duration_s: f64,
    pub max_session_duration_s: f64,
    pub min_completed_duration_s: Option<f64>,
    pub hot_start_sessions: u32,
    pub terp_sessions: u32,
    pub cloud_sessions: u32,
    pub steady_sessions: u32,
    pub full_extraction_sessions: u32,
    pub temp_storm_sessions: u32,
    pub night_sessions: u32,
    pub early_sessions: u32,
    pub streak_days: u32,
    pub active_days: u32,
    pub profiles_saved: u32,
    pub curves_shared: u32,
    pub curves_imported: u32,
    pub lantern_effects: u32,
    pub lantern_on_seconds: f64,
    pub devices: u32,
    pub s_plus_or_s_streak: u32,
    pub challenges_completed: u32,
}

fn unique_nonempty(values: &[String]) -> u32 {
    let mut seen: Vec<&str> = Vec::new();
    for raw in values {
        let v = raw.trim();
        if !v.is_empty() && !seen.contains(&v) {
            seen.push(v);
        }
    }
    seen.len() as u32
}

fn unique_dates(values: &[String], today: chrono::NaiveDate) -> u32 {
    let mut days: Vec<chrono::NaiveDate> = Vec::new();
    for raw in values {
        if let Ok(d) = chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d") {
            if d <= today && !days.contains(&d) {
                days.push(d);
            }
        }
    }
    days.len() as u32
}

fn parse_local(ts: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(ts).ok().map(|d| d.with_timezone(&Local))
}
#[cfg(test)]
fn parse_hour(ts: &str) -> Option<u32> { parse_local(ts).map(|d| d.hour()) }
#[cfg(test)]
fn parse_day(ts: &str) -> Option<chrono::NaiveDate> { parse_local(ts).map(|d| d.date_naive()) }


pub fn compute_stats(sessions: &[SessionRecord], custom_curves: u32, counters: &Counters) -> Stats {
    let today = Local::now().date_naive();
    let mut s = Stats {
        total_xp: crate::daily::total_reward_xp(&counters.challenges_completed, &counters.daily, today),
        custom_curves,
        profiles_saved: counters.profiles_saved,
        curves_shared: counters.curves_shared,
        curves_imported: counters.curves_imported,
        lantern_effects: unique_nonempty(&counters.lantern_effects),
        lantern_on_seconds: if counters.lantern_on_seconds.is_finite() { counters.lantern_on_seconds.max(0.0) } else { 0.0 },
        devices: unique_nonempty(&counters.devices),
        challenges_completed: unique_dates(&counters.challenges_completed, today),
        ..Default::default()
    };
    let mut days = BTreeSet::new();
    for r in sessions {
        s.sessions += 1;
        // New v3 telemetry records are still counted in the library, but
        // cannot drive retired user/consumption/time-based achievements or XP.
        let recorded = r.score.as_ref().is_some_and(|s| s.scoring_version < crate::scoring::SCORING_VERSION) && !r.trace.is_empty();
        if !recorded {
            continue;
        }
        s.completed_sessions += 1;
        s.total_xp = s.total_xp.saturating_add(r.xp());
        if r.grade() != "-" {
            s.best_score = s.best_score.max(r.total());
        }
        match r.grade() {
            "S+" => {
                s.grade_s_plus += 1;
                s.grade_a_plus += 1;
            }
            "S" => {
                s.grade_s += 1;
                s.grade_a_plus += 1;
            }
            "A" => s.grade_a_plus += 1,
            _ => {}
        }
        let dur = r.score.as_ref().map(|sc| sc.metrics.duration_s).unwrap_or(0.0);
        let planned = r.planned_duration_s.max(1.0);
        // A full session ran (almost) to its planned end; quality achievements require this.
        let completed = dur >= planned * 0.9;
        s.total_duration_s += dur;
        if completed {
            s.max_session_duration_s = s.max_session_duration_s.max(dur);
            s.min_completed_duration_s = Some(match s.min_completed_duration_s {
                Some(m) => m.min(dur),
                None => dur,
            });
        }
        if let Some(sc) = &r.score {
            if completed {
                let m = &sc.metrics;
                let first_target = r.trace.first().map(|p| p.target_f).unwrap_or(r.target_temp_f);
                if first_target >= 540.0 {
                    s.hot_start_sessions += 1;
                }
                if m.max_temp_f <= 470.0 {
                    s.terp_sessions += 1;
                }
                if m.avg_temp_f >= 520.0 {
                    s.cloud_sessions += 1;
                }
                if m.stability_f <= 6.0 && m.samples >= 5 {
                    s.steady_sessions += 1;
                }
                if m.extraction_pct >= 90.0 {
                    s.full_extraction_sessions += 1;
                }
                if m.max_temp_f >= 570.0 {
                    s.temp_storm_sessions += 1;
                }
                if r.kind == crate::scoring::SessionKind::Curve {
                    s.curve_runs += 1;
                    if sc.total >= 90.0 {
                        s.curve_runs_90 += 1;
                    }
                }
            }
        }
        if let Some(local) = parse_local(&r.started_at) {
            let h = local.hour();
            if h >= 22 || h < 5 {
                s.night_sessions += 1;
            } else if (5..9).contains(&h) {
                s.early_sessions += 1;
            }
            days.insert(local.date_naive());
        }
    }
    s.active_days = days.len() as u32;
    let mut streak = 0u32;
    let mut previous: Option<chrono::NaiveDate> = None;
    for day in days {
        streak = if previous.is_some_and(|prev| (day - prev).num_days() == 1) { streak + 1 } else { 1 };
        s.streak_days = s.streak_days.max(streak);
        previous = Some(day);
    }
    s.s_plus_or_s_streak = s.grade_s_plus + s.grade_s;
    s
}

pub const ACHIEVEMENTS: &[AchievementDef] = &[
    AchievementDef { id: "first_dab", name: "First Light", description: "Complete your first scored dab session.", icon: "FLAME", tier: Tier::Bronze, category: Category::Sessions, goal: 1.0 },
    AchievementDef { id: "ten_dabs", name: "Getting Warm", description: "Complete 10 dab sessions.", icon: "FIRE", tier: Tier::Bronze, category: Category::Sessions, goal: 10.0 },
    AchievementDef { id: "fifty_dabs", name: "Connoisseur", description: "Complete 50 dab sessions.", icon: "TROPHY", tier: Tier::Gold, category: Category::Sessions, goal: 50.0 },
    AchievementDef { id: "century", name: "Centurion", description: "Complete 100 dab sessions.", icon: "CROWN", tier: Tier::Platinum, category: Category::Sessions, goal: 100.0 },
    AchievementDef { id: "hour_of_vapor", name: "Hour of Vapor", description: "Spend 60 minutes in active sessions.", icon: "TIMER", tier: Tier::Silver, category: Category::Sessions, goal: 60.0 },
    AchievementDef { id: "marathon", name: "Marathon", description: "Finish a session lasting 85 seconds or longer.", icon: "CLOCK", tier: Tier::Silver, category: Category::Sessions, goal: 85.0 },
    AchievementDef { id: "quick_rip", name: "Quick Draw", description: "Finish a full session in 25 seconds or less.", icon: "LIGHTNING", tier: Tier::Silver, category: Category::Sessions, goal: 1.0 },
    AchievementDef { id: "night_owl", name: "Night Owl", description: "Complete a session between 10 PM and 5 AM.", icon: "MOON", tier: Tier::Bronze, category: Category::Sessions, goal: 1.0 },
    AchievementDef { id: "early_bird", name: "Early Bird", description: "Complete a session between 5 AM and 9 AM.", icon: "SUN", tier: Tier::Bronze, category: Category::Sessions, goal: 1.0 },
    AchievementDef { id: "streak_3", name: "On a Roll", description: "Dab on 3 consecutive days.", icon: "CALENDAR", tier: Tier::Silver, category: Category::Sessions, goal: 3.0 },
    AchievementDef { id: "streak_7", name: "Week of Clouds", description: "Dab on 7 consecutive days.", icon: "MEDAL", tier: Tier::Gold, category: Category::Sessions, goal: 7.0 },
    AchievementDef { id: "s_rank", name: "S Rank", description: "Score 90 or higher in a single session.", icon: "STAR", tier: Tier::Silver, category: Category::Skill, goal: 90.0 },
    AchievementDef { id: "s_plus", name: "Perfectionist", description: "Score 95 or higher for an S+ grade.", icon: "SPARKLE", tier: Tier::Platinum, category: Category::Skill, goal: 95.0 },
    AchievementDef { id: "five_s", name: "Consistent Heat", description: "Earn 5 sessions graded S or better.", icon: "SEAL_CHECK", tier: Tier::Gold, category: Category::Skill, goal: 5.0 },
    AchievementDef { id: "steady_hand", name: "Steady Hand", description: "Hold chamber temperature within a 6°F spread for a whole session.", icon: "WAVE_SINE", tier: Tier::Silver, category: Category::Skill, goal: 1.0 },
    AchievementDef { id: "terp_purist", name: "Terp Purist", description: "Complete a session that never exceeds 470°F.", icon: "LEAF", tier: Tier::Silver, category: Category::Skill, goal: 1.0 },
    AchievementDef { id: "cloud_chaser", name: "Cloud Chaser", description: "Average 520°F or hotter across a completed session.", icon: "CLOUD", tier: Tier::Silver, category: Category::Skill, goal: 1.0 },
    AchievementDef { id: "full_extraction", name: "Legacy range", description: "Historical v2 temperature-band milestone (not material extraction).", icon: "GAUGE", tier: Tier::Gold, category: Category::Skill, goal: 1.0 },
    AchievementDef { id: "temp_storm", name: "Temp Storm", description: "Push the chamber to 570°F or higher.", icon: "THERMOMETER_HOT", tier: Tier::Gold, category: Category::Skill, goal: 1.0 },
    AchievementDef { id: "alchemist", name: "Alchemist", description: "Earn 1000 lifetime XP.", icon: "FLASK", tier: Tier::Gold, category: Category::Skill, goal: 1000.0 },
    AchievementDef { id: "curve_curious", name: "Curve Curious", description: "Run a heat curve session to completion.", icon: "CHART_LINE", tier: Tier::Bronze, category: Category::Curves, goal: 1.0 },
    AchievementDef { id: "governor", name: "Governor", description: "Complete 10 heat curve sessions.", icon: "SLIDERS", tier: Tier::Gold, category: Category::Curves, goal: 10.0 },
    AchievementDef { id: "curve_wizard", name: "Curve Wizard", description: "Score 90 or higher while running a heat curve.", icon: "MAGIC_WAND", tier: Tier::Platinum, category: Category::Curves, goal: 1.0 },
    AchievementDef { id: "architect", name: "Architect", description: "Save your own custom heat curve.", icon: "PENCIL_SIMPLE", tier: Tier::Bronze, category: Category::Curves, goal: 1.0 },
    AchievementDef { id: "collector", name: "Curve Collector", description: "Own 5 custom heat curves.", icon: "STACK", tier: Tier::Silver, category: Category::Curves, goal: 5.0 },
    AchievementDef { id: "ambassador", name: "Ambassador", description: "Share a curve using a share code.", icon: "SHARE_NETWORK", tier: Tier::Bronze, category: Category::Curves, goal: 1.0 },
    AchievementDef { id: "remix", name: "Remix", description: "Import a curve from a share code.", icon: "DOWNLOAD_SIMPLE", tier: Tier::Bronze, category: Category::Curves, goal: 1.0 },
    AchievementDef { id: "tinkerer", name: "Tinkerer", description: "Save an edited device profile.", icon: "WRENCH", tier: Tier::Bronze, category: Category::Collector, goal: 1.0 },
    AchievementDef { id: "light_show", name: "Light Show", description: "Try 4 different lantern effects.", icon: "LIGHTBULB", tier: Tier::Silver, category: Category::Lighting, goal: 4.0 },
    AchievementDef { id: "lantern_hour", name: "Glow Getter", description: "Keep the lantern running for 60 minutes.", icon: "LAMP", tier: Tier::Gold, category: Category::Lighting, goal: 60.0 },
    AchievementDef { id: "dual_wielder", name: "Dual Wielder", description: "Connect to 2 different Puffco devices.", icon: "PLUGS_CONNECTED", tier: Tier::Silver, category: Category::Collector, goal: 2.0 },
    AchievementDef { id: "daily_ritual", name: "Daily Ritual", description: "Complete a daily challenge.", icon: "SUN", tier: Tier::Silver, category: Category::Sessions, goal: 1.0 },
    AchievementDef { id: "seven_day_ritual", name: "Seven Day Ritual", description: "Complete 7 daily challenges.", icon: "CALENDAR", tier: Tier::Gold, category: Category::Sessions, goal: 7.0 },
    AchievementDef { id: "library_builder", name: "Library Builder", description: "Collect 12 custom curves.", icon: "STACK", tier: Tier::Gold, category: Category::Curves, goal: 12.0 },
    AchievementDef { id: "curator", name: "Curator", description: "Import 5 curves from share codes.", icon: "DOWNLOAD_SIMPLE", tier: Tier::Gold, category: Category::Curves, goal: 5.0 },
    AchievementDef { id: "collaborator", name: "Collaborator", description: "Share 10 curves using share codes.", icon: "SHARE_NETWORK", tier: Tier::Gold, category: Category::Curves, goal: 10.0 },
    AchievementDef { id: "craftsperson", name: "Craftsperson", description: "Save 12 profile edits.", icon: "WRENCH", tier: Tier::Gold, category: Category::Collector, goal: 12.0 },
];

pub fn achievement(id: &str) -> Option<&'static AchievementDef> {
    ACHIEVEMENTS.iter().find(|a| a.id == id)
}

/// Current progress toward an achievement (0..=goal).
pub fn progress(id: &str, s: &Stats) -> f64 {
    let v = match id {
        "first_dab" => s.completed_sessions as f64,
        "ten_dabs" => s.completed_sessions as f64,
        "fifty_dabs" => s.completed_sessions as f64,
        "century" => s.completed_sessions as f64,
        "hour_of_vapor" => s.total_duration_s / 60.0,
        "marathon" => s.max_session_duration_s,
        "quick_rip" => (s.min_completed_duration_s.map(|d| d <= 25.0).unwrap_or(false)) as u8 as f64,
        "night_owl" => s.night_sessions as f64,
        "early_bird" => s.early_sessions as f64,
        "streak_3" => s.streak_days as f64,
        "streak_7" => s.streak_days as f64,
        "s_rank" => s.best_score,
        "s_plus" => s.best_score,
        "five_s" => s.s_plus_or_s_streak as f64,
        "steady_hand" => s.steady_sessions as f64,
        "terp_purist" => s.terp_sessions as f64,
        "cloud_chaser" => s.cloud_sessions as f64,
        "full_extraction" => s.full_extraction_sessions as f64,
        "temp_storm" => s.temp_storm_sessions as f64,
        "alchemist" => s.total_xp as f64,
        "curve_curious" => s.curve_runs as f64,
        "governor" => s.curve_runs as f64,
        "curve_wizard" => s.curve_runs_90 as f64,
        "library_builder" => s.custom_curves as f64,
        "curator" => s.curves_imported as f64,
        "collaborator" => s.curves_shared as f64,
        "craftsperson" => s.profiles_saved as f64,
        "architect" => s.custom_curves as f64,
        "collector" => s.custom_curves as f64,
        "ambassador" => s.curves_shared as f64,
        "remix" => s.curves_imported as f64,
        "tinkerer" => s.profiles_saved as f64,
        "light_show" => s.lantern_effects as f64,
        "lantern_hour" => s.lantern_on_seconds / 60.0,
        "dual_wielder" => s.devices as f64,
        "daily_ritual" => s.challenges_completed as f64,
        "seven_day_ritual" => s.challenges_completed as f64,
        _ => 0.0,
    };
    let goal = achievement(id).map(|d| d.goal).unwrap_or(0.0);
    if v.is_finite() {
        v.clamp(0.0, goal)
    } else {
        0.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AchievementView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub tier: Tier,
    pub category: Category,
    pub goal: f64,
    pub progress: f64,
    pub unlocked_at: Option<String>,
    pub unlocked: bool,
}

/// Evaluate all achievements; returns newly unlocked (id, timestamp) pairs.
pub fn evaluate(stats: &Stats, unlocked: &mut BTreeMap<String, String>, now: &str) -> Vec<(String, String)> {
    let stamp = if now.trim().is_empty() { chrono::Utc::now().to_rfc3339() } else { now.to_string() };
    let mut fresh = Vec::new();
    for def in ACHIEVEMENTS {
        if unlocked.contains_key(def.id) {
            continue;
        }
        if progress(def.id, stats) >= def.goal {
            unlocked.insert(def.id.to_string(), stamp.clone());
            fresh.push((def.id.to_string(), stamp.clone()));
        }
    }
    fresh
}

pub fn views(stats: &Stats, unlocked: &BTreeMap<String, String>) -> Vec<AchievementView> {
    ACHIEVEMENTS
        .iter()
        .map(|d| {
            let raw = progress(d.id, stats);
            let at = unlocked.get(d.id).cloned();
            AchievementView {
                id: d.id.to_string(),
                name: d.name.to_string(),
                description: d.description.to_string(),
                icon: d.icon.to_string(),
                tier: d.tier,
                category: d.category,
                goal: d.goal,
                progress: raw.min(d.goal),
                unlocked_at: at.clone(),
                unlocked: at.is_some() || raw >= d.goal,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LevelInfo {
    pub level: u32,
    pub title: &'static str,
    pub xp_total: u32,
    pub xp_into_level: u32,
    pub xp_needed: u32,
}

const LEVEL_TITLES: [&str; 10] = [
    "Novice", "Apprentice", "Enthusiast", "Connoisseur", "Aficionado", "Sommelier", "Alchemist", "Vapor Sage", "Terp Master", "Legend",
];

/// XP needed to advance from 'level' to the next level.
pub fn xp_step(level: u32) -> u32 {
    300u32.saturating_add(level.saturating_sub(1).saturating_mul(200))
}

pub fn level_for(xp: u32) -> LevelInfo {
    let mut level = 1u32;
    let mut remaining = xp;
    loop {
        let step = xp_step(level);
        if remaining >= step && level < 99 {
            remaining -= step;
            level += 1;
        } else {
            let title = LEVEL_TITLES[((level - 1) as usize).min(LEVEL_TITLES.len() - 1)];
            return LevelInfo {
                level,
                title,
                xp_total: xp,
                xp_into_level: remaining.min(step),
                xp_needed: step,
            };
        }
    }
}

/// Shortcut for the common engine path: compute stats, unlock, return new unlocks.
pub fn check_unlocks(
    sessions: &[SessionRecord],
    custom_curves: u32,
    counters: &Counters,
    unlocked: &mut BTreeMap<String, String>,
    now: &str,
) -> Vec<(String, String)> {
    let stats = compute_stats(sessions, custom_curves, counters);
    evaluate(&stats, unlocked, now)
}

pub fn unlocked_map_to_hashmap(m: &BTreeMap<String, String>) -> HashMap<String, String> {
    m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::Family;
    use crate::scoring::{SessionKind, TracePoint};

    fn local_dt(day: u32, hour: u32) -> chrono::DateTime<chrono::Local> {
        let naive = chrono::NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, 0, 0).unwrap();
        naive.and_local_timezone(chrono::Local).earliest().unwrap()
    }

    fn rec(day: u32, hour: u32, dur: f64, target: f64, actual: f64, kind: SessionKind) -> SessionRecord {
        let start = local_dt(day, hour);
        let mut r = SessionRecord::new(
            format!("s{day}-{hour}"),
            start.to_rfc3339(),
            (start + chrono::Duration::seconds(dur.round() as i64)).to_rfc3339(),
        );
        r.family = Family::Peak;
        r.kind = kind;
        r.planned_duration_s = dur;
        r.target_temp_f = target;
        let mut t = 0.0;
        while t <= dur {
            r.trace.push(TracePoint { t, target_f: target, actual_f: actual });
            t += 1.0;
        }
        r.score = Some(crate::scoring::score_session(&r.trace, r.planned_duration_s, r.kind));
        r
    }

    #[test]
    fn measured_v3_does_not_feed_legacy_skill_or_time_achievements() {
        let mut r = rec(1, 12, 90.0, 570.0, 570.0, SessionKind::Curve);
        r.score = None;
        r.finalize_with_elapsed(Some(90.));
        let stats = compute_stats(&[r], 0, &Counters::default());
        assert_eq!(stats.sessions, 1);
        assert_eq!(stats.completed_sessions, 0);
        assert_eq!(stats.full_extraction_sessions, 0);
        assert_eq!(stats.total_duration_s, 0.);
        assert_eq!(stats.best_score, 0.);
        assert_eq!(stats.total_xp, 0);
        assert_eq!(stats.temp_storm_sessions, 0);
    }

    #[test]
    fn first_dab_and_curve_unlocks() {
        let mut r = rec(1, 12, 40.0, 500.0, 465.0, SessionKind::Curve);
        r.score = Some(crate::scoring::score_session(&r.trace, r.planned_duration_s, r.kind));
        assert_eq!(r.grade(), "S+", "{:?}", r.score);
        let mut unlocked = BTreeMap::new();
        let fresh = check_unlocks(&[r], 0, &Counters::default(), &mut unlocked, "2026-12-26T00:00:00Z");
        let ids: Vec<&str> = fresh.iter().map(|(i, _)| i.as_str()).collect();
        for want in ["first_dab", "curve_curious", "s_plus", "s_rank", "steady_hand", "full_extraction", "curve_wizard"] {
            assert!(ids.contains(&want), "missing {want} in {ids:?}");
        }
        let more = check_unlocks(&[rec(1, 12, 40.0, 500.0, 465.0, SessionKind::Curve)], 0, &Counters::default(), &mut unlocked, "2026-12-26T00:00:00Z");
        assert!(more.is_empty());
    }

    #[test]
    fn streaks_times_and_counters() {
        let sessions = vec![
            rec(1, 23, 20.0, 465.0, 465.0, SessionKind::Profile),
            rec(2, 6, 90.0, 520.0, 520.0, SessionKind::Profile),
            rec(3, 14, 60.0, 575.0, 575.0, SessionKind::Profile),
        ];
        let mut counters = Counters::default();
        counters.profiles_saved = 1;
        counters.lantern_effects = vec!["aurora".into(), "campfire".into(), "disco".into(), "flicker".into()];
        counters.devices = vec!["PPX".into(), "PRX".into()];
        let stats = compute_stats(&sessions, 2, &counters);
        assert_eq!(stats.completed_sessions, 3);
        assert_eq!(stats.streak_days, 3);
        assert_eq!(stats.night_sessions, 1);
        assert_eq!(stats.early_sessions, 1);
        assert_eq!(stats.terp_sessions, 1);
        assert_eq!(stats.cloud_sessions, 2);
        assert_eq!(stats.temp_storm_sessions, 1);
        assert!(stats.min_completed_duration_s.unwrap() <= 25.0);
        let mut unlocked = BTreeMap::new();
        let fresh = check_unlocks(&sessions, 2, &counters, &mut unlocked, "now");
        let ids: Vec<&str> = fresh.iter().map(|(i, _)| i.as_str()).collect();
        for want in ["streak_3", "night_owl", "early_bird", "terp_purist", "cloud_chaser", "marathon", "quick_rip", "temp_storm", "light_show", "dual_wielder", "tinkerer", "architect"] {
            assert!(ids.contains(&want), "missing {want} in {ids:?}");
        }
        assert!(!ids.contains(&"collector"));
        let views = views(&stats, &unlocked);
        assert_eq!(views.len(), ACHIEVEMENTS.len());
        let collector = views.iter().find(|v| v.id == "collector").unwrap();
        assert_eq!(collector.progress, 2.0);
        assert!(!collector.unlocked);
    }

    #[test]
    fn level_curve_grows() {
        let l1 = level_for(0);
        assert_eq!((l1.level, l1.title), (1, "Novice"));
        assert_eq!(l1.xp_needed, 300);
        let l2 = level_for(300);
        assert_eq!(l2.level, 2);
        assert_eq!(l2.xp_needed, 500);
        let l3 = level_for(800);
        assert_eq!(l3.level, 3);
        assert_eq!(l3.xp_into_level, 0);
        let high = level_for(1_000_000);
        assert!(high.level > 10);
        assert_eq!(high.title, "Legend");
        assert!(l1.xp_needed > 0);
    }

    fn stats_for(id: &str, scale: f64) -> Stats {
        let mut s = Stats::default();
        let n = |v: f64| (v * scale) as u32;
        match id {
            "first_dab" => s.completed_sessions = n(1.0),
            "ten_dabs" => s.completed_sessions = n(10.0),
            "fifty_dabs" => s.completed_sessions = n(50.0),
            "century" => s.completed_sessions = n(100.0),
            "hour_of_vapor" => s.total_duration_s = 3600.0 * scale,
            "marathon" => s.max_session_duration_s = 85.0 * scale,
            "quick_rip" => s.min_completed_duration_s = if scale >= 1.0 { Some(25.0) } else { None },
            "night_owl" => s.night_sessions = n(1.0),
            "early_bird" => s.early_sessions = n(1.0),
            "streak_3" => s.streak_days = n(3.0),
            "streak_7" => s.streak_days = n(7.0),
            "s_rank" => s.best_score = 90.0 * scale,
            "s_plus" => s.best_score = 95.0 * scale,
            "five_s" => s.s_plus_or_s_streak = n(5.0),
            "steady_hand" => s.steady_sessions = n(1.0),
            "terp_purist" => s.terp_sessions = n(1.0),
            "cloud_chaser" => s.cloud_sessions = n(1.0),
            "full_extraction" => s.full_extraction_sessions = n(1.0),
            "temp_storm" => s.temp_storm_sessions = n(1.0),
            "alchemist" => s.total_xp = n(1000.0),
            "curve_curious" => s.curve_runs = n(1.0),
            "governor" => s.curve_runs = n(10.0),
            "curve_wizard" => s.curve_runs_90 = n(1.0),
            "library_builder" => s.custom_curves = n(12.0),
            "curator" => s.curves_imported = n(5.0),
            "collaborator" => s.curves_shared = n(10.0),
            "craftsperson" => s.profiles_saved = n(12.0),
            "architect" => s.custom_curves = n(1.0),
            "collector" => s.custom_curves = n(5.0),
            "ambassador" => s.curves_shared = n(1.0),
            "remix" => s.curves_imported = n(1.0),
            "tinkerer" => s.profiles_saved = n(1.0),
            "light_show" => s.lantern_effects = n(4.0),
            "lantern_hour" => s.lantern_on_seconds = 3600.0 * scale,
            "dual_wielder" => s.devices = n(2.0),
            "daily_ritual" => s.challenges_completed = n(1.0),
            "seven_day_ritual" => s.challenges_completed = n(7.0),
            other => panic!("test table missing achievement mapping for {other}"),
        }
        s
    }

    #[test]
    fn all_achievement_defs_are_unique_and_well_formed() {
        assert_eq!(ACHIEVEMENTS.len(), 37);
        for (i, a) in ACHIEVEMENTS.iter().enumerate() {
            assert!(!a.id.is_empty() && a.id.is_ascii(), "bad id {}", a.id);
            assert!(!a.name.is_empty() && a.name.is_ascii(), "bad name {}", a.name);
            assert!(!a.description.is_empty());
            assert!(!a.icon.is_empty() && a.icon.is_ascii());
            assert!(a.goal > 0.0);
            assert_eq!(achievement(a.id).map(|d| d.id), Some(a.id));
            for other in &ACHIEVEMENTS[i + 1..] {
                assert_ne!(a.id, other.id);
            }
        }
        assert!(achievement("does_not_exist").is_none());
        assert_eq!(progress("does_not_exist", &Stats::default()), 0.0);
        assert_eq!(Tier::Bronze.label(), "Bronze");
        assert_eq!(Tier::Platinum.label(), "Platinum");
        assert_eq!(Category::Sessions.label(), "Sessions");
        assert_eq!(Category::Curves.label(), "Curves");
    }

    #[test]
    fn every_achievement_maps_stats_to_its_goal() {
        let mut unlocked = BTreeMap::new();
        for def in ACHIEVEMENTS {
            let empty = Stats::default();
            assert_eq!(progress(def.id, &empty), 0.0, "{} should start at zero", def.id);
            assert!(evaluate(&empty, &mut unlocked, "t").is_empty());
            let below = stats_for(def.id, 0.99);
            assert!(progress(def.id, &below) < def.goal, "{} met goal below threshold", def.id);
            let at = stats_for(def.id, 1.0);
            assert_eq!(progress(def.id, &at), def.goal, "{} at threshold", def.id);
            let above = stats_for(def.id, 2.5);
            assert_eq!(progress(def.id, &above), def.goal, "{} should clamp to goal", def.id);
            let fresh = evaluate(&at, &mut unlocked, "2026-12-26T00:00:00Z");
            let ids: Vec<&str> = fresh.iter().map(|(i, _)| i.as_str()).collect();
            assert!(ids.contains(&def.id), "{} not unlocked by its stats: {ids:?}", def.id);
            assert_eq!(unlocked.get(def.id).map(String::as_str), Some("2026-12-26T00:00:00Z"));
            let view = views(&at, &unlocked).into_iter().find(|v| v.id == def.id).unwrap();
            assert!(view.unlocked && view.progress == def.goal && view.unlocked_at.is_some());
            assert_eq!(view.goal, def.goal);
            assert_eq!(view.name, def.name);
        }
        assert_eq!(unlocked.len(), ACHIEVEMENTS.len());
    }

    #[test]
    fn evaluate_is_idempotent_and_stamps_are_never_empty() {
        let mut unlocked = BTreeMap::new();
        let stats = stats_for("s_plus", 1.0);
        let first = evaluate(&stats, &mut unlocked, "");
        assert!(!first.is_empty());
        assert!(first.iter().all(|(id, at)| !id.is_empty() && !at.trim().is_empty()));
        let stamped = unlocked.clone();
        let second = evaluate(&stats, &mut unlocked, "later");
        assert!(second.is_empty());
        assert_eq!(unlocked, stamped);
        for v in views(&stats, &unlocked) {
            if unlocked.contains_key(&v.id) {
                assert!(v.unlocked && v.unlocked_at.is_some(), "{}", v.id);
            } else {
                assert!(!v.unlocked, "{} should not be unlocked", v.id);
            }
        }

        let v = views(&stats, &BTreeMap::new());
        let top = v.iter().find(|v| v.id == "s_plus").unwrap();
        assert!(top.unlocked && top.unlocked_at.is_none());
        assert_eq!(top.progress, top.goal);
        let hidden = views(&Stats::default(), &BTreeMap::new());
        assert!(hidden.iter().all(|v| !v.unlocked && v.unlocked_at.is_none() && v.progress == 0.0));
        unlocked.insert("s_plus".into(), "2026-01-01T00:00:00Z".into());
        let kept = views(&Stats::default(), &unlocked).into_iter().find(|v| v.id == "s_plus").unwrap();
        assert!(kept.unlocked);
        assert_eq!(kept.unlocked_at.as_deref(), Some("2026-01-01T00:00:00Z"));
    }

    #[test]
    fn compute_stats_empty_unfinalized_and_completed_semantics() {
        let empty = compute_stats(&[], 3, &Counters::default());
        assert_eq!(empty.sessions, 0);
        assert_eq!(empty.completed_sessions, 0);
        assert_eq!(empty.streak_days, 0);
        assert_eq!(empty.active_days, 0);
        assert_eq!(empty.custom_curves, 3);
        assert_eq!(empty.min_completed_duration_s, None);
        assert_eq!(empty.s_plus_or_s_streak, 0);

        let mut unfinalized = rec(1, 23, 40.0, 490.0, 490.0, SessionKind::Profile);
        unfinalized.score = None;
        let mut empty_trace = rec(2, 6, 40.0, 490.0, 490.0, SessionKind::Curve);
        empty_trace.trace.clear();
        empty_trace.finalize();
        assert!(empty_trace.score.is_some());
        let s = compute_stats(&[unfinalized, empty_trace], 0, &Counters::default());
        assert_eq!(s.sessions, 2);
        assert_eq!(s.completed_sessions, 0);
        assert_eq!(s.total_xp, 0);
        assert_eq!(s.best_score, 0.0);
        assert_eq!(s.active_days, 0);
        assert_eq!(s.night_sessions, 0);
        assert_eq!(s.early_sessions, 0);
        assert_eq!(s.curve_runs, 0);
        assert_eq!(s.grade_a_plus, 0);

        let mut partial = rec(3, 14, 40.0, 490.0, 490.0, SessionKind::Curve);
        partial.planned_duration_s = 100.0;
        partial.score = Some(crate::scoring::score_session(&partial.trace, partial.planned_duration_s, partial.kind));
        let s = compute_stats(&[partial], 0, &Counters::default());
        assert_eq!(s.completed_sessions, 1);
        assert!(s.total_xp > 0 && s.total_duration_s == 40.0);
        assert!(s.best_score > 0.0);
        assert_eq!(s.curve_runs, 0);
        assert_eq!(s.curve_runs_90, 0);
        assert_eq!(s.max_session_duration_s, 0.0);
        assert_eq!(s.min_completed_duration_s, None);
        assert_eq!(s.steady_sessions, 0);
        assert_eq!(s.full_extraction_sessions, 0);
        assert_eq!(s.streak_days, 1);

        let split = vec![
            rec(1, 12, 40.0, 490.0, 490.0, SessionKind::Profile),
            rec(5, 12, 40.0, 490.0, 490.0, SessionKind::Profile),
            rec(9, 12, 40.0, 490.0, 490.0, SessionKind::Profile),
        ];
        let s = compute_stats(&split, 0, &Counters::default());
        assert_eq!(s.active_days, 3);
        assert_eq!(s.streak_days, 1);
        assert_eq!(s.completed_sessions, 3);
    }

    #[test]
    fn counters_are_deduped_and_temp_storm_requires_actual_heat() {
        let mut counters = Counters::default();
        counters.lantern_effects = vec!["aurora".into(), " aurora ".into(), "".into(), "campfire".into(), "campfire".into(), "disco".into()];
        counters.devices = vec!["PPX".into(), "PPX".into(), " ".into(), "PRX".into()];
        let today = Local::now().date_naive();
        let yesterday = today.pred_opt().unwrap();
        let before = yesterday.pred_opt().unwrap();
        counters.challenges_completed = vec![before.to_string(), before.to_string(), format!(" {yesterday} "), "".into(), "bad".into(), today.succ_opt().unwrap().to_string()];
        counters.lantern_on_seconds = f64::NAN;
        let s = compute_stats(&[], 0, &counters);
        assert_eq!(s.lantern_effects, 3);
        assert_eq!(s.devices, 2);
        assert_eq!(s.challenges_completed, 2);
        assert_eq!(s.total_xp, crate::daily::challenge_for_date(before).0.reward_xp + crate::daily::challenge_for_date(yesterday).0.reward_xp);
        assert_eq!(s.lantern_on_seconds, 0.0);
        assert_eq!(progress("light_show", &s), 3.0);
        assert_eq!(progress("dual_wielder", &s), 2.0);
        assert_eq!(progress("daily_ritual", &s), 1.0);
        assert_eq!(progress("seven_day_ritual", &s), 2.0);

        let cool_at_high_target = rec(1, 12, 40.0, 575.0, 500.0, SessionKind::Profile);
        let s = compute_stats(&[cool_at_high_target], 0, &Counters::default());
        assert_eq!(s.temp_storm_sessions, 0);
        let hot = rec(2, 12, 40.0, 575.0, 570.0, SessionKind::Profile);
        let s = compute_stats(&[hot], 0, &Counters::default());
        assert_eq!(s.temp_storm_sessions, 1);
    }

    #[test]
    fn local_hours_and_streak_days_ignore_embedded_offset() {
        use chrono::TimeZone;
        let session_at = |dt: chrono::DateTime<chrono::Local>| {
            let mut r = SessionRecord::new("x", dt.to_rfc3339(), (dt + chrono::Duration::seconds(40)).to_rfc3339());
            r.planned_duration_s = 40.0;
            r.target_temp_f = 490.0;
            for i in 0..=40 {
                r.trace.push(TracePoint { t: i as f64, target_f: 490.0, actual_f: 490.0 });
            }
            r.score = Some(crate::scoring::score_session(&r.trace, r.planned_duration_s, r.kind));
            r
        };
        let mut night = session_at(local_dt(10, 23));
        night.started_at = local_dt(10, 23).with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut early = session_at(local_dt(11, 6));
        early.started_at = local_dt(11, 6).with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let afternoon = session_at(local_dt(9, 15));
        let s = compute_stats(&[night, early, afternoon], 0, &Counters::default());
        assert_eq!(s.night_sessions, 1);
        assert_eq!(s.early_sessions, 1);
        assert_eq!(s.active_days, 3);
        assert_eq!(s.streak_days, 3);

        let classify = |h: u32, m: u32| {
            let dt = chrono::NaiveDate::from_ymd_opt(2026, 12, 15)
                .unwrap()
                .and_hms_opt(h, m, 0)
                .unwrap()
                .and_local_timezone(chrono::Local)
                .earliest()
                .unwrap();
            let s = compute_stats(&[session_at(dt)], 0, &Counters::default());
            (s.night_sessions, s.early_sessions)
        };
        assert_eq!(classify(21, 59), (0, 0));
        assert_eq!(classify(22, 0), (1, 0));
        assert_eq!(classify(4, 59), (1, 0));
        assert_eq!(classify(5, 0), (0, 1));
        assert_eq!(classify(8, 59), (0, 1));
        assert_eq!(classify(9, 0), (0, 0));
        assert_eq!(classify(12, 0), (0, 0));

        // A UTC timestamp is bucketed by its local hour and local calendar day.
        let utc = chrono::Utc.with_ymd_and_hms(2026, 12, 11, 0, 30, 0).unwrap();
        let local = utc.with_timezone(&chrono::Local);
        assert_eq!(parse_hour(&utc.to_rfc3339()), Some(local.hour()));
        assert_eq!(parse_day(&utc.to_rfc3339()), Some(local.date_naive()));
        assert_eq!(parse_hour("nope"), None);
        assert_eq!(parse_day(""), None);

        // Consecutive local days around midnight keep a streak even when the UTC dates collide.
        let mut a = session_at(local_dt(11, 0));
        a.started_at = local_dt(11, 0).with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut b = session_at(local_dt(12, 0));
        b.started_at = local_dt(12, 0).with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let s = compute_stats(&[a, b], 0, &Counters::default());
        assert_eq!(s.active_days, 2);
        assert_eq!(s.streak_days, 2);
    }

    #[test]
    fn level_for_and_xp_step_bounds() {
        assert_eq!(xp_step(0), 300);
        assert_eq!(xp_step(1), 300);
        assert_eq!(xp_step(2), 500);
        assert_eq!(xp_step(u32::MAX), u32::MAX);
        let l = level_for(0);
        assert_eq!((l.level, l.xp_into_level, l.xp_needed, l.title), (1, 0, 300, "Novice"));
        let l = level_for(299);
        assert_eq!((l.level, l.xp_into_level, l.xp_needed), (1, 299, 300));
        let l = level_for(300);
        assert_eq!((l.level, l.xp_into_level, l.xp_needed), (2, 0, 500));
        let l = level_for(799);
        assert_eq!((l.level, l.xp_into_level, l.xp_needed), (2, 499, 500));
        let l = level_for(800);
        assert_eq!((l.level, l.xp_into_level, l.xp_needed, l.title), (3, 0, 700, "Enthusiast"));

        let cap: u32 = (1..=98u32).map(xp_step).sum();
        assert_eq!(cap, 980_000);
        let before = level_for(cap - 1);
        assert_eq!((before.level, before.xp_into_level, before.xp_needed), (98, 19_699, 19_700));
        let top = level_for(cap);
        assert_eq!((top.level, top.xp_into_level, top.xp_needed, top.title), (99, 0, 19_900, "Legend"));
        let huge = level_for(u32::MAX);
        assert_eq!((huge.level, huge.title, huge.xp_total), (99, "Legend", u32::MAX));
        assert_eq!(huge.xp_into_level, huge.xp_needed);
        for xp in [0, 1, 299, 300, 301, 799, 800, 801, 1500, 5000, 100_000, 979_999, 980_000, 1_000_000, u32::MAX] {
            let info = level_for(xp);
            assert!((1..=99).contains(&info.level));
            assert!(info.xp_into_level <= info.xp_needed);
            assert!(info.xp_needed > 0);
            assert_eq!(info.xp_total, xp);
            assert!(!info.title.is_empty() && info.title.is_ascii());
        }
    }

    #[test]
    fn counters_deserialize_old_payloads_with_defaults() {
        let old: Counters = serde_json::from_str(r#"{"profiles_saved":2,"lantern_effects":["aurora"]}"#).unwrap();
        assert_eq!(old.profiles_saved, 2);
        assert_eq!(old.lantern_effects, vec!["aurora".to_string()]);
        assert!(old.challenges_completed.is_empty());
        assert!(old.devices.is_empty());
        assert_eq!(old.lantern_on_seconds, 0.0);
        let round: Counters = serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!(round, old);
        let first = &views(&Stats::default(), &BTreeMap::new())[0];
        let view: AchievementView = serde_json::from_str(&serde_json::to_string(first).unwrap()).unwrap();
        assert_eq!(&view, first);
        assert!(!view.unlocked && view.progress == 0.0);
    }
}