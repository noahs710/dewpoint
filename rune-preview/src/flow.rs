use crate::{MUTED, Palette, State, TEXT, c, ca, label};
use dewpoint_core::session::SessionRecord;
use dewpoint_core::snapshot::{ConnStatus, SessionSummary, Snapshot};
use rune::{El, TextEdit, TextStyle, col, row};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const COACH_STYLES: [&str; 2] = ["Calm", "Playful"];
pub const CHALLENGES: [&str; 4] = [
    "Steady temperature",
    "Gentle pulls",
    "Temperature tour",
    "Profile explorer",
];
pub const TIMELINE_FILTERS: [&str; 6] = ["All", "Heating", "Charging", "Link", "Care", "Firmware"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoachCue {
    pub kind: &'static str,
    pub text: String,
}

/// Notification cadence only. No breathing timing, consumption advice, or
/// device control. Learning uses fully observed host session transitions.
#[derive(Debug, Default)]
pub struct Coach {
    sample: Option<u64>,
    device: Option<String>,
    last_sample_at: Option<Instant>,
    heating: bool,
    baseline: bool,
    interrupted: bool,
    awaiting_finish: bool,
    started_at: Option<Instant>,
    active_seen: bool,
    ready_seen: bool,
    learned_ms: Option<u64>,
    last_notice_at: Option<Instant>,
    last_pulse: Option<Instant>,
}

const COACH_DEFAULT_MS: u64 = 15_000;
const COACH_PACE_DEFAULT: u64 = 50;
const COACH_MAX_GAP: Duration = Duration::from_secs(3);

impl Coach {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    // Drop the interrupted observation, but keep previous completed timing
    // measurements for this device. Never span a stale/disconnected interval.
    fn interrupt(&mut self) {
        self.sample = None;
        self.last_sample_at = None;
        self.heating = false;
        self.baseline = false;
        self.interrupted = true;
        self.awaiting_finish = false;
        self.started_at = None;
        self.active_seen = false;
        self.ready_seen = false;
        self.last_notice_at = None;
        self.last_pulse = None;
    }

    fn spacing(&self, pace: u64) -> Duration {
        let base = self.learned_ms.unwrap_or(COACH_DEFAULT_MS);
        let pace = pace.min(100);
        let scaled = if pace <= 50 {
            base * (100 - pace) / 50
        } else {
            base * (150 - pace) / 100
        };
        Duration::from_millis(scaled.clamp(5000, 60_000))
    }

    fn due(&self, now: Instant, pace: u64) -> bool {
        self.last_notice_at.is_none_or(|t| now.saturating_duration_since(t) >= self.spacing(pace))
    }

    fn learn(&mut self, elapsed: Duration) {
        let millis = elapsed.as_millis().min(u64::MAX as u128) as u64;
        // Ignore brief/incomplete or unusually long observations. The value
        // is a host notification interval, never a recommendation for use.
        if (5000..=300_000).contains(&millis) {
            let candidate = (millis / 4).clamp(10_000, 30_000);
            self.learned_ms = Some(self.learned_ms.map_or(candidate, |prior| (prior * 3 + candidate) / 4));
        }
    }

    pub fn pulse(&self, now: Instant) -> bool {
        self.last_pulse
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(900))
    }

    fn cue(&mut self, now: Instant, kind: &'static str, text: String) -> Option<CoachCue> {
        self.last_notice_at = Some(now);
        self.last_pulse = Some(now);
        Some(CoachCue { kind, text })
    }

    pub fn observe(
        &mut self,
        s: &Snapshot,
        now: Instant,
        enabled: bool,
        pace: u64,
        muted: bool,
        another_caption: bool,
        playful: bool,
    ) -> Option<CoachCue> {
        if !enabled {
            self.reset();
            return None;
        }
        let device = s.device.as_ref().filter(|d| {
            !d.is_demo && !d.serial.trim().is_empty()
                && !matches!(d.chamber, dewpoint_core::fields::ChamberType::None | dewpoint_core::fields::ChamberType::Unknown)
        });
        if let Some(device) = device {
            if self.device.as_deref() != Some(device.serial.as_str()) {
                self.reset();
                self.device = Some(device.serial.clone());
            }
        }
        if device.is_none() || s.connection.status != ConnStatus::Connected
            || s.live.stale || s.live.updated_ms == 0
            || matches!(s.live.state,
                dewpoint_core::fields::OpState::Unknown | dewpoint_core::fields::OpState::Version
                | dewpoint_core::fields::OpState::Bonding | dewpoint_core::fields::OpState::FactoryTest)
        {
            self.interrupt();
            return None;
        }
        let temp = s.live.temp_f;
        let target = if s.live.session_target_f > 1.0 {s.live.session_target_f} else {s.live.target_f};
        if !temp.is_finite() || !target.is_finite() {
            self.interrupt();
            return None;
        }
        if self.sample == Some(s.live.updated_ms) { return None; }
        if self.sample.is_some_and(|prev| s.live.updated_ms < prev || s.live.updated_ms - prev > 3000)
            || self.last_sample_at.is_some_and(|t| now.saturating_duration_since(t) > COACH_MAX_GAP)
        {
            self.interrupt();
        }
        self.sample = Some(s.live.updated_ms);
        self.last_sample_at = Some(now);
        let audible = !muted && !another_caption;
        let heating = s.live.heating && s.live.state.is_heating();
        let warming = heating && !self.heating;
        let suppress_start = self.interrupted;
        let stopping = !heating && self.heating && self.active_seen;
        self.awaiting_finish |= stopping;
        let finishing = self.awaiting_finish && !heating && !s.session.active;
        if warming {
            self.awaiting_finish = false;
            self.started_at = self.baseline.then_some(now);
            self.active_seen = s.session.active;
            self.ready_seen = false;
        }
        if heating {
            self.active_seen |= s.session.active;
        } else if finishing {
            self.awaiting_finish = false;
            if let Some(started) = self.started_at.take() {
                self.learn(now.saturating_duration_since(started));
            }
        } else if !self.awaiting_finish {
            self.started_at = None;
        }
        self.heating = heating;
        self.baseline = true;
        self.interrupted = false;
        // State transitions are high priority and never queued for replay.
        // Frequency adjusts only periodic status updates. Where a sample
        // reports both warming and target reached, prefer the current target.
        let reached = heating && !self.ready_seen && target > 1.0 && temp >= target - 2.0;
        self.ready_seen |= reached;
        if suppress_start { self.last_notice_at = Some(now); }
        if !audible {
            if warming || reached || finishing { self.last_notice_at = Some(now); }
            return None;
        }
        if finishing {
            return self.cue(now, "finish", "Session ended. Heater off.".into());
        }
        if reached && !suppress_start {
            return self.cue(now, "ready", format!("Near target. {temp:.0} degrees."));
        }
        if warming && !suppress_start && target > 1.0 {
            return self.cue(now, "warming", if playful {format!("Heating to {target:.0} degrees.")} else {format!("Target {target:.0} degrees.")});
        }
        if heating && s.session.active && self.ready_seen && self.due(now, pace) && !suppress_start {
            return self.cue(now, "status", "Session active.".into());
        }
        None
    }
}

fn parse_started(r: &SessionSummary) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(&r.started_at)
        .ok()
        .map(|d| d.with_timezone(&chrono::Utc))
}
fn within(r: &SessionSummary, now: chrono::DateTime<chrono::Utc>, days: i64) -> bool {
    parse_started(r).is_some_and(|d| d <= now && d > now - chrono::Duration::days(days))
}

pub fn palette(mut p: Palette, x: &crate::experience::Experience, snap: &Snapshot) -> Palette {
    if x.setting("a11y_contrast") == 1 {
        p.base = 0x05070c;
        p.bottom = 0x020409;
        p.primary = p.primary.max(0xf2f5ff);
        p.secondary = p.secondary.max(0xd8def0);
        p.tint = p.tint.max(0xbcc8ff);
        p.blooms = [0x202944, 0x17273b, 0x22213d];
    }
    if x.setting("a11y_motion") == 1 {
        crate::studio::hud(p, snap, Some(x))
    } else if x.setting("a11y_large") == 1 {
        let mut h = crate::studio::hud(p, snap, Some(x));
        h.tint = h.tint.max(0xffffff);
        h
    } else {
        crate::studio::hud(p, snap, Some(x))
    }
}

#[cfg(test)]
pub fn cap_limit(x: Option<&crate::experience::Experience>) -> usize {
    if x.is_some_and(|x| x.setting("a11y_large") == 1) {
        34
    } else {
        21
    }
}

#[derive(Debug, Clone)]
pub struct Trends {
    pub weekly: String,
    pub monthly: String,
    pub favorite: String,
    pub average_temp: String,
    pub average_duration: String,
    pub battery: String,
}
pub fn trends(
    x: &crate::experience::Experience,
    rows: &[SessionSummary],
    now: chrono::DateTime<chrono::Utc>,
) -> Trends {
    let summarize = |days: i64, label: &str| {
        let list = rows
            .iter()
            .filter(|r| r.grade != "-" && r.total.is_finite() && within(r, now, days))
            .collect::<Vec<_>>();
        if list.is_empty() {
            return format!("{label} · no scored sessions");
        }
        let spread = list.iter().map(|r| r.stability_f).sum::<f64>() / list.len() as f64;
        let avg = list.iter().map(|r| r.total).sum::<f64>() / list.len() as f64;
        let samples = list.iter().map(|r| r.trace_len).sum::<usize>();
        let temps = list
            .iter()
            .map(|r| r.target_temp_f)
            .filter(|v| v.is_finite() && *v > 1.0);
        let (lo, hi) = temps.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
        let range = if lo.is_finite() {
            format!("{lo:.0}-{hi:.0} F")
        } else {
            "range unavailable".into()
        };
        format!(
            "{label} · {} scored sessions · avg score {avg:.1} · avg spread {spread:.2} F · {samples} trace samples · {range}",
            list.len()
        )
    };
    let mut names = std::collections::BTreeMap::new();
    for r in rows.iter().filter(|r| within(r, now, 30) && r.grade != "-") {
        *names.entry(r.title.clone()).or_insert(0usize) += 1;
    }
    let favorite = names
        .into_iter()
        .max_by_key(|x| x.1)
        .map_or("No favorite yet".into(), |(name, n)| {
            format!("Favorite profile: {name} ({n} scored sessions)")
        });
    let recent = rows
        .iter()
        .filter(|r| within(r, now, 30) && r.avg_temp_f > 0.)
        .collect::<Vec<_>>();
    let average_temp = if recent.is_empty() {
        "Average temperature unavailable".into()
    } else {
        format!(
            "Average temperature: {:.0} F · {} sessions · range {:.0}-{:.0} F",
            recent.iter().map(|r| r.avg_temp_f).sum::<f64>() / recent.len() as f64,
            recent.len(),
            recent
                .iter()
                .map(|r| r.avg_temp_f)
                .fold(f64::INFINITY, f64::min),
            recent
                .iter()
                .map(|r| r.avg_temp_f)
                .fold(f64::NEG_INFINITY, f64::max)
        )
    };
    let durations = rows
        .iter()
        .filter(|r| within(r, now, 30) && r.duration_s > 0.)
        .collect::<Vec<_>>();
    let average_duration = if durations.is_empty() {
        "Average session length unavailable".into()
    } else {
        format!(
            "Average session length: {:.0} s · {} sessions",
            durations.iter().map(|r| r.duration_s).sum::<f64>() / durations.len() as f64,
            durations.len()
        )
    };
    let runs = x.profile()["battery_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.)
        .collect::<Vec<_>>();
    let battery = if runs.is_empty() {
        "Battery trend: collect at least one full discharge run (estimate needs 5 minutes and a 2% drop)".into()
    } else {
        let half = runs.len() / 2;
        let old = if half > 0 {
            runs[half..].iter().sum::<f64>() / (runs.len() - half) as f64
        } else {
            0.
        };
        if half == 0 {
            format!(
                "Battery trend: typical {:.0} min from 1 run (estimate)",
                runs[0]
            )
        } else {
            format!(
                "Battery trend: recent {:.0} min vs earlier {:.0} min from {} runs (estimate)",
                runs[..half].iter().sum::<f64>() / half as f64,
                old,
                runs.len()
            )
        }
    };
    Trends {
        weekly: summarize(7, "Last 7 days"),
        monthly: summarize(30, "Last 30 days"),
        favorite,
        average_temp,
        average_duration,
        battery,
    }
}

#[derive(Debug, Clone)]
pub struct Records {
    pub fastest_heat_s: Option<f64>,
    pub most_consistent: String,
    pub best_extraction: String,
    pub longest_steady: String,
}
fn heat_up_seconds(r: &SessionRecord) -> Option<f64> {
    let target = r.target_temp_f;
    let first = r
        .trace
        .iter()
        .find(|p| target > 1.0 && p.t.is_finite() && p.actual_f >= target - 5.0)?;
    Some(first.t.max(0.0))
}
pub fn records(rows: &[SessionSummary], selected: Option<&SessionRecord>) -> Records {
    let steadiest = rows
        .iter()
        .filter(|r| r.stability_f > 0.)
        .min_by(|a, b| a.stability_f.total_cmp(&b.stability_f));
    let extraction = rows
        .iter()
        .filter(|r| r.trace_len >= 2 && r.grade != "-" && r.extraction_pct.is_finite() && r.extraction_pct > 0.)
        .max_by(|a, b| a.extraction_pct.total_cmp(&b.extraction_pct));
    let longest = rows
        .iter()
        .filter(|r| r.trace_len >= 2 && r.grade != "-" && r.stability_f.is_finite() && r.stability_f <= 5.0 && r.duration_s > 0.)
        .max_by(|a, b| a.duration_s.total_cmp(&b.duration_s));
    let heat = selected.and_then(heat_up_seconds);
    Records {
        fastest_heat_s: heat,
        most_consistent: steadiest.map_or("Most consistent: no data".into(), |r| {
            format!(
                "Most consistent: {:.2} F spread · {}",
                r.stability_f, r.title
            )
        }),
        best_extraction: extraction.map_or("Legacy range share: no data".into(), |r| {
            format!("Legacy 430–590°F range estimate: {:.0}% · {}", r.extraction_pct, r.title)
        }),
        longest_steady: longest.map_or("Longest recorded steady session: no data".into(), |r| {
            format!("Longest recorded steady session: {:.0} s · {}", r.duration_s, r.title)
        }),
    }
}
pub fn record_personal_best(x: &mut crate::experience::Experience, r: &SessionRecord, live: bool) {
    if x.prefs["personal_records"]["last_record_seen"].as_str() == Some(r.id.as_str()) {
        return;
    }
    x.prefs["personal_records"]["last_record_seen"] = json!(r.id);
    if let Some(sec) = heat_up_seconds(r) {
        let best = x.prefs["personal_records"]["fastest_heat_s"].as_f64();
        if best.is_none_or(|b| sec < b) {
            x.prefs["personal_records"]["fastest_heat_s"] = json!(sec);
        }
        x.prefs["personal_records"]["fastest_heat_id"] = json!(r.id);
    }
    let best_score = x.prefs["personal_records"]["best_total"].as_f64();
    if r.score.as_ref().is_some_and(|sc|sc.scoring_version<3 && sc.grade!="-") && best_score.is_none_or(|b| r.total() > b) {
        x.prefs["personal_records"]["best_total"] = json!(r.total());
        x.prefs["personal_records"]["best_grade"] = json!(r.grade());
    }
    x.save(live);
}
pub fn personal_record_lines(
    x: &crate::experience::Experience,
    rows: &[SessionSummary],
    selected: Option<&SessionRecord>,
) -> Vec<String> {
    let r = records(rows, selected);
    let saved_heat = x.prefs["personal_records"]["fastest_heat_s"].as_f64();
    let fastest = saved_heat
        .map(|v| format!("Fastest heat-up: {v:.1} s (saved record)"))
        .unwrap_or_else(|| {
            r.fastest_heat_s
                .map_or("Fastest heat-up: select a recorded trace".into(), |s| {
                    format!("Fastest heat-up: {s:.1} s")
                })
        });
    let best = x.prefs["personal_records"]["best_total"]
        .as_f64()
        .map(|v| {
            format!(
                "Best score: {v:.1} ({})",
                x.prefs["personal_records"]["best_grade"]
                    .as_str()
                    .unwrap_or("-")
            )
        })
        .unwrap_or_else(|| r.best_extraction.clone());
    vec![fastest, r.most_consistent, best, r.longest_steady]
}

#[derive(Debug, Clone)]
pub struct Challenge {
    pub name: &'static str,
    pub progress: String,
    pub earned: bool,
    pub goal: String,
}
pub fn challenges(rows: &[SessionSummary], now: chrono::DateTime<chrono::Utc>) -> Vec<Challenge> {
    let recent = rows
        .iter()
        .filter(|r| within(r, now, 30) && r.grade != "-")
        .collect::<Vec<_>>();
    let steady = recent
        .iter()
        .any(|r| r.stability_f > 0. && r.stability_f <= 5.0);
    let gentle = recent
        .iter()
        .any(|r| r.stability_f > 0. && r.stability_f <= 4.0);
    let mut temps = std::collections::BTreeSet::new();
    let mut profiles = std::collections::BTreeSet::new();
    for r in &recent {
        if r.target_temp_f > 1.0 {
            temps.insert((r.target_temp_f / 25.0).floor() as i64);
        }
        if !r.title.trim().is_empty() {
            profiles.insert(r.title.clone());
        }
    }
    vec![
        Challenge {
            name: CHALLENGES[0],
            goal: "Temperature spread within 5°F".into(),
            progress: if steady { "Earned" } else { "Open" }.into(),
            earned: steady,
        },
        Challenge {
            name: CHALLENGES[1],
            goal: "Low variation (4°F or less)".into(),
            progress: if gentle { "Earned" } else { "Open" }.into(),
            earned: gentle,
        },
        Challenge {
            name: CHALLENGES[2],
            goal: "3 temperature bands".into(),
            progress: format!("{}/3", temps.len().min(3)),
            earned: temps.len() >= 3,
        },
        Challenge {
            name: CHALLENGES[3],
            goal: "3 saved profiles".into(),
            progress: format!("{}/3", profiles.len().min(3)),
            earned: profiles.len() >= 3,
        },
    ]
}
pub fn claim_challenges(
    x: &mut crate::experience::Experience,
    rows: &[SessionSummary],
    now: chrono::DateTime<chrono::Utc>,
    live: bool,
) -> usize {
    let list = challenges(rows, now);
    let mut claimed = 0;
    for c in list.iter().filter(|c| c.earned) {
        if x.prefs["challenge_rewards"][c.name] != json!(true) {
            x.prefs["challenge_rewards"][c.name] = json!(true);
            claimed += 1;
        }
    }
    if claimed > 0 {
        x.save(live);
    }
    claimed
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub note: String,
    pub tags: Vec<String>,
    pub mood: String,
    pub effects: String,
    pub label: String,
}
pub const JOURNAL_TAGS: [&str; 8] = [
    "flavor",
    "clouds",
    "smooth",
    "harsh",
    "terpy",
    "sleepy",
    "energetic",
    "focused",
];
pub const JOURNAL_MOODS: [&str; 5] = ["", "Calm", "Happy", "Focused", "Sleepy"];
pub const JOURNAL_EFFECTS: [&str; 5] = ["", "Smooth", "Flavorful", "Potent", "Harsh"];
fn bounded_text(v: &str, max: usize) -> String {
    v.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}
pub fn journal_entry(x: &crate::experience::Experience, id: &str) -> JournalEntry {
    let j = &x.prefs["journal"][id];
    JournalEntry {
        note: j["note"].as_str().unwrap_or("").to_string(),
        tags: j["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        mood: j["mood"].as_str().unwrap_or("").to_string(),
        effects: j["effects"].as_str().unwrap_or("").to_string(),
        label: j["label"].as_str().unwrap_or("").to_string(),
    }
}
pub fn journal_note(x: &crate::experience::Experience, id: &str) -> String {
    journal_entry(x, id).note
}
pub fn save_journal_entry(
    x: &mut crate::experience::Experience,
    id: String,
    entry: JournalEntry,
    live: bool,
) {
    x.lab.source_dirty=true;
    x.prefs["journal"][&id] = json!({
        "note": bounded_text(&entry.note, 600),
        "tags": entry.tags.into_iter().map(|t|bounded_text(&t,24)).filter(|t| !t.is_empty()).take(8).collect::<Vec<_>>(),
        "mood": if JOURNAL_MOODS.contains(&entry.mood.as_str()) { entry.mood } else { String::new() },
        "effects": if JOURNAL_EFFECTS.contains(&entry.effects.as_str()) { entry.effects } else { String::new() },
        "label": bounded_text(&entry.label, 40),
    });
    x.save(live);
}
#[cfg(test)]
pub fn cycle_journal_field(
    x: &mut crate::experience::Experience,
    id: String,
    field: &str,
    live: bool,
) {
    let mut entry = journal_entry(x, &id);
    match field {
        "mood" => {
            let i = JOURNAL_MOODS
                .iter()
                .position(|v| *v == entry.mood)
                .unwrap_or(0);
            entry.mood = JOURNAL_MOODS[(i + 1) % JOURNAL_MOODS.len()].into();
        }
        "effects" => {
            let i = JOURNAL_EFFECTS
                .iter()
                .position(|v| *v == entry.effects)
                .unwrap_or(0);
            entry.effects = JOURNAL_EFFECTS[(i + 1) % JOURNAL_EFFECTS.len()].into();
        }
        _ => {}
    }
    save_journal_entry(x, id, entry, live);
}

pub fn device_events(
    x: &crate::experience::Experience,
    snap: &Snapshot,
    filter: &str,
) -> Vec<String> {
    let f = filter.to_ascii_lowercase();
    let wanted = |cat: &str| f == "all" || f.is_empty() || f == cat;
    let mut out: Vec<(String, String)> = Vec::new();
    let category = |line: &str| {
        let l = line.to_ascii_lowercase();
        if l.contains("firmware") {
            "firmware"
        } else if l.contains("chamber")
            || l.contains("cleaning")
            || l.contains("inspection")
            || l.contains("checked")
        {
            "care"
        } else if l.contains("charging") || l.contains("battery") || l.contains("charge") {
            "charging"
        } else if l.contains("connected")
            || l.contains("connection")
            || l.contains("link")
            || l.contains("bluetooth")
        {
            "link"
        } else if l.contains("heating") || l.contains("session") || l.contains("cooled") {
            "heating"
        } else {
            "error"
        }
    };
    for a in snap.activity.iter().take(24) {
        let line = format!("{}  {}: {}", a.at, a.kind, a.message);
        out.push((category(&line).to_string(), line));
    }
    for line in x.profile()["device_events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        out.push((category(line).to_string(), line.to_owned()));
    }
    if let Some(log) = x.profile()["service_log"].as_array() {
        for v in log {
            if let (Some(at), Some(dabs)) = (v["at"].as_str(), v["dabs"].as_u64()) {
                out.push((
                    "care".into(),
                    format!("{at}  Chamber maintenance confirmed at {dabs} sessions"),
                ));
            }
        }
    }
    for r in snap.sessions.iter().take(16) {
        out.push((
            "heating".into(),
            format!(
                "{}  Session {} · {} · grade {}",
                r.started_at,
                r.title,
                format!("{:.0} F", r.target_temp_f),
                r.grade
            ),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut lines = out
        .into_iter()
        .filter(|(cat, line)| wanted(cat) && seen.insert(line.clone()))
        .map(|(_, line)| line)
        .collect::<Vec<_>>();
    lines.truncate(40);
    lines
}

pub fn chamber_guidance(snap: &Snapshot, x: &crate::experience::Experience) -> Vec<String> {
    let mut out = Vec::new();
    let Some(d) = snap.device.as_ref().filter(|d| !d.is_demo) else {
        return vec!["Connect a device to track chamber care.".into()];
    };
    let count = d.dabs_total;
    let base = x.profile()["service"]
        .as_u64()
        .and_then(|a| count.checked_sub(a as u32));
    match base {
        Some(n) if n >= 20 => out.push(format!("Cleaning due: {n} sessions since the last owner-confirmed inspection. Inspect the chamber when fully cool.")),
        Some(n) => out.push(format!("Next chamber inspection in about {} sessions.", 20u32.saturating_sub(n))),
        None => out.push("Mark an inspection to start the cleaning countdown.".into()),
    }
    out.push(format!(
        "Chamber lifetime: {} sessions · {} odometer cycles · {}",
        d.dabs_total,
        d.odom_cycles,
        d.chamber.label()
    ));
    let mut hits = 0usize;
    let mut drift = 0.0;
    for r in snap.sessions.iter().take(8) {
        if r.grade == "-" || r.mean_abs_error_f <= 0. {
            continue;
        }
        drift += r.mean_abs_error_f;
        hits += 1;
        if r.max_temp_f >= 575.0 || r.mean_abs_error_f > 18.0 {
            out.push(format!("Warm running session {}: peak {:.0} F, tracking error {:.1} F. Check contacts and chamber fit when cool.", r.title, r.max_temp_f, r.mean_abs_error_f));
            break;
        }
    }
    if hits > 0 {
        out.push(format!("Recent average tracking error: {:.1} F across {hits} sessions. A rising trend can indicate chamber wear or poor contact.", drift / hits as f64));
    }
    out.push(format!(
        "Owner-confirmed maintenance entries: {}.",
        x.profile()["service_log"].as_array().map_or(0, Vec::len)
    ));
    out
}
pub fn chamber_checklist(x: &crate::experience::Experience) -> [bool; 3] {
    let list = x.profile()["chamber_checklist"].as_array();
    let mut out = [false; 3];
    for (i, v) in list.into_iter().flatten().take(3).enumerate() {
        out[i] = v.as_bool().unwrap_or(false);
    }
    out
}
pub fn toggle_chamber_checklist(x: &mut crate::experience::Experience, index: usize, live: bool) {
    let mut list = chamber_checklist(x);
    if index < 3 {
        list[index] = !list[index];
    }
    x.set(
        "chamber_checklist",
        json!([list[0], list[1], list[2]]),
        live,
    );
}
/// Owner-confirmed maintenance must be explicit, dated and scoped to the
/// current device profile. Nothing is written for demo or missing devices.
pub fn confirm_maintenance(
    x: &mut crate::experience::Experience,
    snap: &Snapshot,
    live: bool,
) -> Result<String, String> {
    let d = snap
        .device
        .as_ref()
        .filter(|d| !d.is_demo)
        .ok_or("Connect a real device before confirming maintenance.")?;
    let list = chamber_checklist(x);
    if !list.iter().all(|v| *v) {
        return Err(
            "Complete the ISO, swab and dry checklist before confirming maintenance.".into(),
        );
    }
    if d.serial.trim().is_empty() || x.key != format!("device:{}", d.serial) {
        return Err("Maintenance is saved per device; wait for the device profile to load.".into());
    }
    let at = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let entry = json!({"at": at, "dabs": d.dabs_total, "checklist": ["ISO wipe", "Swab chamber", "Dry fully"]});
    let mut log = x.profile()["service_log"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    log.insert(0, entry);
    log.truncate(12);
    x.prefs[&x.key]["service_log"] = json!(log);
    x.prefs[&x.key]["service"] = json!(d.dabs_total);
    x.prefs[&x.key]["chamber_checklist"] = json!([false, false, false]);
    x.save(live);
    Ok(format!(
        "Maintenance confirmed for {} on {at} at {} sessions.",
        snap.device
            .as_ref()
            .map(|d| d.name.as_str())
            .unwrap_or("device"),
        d.dabs_total
    ))
}

pub fn battery_lab(x: &crate::experience::Experience, snap: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    let runs = x.profile()["battery_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.)
        .collect::<Vec<_>>();
    let active = snap
        .profiles
        .iter()
        .find(|p| Some(p.slot) == snap.active_slot)
        .or_else(|| snap.profiles.first());
    let temp = active.map_or(0., |p| p.temp_f);
    let dur = active.map_or(0., |p| p.duration_s);
    if runs.is_empty() {
        out.push("No completed discharge runs yet. An estimate needs about 5 minutes and a 2% drop off charger.".into());
    } else {
        let typical = runs.iter().sum::<f64>() / runs.len() as f64;
        let scale = if temp > 1. && dur > 0. {
            ((temp / 500.).powf(1.35)) * (dur.max(15.) / 45.).clamp(0.35, 2.5)
        } else {
            1.0
        };
        let adjusted = (typical / scale.max(0.2)).clamp(5.0, 300.0);
        out.push(format!(
            "Typical runtime at {:.0} F for {:.0} s: about {:.0} min (estimate from {} runs).",
            if temp > 1. { temp } else { 500. },
            if dur > 0. { dur } else { 45. },
            adjusted,
            runs.len()
        ));
        if runs.len() >= 2 {
            let change = runs[0] - runs[1];
            out.push(format!(
                "Health trend: {change:+.0} min since the previous run (estimate from {} runs).",
                runs.len()
            ));
        }
    }
    let lab = x.profile()["battery_lab"].as_array().into_iter().flatten();
    for run in lab.take(4) {
        out.push(format!(
            "Recorded run (estimate): {} min at {:.0} F · {:.0} s session",
            run["minutes"].as_f64().unwrap_or(0.),
            run["temp"].as_f64().unwrap_or(0.),
            run["elapsed"].as_f64().unwrap_or(0.)
        ));
    }
    if snap.live.battery_pct.is_finite()
        && !snap.live.stale
        && snap.live.updated_ms > 0
        && snap.live.battery_pct <= 25.0
    {
        out.push(format!("Low battery {:.0}%: a long session may stop early; keep the charger available (estimate).", snap.live.battery_pct));
    }
    let events = x.profile()["device_events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let charging = events
        .iter()
        .filter(|s| s.contains("Charging started"))
        .count();
    let battery = events
        .iter()
        .filter(|s| s.contains("Running on battery"))
        .count();
    if charging + battery > 0 {
        out.push(format!(
            "Charge-rate history: {} charging transitions and {} battery transitions observed.",
            charging, battery
        ));
        for ev in events
            .iter()
            .filter(|s| s.contains("Charging") || s.contains("battery"))
            .take(2)
        {
            out.push(format!("Charge history: {ev}"));
        }
    } else {
        out.push("Charge-rate history: no charge transitions observed yet.".into());
    }
    out
}
pub fn thermal_insights(snap: &Snapshot, _x: &crate::experience::Experience) -> Vec<String> {
    let mut out = Vec::new();
    for a in snap.activity.iter().take(16) {
        let m = a.message.to_ascii_lowercase();
        let k = a.kind.to_ascii_lowercase();
        if k.contains("error")
            || m.contains("blocked")
            || m.contains("denied")
            || m.contains("fault")
        {
            let reason = if m.contains("chamber") || m.contains("atomizer") {
                "Chamber reading or fit prevented the action. Cool, inspect and retry."
            } else if m.contains("battery") || m.contains("charge") || m.contains("low power") {
                "Battery level blocked the action. Charge before a long session."
            } else if m.contains("temperature")
                || m.contains("thermal")
                || m.contains("580")
                || m.contains("hot")
                || m.contains("overheat")
            {
                "Thermal guardrail or cutoff was active. Allow cooling; limits stay enforced."
            } else if m.contains("profile") || m.contains("curve") {
                "Profile or curve was not admissible. Review the saved profile and active slot."
            } else {
                "Start was blocked before reaching the heater. Review the listed reason."
            };
            out.push(format!("Start guardrail ({}): {reason}", a.at));
            break;
        }
    }
    let highs = snap
        .sessions
        .iter()
        .filter(|r| r.max_temp_f > 0.)
        .take(8)
        .collect::<Vec<_>>();
    if !highs.is_empty() {
        let peak = highs.iter().map(|r| r.max_temp_f).fold(0.0, f64::max);
        let lo = highs
            .iter()
            .map(|r| r.target_temp_f)
            .filter(|v| *v > 1.)
            .fold(f64::INFINITY, f64::min);
        let hi = highs
            .iter()
            .map(|r| r.target_temp_f)
            .fold(f64::NEG_INFINITY, f64::max);
        let range = if lo.is_finite() {
            format!(" · target range {lo:.0}-{hi:.0} F")
        } else {
            String::new()
        };
        out.push(format!(
            "Recent heat history: peak {:.0} F across {} sessions{} ({} trace samples).",
            peak,
            highs.len(),
            range,
            highs.iter().map(|r| r.trace_len).sum::<usize>()
        ));
        let mut counts = std::collections::BTreeMap::new();
        for r in &highs {
            if r.target_temp_f >= 560.0 || r.max_temp_f >= 575.0 {
                *counts.entry(r.title.clone()).or_insert(0usize) += 1;
            }
        }
        for (name, n) in counts.into_iter().filter(|(_, n)| *n >= 2) {
            out.push(format!("{name} hit high-heat limits {n} times recently. Consider a lower-temperature recipe."));
        }
    } else {
        out.push("No recent thermal history yet.".into());
    }
    out.push("Thermal guidance never relaxes safety cutoffs; limits remain unchanged.".into());
    out
}
pub fn connection_doctor(snap: &Snapshot, x: &crate::experience::Experience) -> Vec<String> {
    let mut out = Vec::new();
    let samples = x.monitor.history().iter().collect::<Vec<_>>();
    let stale = samples.iter().filter(|s| s.contains("stale")).count();
    if stale > 0 {
        out.push(format!("Stale readings observed in {stale} of {} saved link samples. Keep the device within range and away from USB 3 ports.", samples.len()));
    }
    let reads = samples
        .iter()
        .filter_map(|s| {
            let head = s.split(" ms read").next()?;
            head.split_whitespace().last()?.parse::<f64>().ok()
        })
        .collect::<Vec<_>>();
    if let Some(max) = reads
        .iter()
        .copied()
        .fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.max(v))))
    {
        let avg = reads.iter().sum::<f64>() / reads.len() as f64;
        if max > 150.0 {
            out.push(format!("Slow GATT replies observed: max {max:.0} ms, average {avg:.0} ms across {} samples. Move closer, check for USB interference, and review Windows Bluetooth power saving.", reads.len()));
        } else {
            out.push(format!(
                "Observed read timing: max {max:.0} ms, average {avg:.0} ms across {} samples.",
                reads.len()
            ));
        }
    }
    let ev = x.profile()["device_events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let drops = ev
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| s.contains("Connection lost"))
        .count();
    let drop_total = drops.max(x.drop_count());
    if drop_total > 0 {
        out.push(format!("Dropped links observed: {drop_total}. The GATT keep-alive is active; try a powered USB port and disable selective suspend for the Bluetooth radio in Windows power settings."));
    }
    let rssi = snap
        .scan
        .devices
        .iter()
        .find(|d| Some(&d.id) == snap.connection.device_id.as_ref())
        .and_then(|d| d.rssi);
    if let Some(v) = rssi {
        out.push(format!(
            "Last scan signal: {v} dBm{}.",
            if v < -75 { " (weak)" } else { "" }
        ));
    }
    if out.is_empty() {
        out.push(
            "No stale reads, slow replies, weak signal or dropped links recorded for this device."
                .into(),
        );
    }
    out.push(
        "Report uses observed timing and link events only; no hardware test is performed.".into(),
    );
    out
}

pub fn export_recipes(snap: &Snapshot) -> Result<String, String> {
    let profiles = snap
        .profiles
        .iter()
        .map(|p| {
            json!({
                "name": p.name.chars().take(64).collect::<String>(),
                "temp_f": p.temp_f,
                "duration_s": p.duration_s,
                "intensity": p.intensity,
            })
        })
        .collect::<Vec<_>>();
    let curves = serde_json::to_value(&snap.curves).map_err(|e| e.to_string())?;
    let body = json!({
        "schema": "dewpoint-recipes-v1",
        "version": 1,
        "source": {
            "family": format!("{:?}", snap.device_family()),
            "device": snap.device.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
            "firmware": snap.device.as_ref().map(|d| d.fw.clone()).unwrap_or_default(),
            "chamber": snap.device.as_ref().map(|d| d.chamber.label().to_string()).unwrap_or_default(),
        },
        "profiles": profiles,
        "curves": curves,
    });
    serde_json::to_string_pretty(&body).map_err(|e| e.to_string())
}

#[derive(Debug, Clone)]
pub struct RecipePreview {
    pub compatible: bool,
    pub profiles: usize,
    pub curves: usize,
    pub source: String,
    pub notes: Vec<String>,
    pub raw: String,
}
pub fn validate_recipe(raw: &str, snap: &Snapshot) -> Result<RecipePreview, String> {
    if raw.len() > 512 * 1024 {
        return Err("Recipe file is too large.".into());
    }
    let v: Value =
        serde_json::from_str(raw).map_err(|_| "Recipe file is not valid JSON.".to_string())?;
    if v["schema"] != "dewpoint-recipes-v1" || v["version"] != 1 {
        return Err("Unsupported recipe schema or version.".into());
    }
    let profiles = v["profiles"].as_array().ok_or("Missing profiles list.")?;
    let curves = v["curves"].as_array().ok_or("Missing curves list.")?;
    if profiles.len() > 4 || curves.len() > 64 {
        return Err("Recipe contains too many items.".into());
    }
    for p in profiles {
        let name = p["name"].as_str().ok_or("Profile name missing.")?;
        if name.len() > 64 || name.chars().any(char::is_control) {
            return Err("Unsafe profile name.".into());
        }
        let temp = p["temp_f"].as_f64().ok_or("Profile temperature missing.")?;
        let dur = p["duration_s"]
            .as_f64()
            .ok_or("Profile duration missing.")?;
        let intensity = p["intensity"]
            .as_f64()
            .ok_or("Profile intensity missing.")?;
        if !temp.is_finite()
            || !(400.0..=590.0).contains(&temp)
            || !dur.is_finite()
            || !(15.0..=120.0).contains(&dur)
            || !intensity.is_finite()
            || !(0.0..=2.0).contains(&intensity)
        {
            return Err("Recipe value is outside safe device ranges.".into());
        }
    }
    for c in curves {
        let curve: dewpoint_core::curve::Curve = serde_json::from_value(c.clone())
            .map_err(|_| "Recipe contains an invalid curve.".to_string())?;
        curve
            .validate()
            .map_err(|e| format!("Recipe curve failed validation: {e}"))?;
    }
    let source_family = v["source"]["family"].as_str().unwrap_or("");
    let current_family = format!("{:?}", snap.device_family());
    let source = v["source"]["device"]
        .as_str()
        .unwrap_or("unknown device")
        .to_string();
    let mut notes = Vec::new();
    let mut compatible = snap.device.is_some() && source_family == current_family;
    if snap.device.is_none() {
        notes.push("No device connected; compatibility cannot be verified yet.".into());
    } else if source_family != current_family {
        notes.push(format!(
            "Made for {source_family}, current device is {current_family}; values stay inert."
        ));
    }
    if let Some(d) = &snap.device {
        let fw = v["source"]["firmware"].as_str().unwrap_or("");
        if fw.is_empty() || fw != d.fw {
            compatible = false;
            notes.push(format!(
                "Firmware differs: recipe {fw}, current {}; values stay inert.",
                d.fw
            ));
        }
        let chamber = v["source"]["chamber"].as_str().unwrap_or("");
        if chamber.is_empty()
            || chamber != d.chamber.label()
            || matches!(
                d.chamber,
                dewpoint_core::fields::ChamberType::None
                    | dewpoint_core::fields::ChamberType::Unknown
            )
        {
            compatible = false;
            notes.push(format!(
                "Chamber differs: recipe {chamber}, current {}; values stay inert.",
                d.chamber.label()
            ));
        }
        let source_device = v["source"]["device"].as_str().unwrap_or("");
        if !source_device.is_empty() && !d.name.is_empty() && source_device != d.name {
            notes.push(format!(
                "Saved on {source_device}; current device is {}.",
                d.name
            ));
        }
    }
    if compatible {
        notes.push(
            "Compatible with the connected device; review every value before clicking apply."
                .into(),
        );
    }
    Ok(RecipePreview {
        compatible,
        profiles: profiles.len(),
        curves: curves.len(),
        source,
        notes,
        raw: raw.to_string(),
    })
}

pub(crate) mod backups;

pub const BACKUP_FILES: [&str; 3] = ["store.json", "voice.json", "experience.json"];
pub fn build_backup(dir: &std::path::Path) -> Result<String, String> {
    let mut files = serde_json::Map::new();
    for name in BACKUP_FILES {
        if name.contains("token") || name.contains("key") || name.contains("secret") {
            continue;
        }
        let path = dir.join(name);
        if path.exists() {
            let raw = std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
            let value: Value = serde_json::from_str(&raw).map_err(|e| format!("{name}: {e}"))?;
            files.insert(name.into(), value);
        }
    }
    serde_json::to_string_pretty(&json!({"schema": "dewpoint-backup-v1", "version": 1, "created_at": chrono::Local::now().to_rfc3339(), "files": files})).map_err(|e| e.to_string())
}
pub fn write_backup(dir: &std::path::Path, out: &std::path::Path) -> Result<usize, String> {
    let raw = build_backup(dir)?;
    let count = preview_backup(&raw)?.files.len();
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)
        .map_err(|e| format!("Cannot create new backup: {e}"))?;
    use std::io::Write;
    if let Err(e) = file.write_all(raw.as_bytes()).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(out);
        return Err(e.to_string());
    }
    Ok(count)
}
#[derive(Debug, Clone)]
pub struct BackupPreview {
    name: String,
    selected: Vec<String>,
    pub files: Vec<String>,
    pub raw: String,
}
pub fn preview_backup(raw: &str) -> Result<BackupPreview, String> {
    if raw.len() > 32 * 1024 * 1024 {
        return Err("Backup file is too large.".into());
    }
    let v: Value =
        serde_json::from_str(raw).map_err(|_| "Backup is not valid JSON.".to_string())?;
    if v["schema"] != "dewpoint-backup-v1" || v["version"] != 1 {
        return Err("Unsupported backup schema or version.".into());
    }
    let files = v["files"].as_object().ok_or("Backup has no files.")?;
    if files.is_empty() || files.len() > BACKUP_FILES.len() {
        return Err("Backup file list is invalid.".into());
    }
    let mut names = Vec::new();
    for (name, value) in files {
        if !BACKUP_FILES.contains(&name.as_str()) || !value.is_object() {
            return Err(format!("Backup contains an unexpected file: {name}"));
        }
        match name.as_str() {
            "store.json" => {
                let data: dewpoint_core::store::StoreData =
                    serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                if data.version != dewpoint_core::store::STORE_VERSION
                    || !value["sessions"].is_array()
                    || data.curve_vault.is_some()
                {
                    return Err("Unsupported store or unfinished curve recovery.".into());
                }
                for curve in data.all_curves() {
                    curve.validate().map_err(|e| e.to_string())?;
                }
            }
            "voice.json" => {
                let _: dewpoint_voice::VoicePrefs =
                    serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            }
            "experience.json" => {
                if value
                    .as_object()
                    .is_none_or(|m| m.iter().any(|(k, v)| k != "version" && !v.is_object()))
                {
                    return Err("Invalid preferences.".into());
                }
            }
            _ => return Err("Unknown file.".into()),
        }
        names.push(name.clone());
    }
    names.sort();
    Ok(BackupPreview {
        name: String::new(),
        selected: names.clone(),
        files: names,
        raw: raw.to_string(),
    })
}
pub fn apply_pending_restore(dir: &std::path::Path) -> Result<(), String> {
    let path = dir.join("restore-pending.json");
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let preview = preview_backup(&raw)?;
    if let Err(reason) = backups::guard_store(dir, &preview) {
        let cancelled = dir.join(format!("restore-cancelled-{}.json", chrono::Utc::now().timestamp_millis()));
        std::fs::rename(path, cancelled).map_err(|e| e.to_string())?;
        return Err(format!("Restore cancelled: {reason} Reopen Dewpoint to continue."));
    }
    let recovery = dir.join("backups").join(format!(
        "before-restore-{}.json",
        chrono::Utc::now().timestamp_millis()
    ));
    if BACKUP_FILES.iter().any(|name| dir.join(name).exists()) {
        write_backup(dir, &recovery)?;
    }
    restore_backup(&raw, dir)?;
    std::fs::remove_file(path).map_err(|e| e.to_string())
}
fn queue_restore(raw: &str, dir: &std::path::Path) -> Result<(), String> {
    use std::io::Write;
    backups::guard_store(dir, &preview_backup(raw)?)?;
    let path = dir.join("restore-pending.json");
    if path.exists() {
        return Err("A restore is already scheduled.".into());
    }
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
    file.write_all(raw.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    std::fs::rename(tmp, path).map_err(|e| e.to_string())
}
pub fn restore_backup(raw: &str, dir: &std::path::Path) -> Result<usize, String> {
    let preview = preview_backup(raw)?;
    let v: Value = serde_json::from_str(&preview.raw).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut count = 0;
    for name in preview.files {
        let text = serde_json::to_string_pretty(&v["files"][&name]).map_err(|e| e.to_string())?;
        let path = dir.join(&name);
        let tmp = path.with_extension("json.restore.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        count += 1;
    }
    Ok(count)
}

pub fn diagnostic_snapshot(
    version: &str,
    snap: &Snapshot,
    x: &crate::experience::Experience,
) -> String {
    let prefs = json!({"coach":x.setting("coach"),"large_hud":x.setting("a11y_large"),"contrast":x.setting("a11y_contrast")});
    let events = snap
        .activity
        .iter()
        .take(12)
        .map(|a| match a.kind.as_str() {
            "error" | "curve" | "profile" | "session" | "connection" => a.kind.as_str(),
            _ => "other",
        })
        .collect::<Vec<_>>();
    let body = json!({
        "schema": "dewpoint-diagnostic-v1",
        "version": version,
        "platform": "windows-x86_64",
        "connection": {"status": format!("{:?}", snap.connection.status)},
        "device": snap.device.as_ref().map(|d| json!({"family": format!("{:?}", d.family), "chamber": d.chamber.label(), "battery_pct": snap.live.battery_pct, "stale": snap.live.stale})),
        "sessions": snap.sessions.len(),
        "settings": {"theme": crate::THEMES.iter().find(|t|t.id==snap.settings.theme).map(|t|t.id), "hud_opacity": snap.settings.hud_opacity, "voice_model": "configured locally"},
        "timeline": x.monitor.history().iter().take(12).map(|l|if l.contains("stale"){"stale"}else{"sample"}).collect::<Vec<_>>(),
        "events": events,
        "preferences": prefs,
        "excludes": ["voice recordings", "transcripts", "journal notes", "API tokens", "signing keys", "device serial"],
    });
    serde_json::to_string_pretty(&body).unwrap_or_else(|_| "{}".into())
}

pub fn update_steps(label: &str) -> Vec<String> {
    let current = label.to_ascii_lowercase();
    [
        ("Check", "check"),
        ("Download", "download"),
        ("Verify signature and checksum", "verif"),
        ("Stage safely", "stage"),
        ("Ready / restart", "ready"),
    ]
    .iter()
    .map(|(name, key)| {
        format!(
            "{} {}: {}",
            if current.contains(key) || (current.contains("install") && *key == "ready") {
                "▶"
            } else {
                "·"
            },
            name,
            if current.contains(key) {
                "in progress or complete"
            } else {
                "not reached"
            }
        )
    })
    .collect()
}

fn sparkline(values: &[f64]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !lo.is_finite() || !hi.is_finite() {
        return "unavailable".into();
    }
    let span = (hi - lo).max(1.0);
    values
        .iter()
        .map(|v| BARS[(((v - lo) / span).clamp(0., 1.) * 7.).round() as usize])
        .collect()
}
pub fn cloud_lab_lines(record: &SessionRecord, rows: &[SessionSummary]) -> Vec<String> {
    let mut out = Vec::new();
    let peers = rows
        .iter()
        .filter(|r| {
            r.id != record.id
                && r.grade != "-"
                && r.family == record.family
                && r.kind == record.kind
        })
        .collect::<Vec<_>>();
    let temps = record
        .trace
        .iter()
        .map(|p| p.actual_f)
        .filter(|v| v.is_finite() && *v > 0.)
        .collect::<Vec<_>>();
    let (lo, hi) = temps
        .iter()
        .copied()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    let range = if lo.is_finite() {
        format!("{lo:.0}-{hi:.0} F")
    } else {
        "unavailable".into()
    };
    out.push(format!(
        "Cloud Lab · {} · {} comparable peers · {} trace samples · recorded range {range}",
        record.display_title(),
        peers.len(),
        record.trace.len()
    ));
    if let Some(score) = &record.score {
        if score.scoring_version>=3 {
            if let Some(q)=score.measurement.as_ref().filter(|_|score.scoring_version==3) {
                for (name,value) in crate::intelligence::measurement_lines(q) { out.push(format!("{name}: {value}")); }
            } else { out.push("Measured telemetry unavailable.".into()); }
        } else if score.metrics.samples>=2 {
        if let Some(draw) = &score.draw_estimate {
            out.push(format!(
                "Legacy thermal event estimate: {} events · {:.0}% pattern consistency",
                draw.events, draw.consistency_pct
            ));
        } else {
            out.push("Legacy thermal event estimate unavailable.".into());
        }
        out.push(format!(
            "Legacy thermal record: {:.1} F mean deficit · {:.0}% estimated temperature-range share · {} trace samples",
            score.metrics.pull_f, score.metrics.extraction_pct, score.metrics.samples
        ));
        } else { out.push("Historical telemetry unavailable.".into()); }
    } else {
        out.push("Thermal score unavailable.".into());
    }
    if temps.len() >= 2 {
        let step = (temps.len() / 24).max(1);
        let sampled = temps.iter().step_by(step).copied().collect::<Vec<_>>();
        out.push(format!(
            "Recorded temperature graph: {}",
            sparkline(&sampled)
        ));
    }
    let power = record
        .heater_power
        .iter()
        .flatten()
        .filter(|v| v.is_finite())
        .collect::<Vec<_>>();
    if !power.is_empty() {
        out.push(format!(
            "Heater power average: {:.2} across {} samples.",
            power.iter().map(|v| **v).sum::<f64>() / power.len() as f64,
            power.len()
        ));
    }
    if !peers.is_empty() {
        let avg = |f: &dyn Fn(&SessionSummary) -> f64| {
            peers.iter().map(|r| f(r)).sum::<f64>() / peers.len() as f64
        };
        let peer_temps = peers
            .iter()
            .map(|r| r.target_temp_f)
            .filter(|v| v.is_finite() && *v > 1.);
        let (plo, phi) = peer_temps.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
        out.push(format!("Peer records: average duration {:.0} s · target range {:.0}-{:.0} F", avg(&|r| r.duration_s), if plo.is_finite(){plo}else{0.}, if phi.is_finite(){phi}else{0.}));
    }
    out.push(
        "Uses recorded temperature and heater power; never microphone audio. No material or airflow measurement."
            .into(),
    );
    out
}

pub fn workspace_lines(rows: &[SessionSummary]) -> Vec<String> {
    let mut groups: std::collections::BTreeMap<String, Vec<&SessionSummary>> =
        std::collections::BTreeMap::new();
    for r in rows {
        groups
            .entry(format!("{:?} · {}", r.family, r.device_name))
            .or_default()
            .push(r);
    }
    let mut out = groups
        .into_iter()
        .map(|(name, list)| {
            let scored = list
                .iter()
                .filter(|r| r.grade != "-" && r.total.is_finite())
                .collect::<Vec<_>>();
            let avg = if scored.is_empty() {
                0.0
            } else {
                scored.iter().map(|r| r.total).sum::<f64>() / scored.len() as f64
            };
            let best = scored.iter().map(|r| r.total).fold(0.0, f64::max);
            let samples = list.iter().map(|r| r.trace_len).sum::<usize>();
            format!(
                "{name} · {} sessions · best {best:.1} · avg {avg:.1} · {samples} trace samples",
                list.len()
            )
        })
        .collect::<Vec<_>>();
    if out.is_empty() {
        out.push("No saved device history yet.".into());
    }
    out.push(
        "Saved history is compared by device; live telemetry is never mixed across devices.".into(),
    );
    out
}
#[cfg(test)]
pub fn filter_history_rows<'a>(
    rows: &'a [SessionSummary],
    device_label: &str,
) -> Vec<&'a SessionSummary> {
    if device_label.trim().is_empty() {
        return rows.iter().collect();
    }
    rows.iter()
        .filter(|r| format!("{:?} · {}", r.family, r.device_name) == device_label)
        .collect()
}

#[derive(Debug, Clone)]
pub struct Forecast {
    pub heat_up_s: f64,
    pub duration_s: f64,
    pub battery_use_pct: f64,
    pub profile: String,
    pub evidence: usize,
}
pub fn forecast(snap: &Snapshot, x: &crate::experience::Experience) -> Forecast {
    let profile = snap
        .profiles
        .iter()
        .find(|p| Some(p.slot) == snap.active_slot)
        .or_else(|| snap.profiles.first());
    let (name, temp, duration) = if let Some(run) = &snap.curve_run {
        (run.curve_name.clone(), run.setpoint_f, run.duration_s)
    } else if let Some(p) = profile {
        let duplicate = p
            .name
            .trim()
            .is_empty()
            .then(|| format!("Slot {}", p.slot + 1))
            .unwrap_or_else(|| p.name.clone());
        (duplicate, p.temp_f, p.duration_s)
    } else {
        ("Active profile".into(), 500.0, 45.0)
    };
    let (name, temp, duration) = (
        name,
        if temp.is_finite() && temp > 1. {
            temp
        } else {
            500.0
        },
        if duration.is_finite() && duration > 1. {
            duration
        } else {
            45.0
        },
    );
    let current = if snap.live.updated_ms > 0
        && !snap.live.stale
        && snap.live.temp_f.is_finite()
        && snap.live.temp_f > 1.
    {
        snap.live.temp_f
    } else {
        72.0
    };
    let heat_up_s = ((temp - current).max(0.) / 7.5 + 8.0).clamp(6., 120.);
    let battery_use_pct = (duration / 60. * (0.9 + (temp - 440.).max(0.) / 350.)).clamp(0.4, 15.);
    let evidence = x.prefs["personal_records"]["fastest_heat_s"].is_f64() as usize
        + snap.sessions.len().min(8);
    Forecast {
        heat_up_s,
        duration_s: duration,
        battery_use_pct,
        profile: format!("{name} · {temp:.0} F"),
        evidence,
    }
}
pub fn forecast_lines(snap: &Snapshot, x: &crate::experience::Experience) -> Vec<String> {
    let f = forecast(snap, x);
    vec![
        format!(
            "Forecast (estimate): heat-up about {:.0} s for {}",
            f.heat_up_s, f.profile
        ),
        format!(
            "Likely duration {:.0} s · battery use about {:.1}% (estimate, not a guarantee).",
            f.duration_s, f.battery_use_pct
        ),
        format!(
            "Evidence: current temperature and {} saved session/record samples.",
            f.evidence.max(1)
        ),
    ]
}

pub fn taste_guide(
    rows: &[SessionSummary],
    x: &crate::experience::Experience,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<String> {
    let mut bands: std::collections::BTreeMap<i64, (Vec<f64>, usize)> =
        std::collections::BTreeMap::new();
    for r in rows.iter().filter(|r| {
        r.trace_len >= 2 && r.target_temp_f > 1. && within(r, now, 180)
    }) {
        let Some(rating) = x.prefs["ratings"][&r.id]["Overall"]
            .as_u64()
            .filter(|v| (1..=5).contains(v))
        else {
            continue;
        };
        let band = (r.target_temp_f / 25.0).floor() as i64;
        let entry = bands.entry(band).or_insert((Vec::new(), 0));
        entry.0.push(rating as f64);
        entry.1 += r.trace_len;
    }
    let best = bands
        .into_iter()
        .filter(|(_, (scores, _))| scores.len() >= 2)
        .max_by(|a, b| {
            let av = a.1.0.iter().sum::<f64>() / a.1.0.len() as f64;
            let bv = b.1.0.iter().sum::<f64>() / b.1.0.len() as f64;
            av.total_cmp(&bv)
        });
    let Some((band, (scores, samples))) = best else {
        return vec!["Taste guide: rate at least two sessions in a temperature band to learn your golden range.".into()];
    };
    let avg = scores.iter().sum::<f64>() / scores.len() as f64;
    let tags = rows
        .iter()
        .filter(|r| r.grade != "-" && (r.target_temp_f / 25.0).floor() as i64 == band)
        .flat_map(|r| r.tags.iter().map(|t| crate::intelligence::display_score_tag(t).to_owned()))
        .filter(|t| !t.trim().is_empty())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .take(3)
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = vec![format!(
        "Golden range: {}-{} F · average rating {avg:.1}/5 across {} sessions ({} trace samples).",
        band * 25,
        band * 25 + 24,
        scores.len(),
        samples
    )];
    let notes = rows
        .iter()
        .filter(|r| {
            within(r, now, 180)
                && (r.target_temp_f / 25.).floor() as i64 == band
                && !journal_note(x, &r.id).is_empty()
        })
        .count();
    out.push(format!("Explainable suggestion: try this range for flavor; based on ratings and {notes} local journal note(s){}.", if tags.is_empty() { String::new() } else { format!("; tags: {tags}") }));
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionItem {
    pub slot: u8,
    pub name: String,
    pub temp_f: String,
    pub duration_s: String,
    pub pinned: bool,
    pub folder: String,
    pub tag: String,
}
pub const COLLECTION_FOLDERS: [&str; 4] = ["", "Daily", "Flavors", "Experiments"];
pub const COLLECTION_TAGS: [&str; 4] = ["", "favorite", "morning", "evening"];
pub fn profile_order(x: &crate::experience::Experience) -> Vec<u8> {
    let ids = x.profile()["profile_order"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_u64().filter(|n| *n < 4).map(|n| n as u8))
        .collect::<Vec<_>>();
    if ids.len() == 4 && (0..4).all(|i| ids.contains(&i)) {
        ids
    } else {
        vec![0, 1, 2, 3]
    }
}
pub fn collection_items(
    x: &crate::experience::Experience,
    snap: &Snapshot,
    query: &str,
    folder: &str,
) -> Vec<CollectionItem> {
    let q = query.trim().to_ascii_lowercase();
    let mut items = Vec::new();
    for slot in profile_order(x) {
        let Some(p) = snap.profiles.iter().find(|p| p.slot == slot) else {
            continue;
        };
        let meta = &x.profile()["profile_collections"][slot.to_string()];
        let item = CollectionItem {
            slot,
            name: if p.name.trim().is_empty() {
                format!("Slot {}", slot + 1)
            } else {
                p.name.clone()
            },
            temp_f: format!("{:.0} F", p.temp_f),
            duration_s: format!("{:.0} s", p.duration_s),
            pinned: meta["pinned"].as_bool().unwrap_or(false),
            folder: meta["folder"].as_str().unwrap_or("").to_string(),
            tag: meta["tag"].as_str().unwrap_or("").to_string(),
        };
        if !folder.is_empty() && item.folder != folder {
            continue;
        }
        if !q.is_empty()
            && !format!("{} {} {} {}", item.name, item.folder, item.tag, item.temp_f)
                .to_ascii_lowercase()
                .contains(&q)
        {
            continue;
        }
        items.push(item);
    }
    items.sort_by_key(|i| {
        (
            !i.pinned,
            profile_order(x)
                .iter()
                .position(|s| *s == i.slot)
                .unwrap_or(9),
        )
    });
    items
}
pub fn toggle_profile_pin(x: &mut crate::experience::Experience, slot: u8, live: bool) {
    let cur = x.profile()["profile_collections"][slot.to_string()]["pinned"]
        .as_bool()
        .unwrap_or(false);
    x.prefs[&x.key]["profile_collections"][slot.to_string()]["pinned"] = json!(!cur);
    x.save(live);
}
pub fn cycle_profile_folder(x: &mut crate::experience::Experience, slot: u8, live: bool) {
    let cur = x.profile()["profile_collections"][slot.to_string()]["folder"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let i = COLLECTION_FOLDERS
        .iter()
        .position(|v| *v == cur)
        .unwrap_or(0);
    x.prefs[&x.key]["profile_collections"][slot.to_string()]["folder"] =
        json!(COLLECTION_FOLDERS[(i + 1) % COLLECTION_FOLDERS.len()]);
    x.save(live);
}
pub fn cycle_profile_tag(x: &mut crate::experience::Experience, slot: u8, live: bool) {
    let cur = x.profile()["profile_collections"][slot.to_string()]["tag"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let i = COLLECTION_TAGS.iter().position(|v| *v == cur).unwrap_or(0);
    x.prefs[&x.key]["profile_collections"][slot.to_string()]["tag"] =
        json!(COLLECTION_TAGS[(i + 1) % COLLECTION_TAGS.len()]);
    x.save(live);
}
pub fn move_profile_order(
    x: &mut crate::experience::Experience,
    from: usize,
    to: usize,
    live: bool,
) {
    let mut order = profile_order(x);
    if from >= order.len() || to >= order.len() || from == to {
        return;
    }
    let item = order.remove(from);
    order.insert(to, item);
    x.set("profile_order", json!(order), live);
}

pub fn theme_presets_json(
    x: &crate::experience::Experience,
    theme_id: &str,
) -> Result<String, String> {
    let current = json!({
        "name": "current",
        "theme": theme_id,
        "gradient": x.setting("gradient"),
        "density": x.setting("density"),
        "atmosphere": x.setting("atmosphere"),
        "look": x.setting("look"),
        "ambient": x.setting("ambient"),
        "type_size": x.setting("type_size"),
        "hud_style": x.setting("adaptive"),
    });
    let mut list = vec![current];
    for i in 0..3 {
        let saved = x.profile()[format!("saved{i}")].clone();
        if saved.is_object() && saved["theme"].is_u64() {
            list.push(json!({
                "name": format!("slot-{}", i + 1),
                "theme": crate::THEMES.get(saved["theme"].as_u64().unwrap_or(0) as usize).map_or("aurora", |p| p.id),
                "gradient": saved["gradient"],
                "density": saved["density"],
                "atmosphere": saved["atmosphere"].as_u64().filter(|v| *v <= 200).unwrap_or(100),
                "look": saved["look"],
            }));
        }
    }
    serde_json::to_string_pretty(
        &json!({"schema": "dewpoint-theme-v1", "version": 1, "presets": list}),
    )
    .map_err(|e| e.to_string())
}
pub fn import_theme_presets(
    x: &mut crate::experience::Experience,
    raw: &str,
    live: bool,
) -> Result<usize, String> {
    if raw.len() > 128 * 1024 {
        return Err("Theme preset file is too large.".into());
    }
    let v: Value = serde_json::from_str(raw)
        .map_err(|_| "Theme preset file is not valid JSON.".to_string())?;
    if v["schema"] != "dewpoint-theme-v1" || v["version"] != 1 {
        return Err("Unsupported theme preset schema or version.".into());
    }
    let list = v["presets"].as_array().ok_or("Missing presets list.")?;
    if list.is_empty() || list.len() > 16 {
        return Err("Preset list must contain 1 to 16 presets.".into());
    }
    let mut saved = Vec::new();
    for p in list {
        let name = p["name"]
            .as_str()
            .map(|s| bounded_text(s, 24))
            .filter(|s| !s.is_empty())
            .ok_or("Preset name missing.")?;
        let theme = p["theme"]
            .as_str()
            .and_then(|id| crate::THEMES.iter().position(|t| t.id == id))
            .ok_or("Preset theme is unknown.")?;
        let gradient = p["gradient"]
            .as_u64()
            .filter(|v| *v <= 3)
            .ok_or("Preset gradient is invalid.")?;
        let density = p["density"]
            .as_u64()
            .filter(|v| *v <= 3)
            .ok_or("Preset density is invalid.")?;
        let atmosphere = p["atmosphere"].as_u64().filter(|v| *v <= 200).unwrap_or(100);
        let look = p["look"].as_u64().filter(|v| *v <= 4).unwrap_or(0);
        let ambient = p["ambient"].as_u64().filter(|v| *v <= 1).unwrap_or(0);
        let type_size = p["type_size"].as_u64().filter(|v| *v <= 2).unwrap_or(0);
        saved.push(json!({"name": name, "theme": theme, "gradient": gradient, "density": density, "atmosphere": atmosphere, "look": look, "ambient": ambient, "type_size": type_size}));
    }
    x.prefs["studio"]["theme_presets"] = json!(saved);
    x.prefs[&x.key]["theme_preset"] = json!(0);
    x.save(live);
    Ok(saved.len())
}
pub fn apply_theme_preset(x: &mut crate::experience::Experience, live: bool) -> Option<String> {
    let list = x.prefs["studio"]["theme_presets"].as_array()?.clone();
    if list.is_empty() {
        return None;
    }
    let index = x.setting("theme_preset") as usize % list.len();
    let p = &list[index];
    let theme = p["theme"].as_u64()? as usize;
    let id = crate::THEMES.get(theme)?.id.to_string();
    x.prefs[&x.key]["gradient"] = p["gradient"].clone();
    x.prefs[&x.key]["density"] = p["density"].clone();
    x.prefs[&x.key]["atmosphere"] = json!(p["atmosphere"].as_u64().filter(|v| *v <= 200).unwrap_or(100));
    x.prefs[&x.key]["look"] = p["look"].clone();
    x.prefs[&x.key]["ambient"] = p["ambient"].clone();
    x.prefs[&x.key]["type_size"] = p["type_size"].clone();
    x.save(live);
    Some(id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareSize {
    Square,
    Widescreen,
    Story,
}
impl Default for ShareSize {
    fn default() -> Self {
        Self::Square
    }
}
impl ShareSize {
    pub fn index(self) -> usize {
        match self {
            Self::Square => 0,
            Self::Widescreen => 1,
            Self::Story => 2,
        }
    }
    pub fn from_index(i: u64) -> Self {
        match i % 3 {
            0 => Self::Square,
            1 => Self::Widescreen,
            _ => Self::Story,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Square => "Square 1080x1080",
            Self::Widescreen => "Widescreen 1600x900",
            Self::Story => "Story 1080x1920",
        }
    }
    pub fn dims(self) -> (u32, u32) {
        match self {
            Self::Square => (1080, 1080),
            Self::Widescreen => (1600, 900),
            Self::Story => (1080, 1920),
        }
    }
}
#[derive(Debug, Clone)]
pub struct ShareOptions {
    pub size: ShareSize,
    pub show_graph: bool,
    pub show_tags: bool,
    pub background: Option<std::path::PathBuf>,
}
#[derive(Debug, Clone)]
pub struct SharePreview {
    pub width: u32,
    pub height: u32,
    pub lines: Vec<String>,
    pub warnings: Vec<String>,
    pub graph_samples: usize,
}
fn personal_like(v: &str) -> bool {
    let l = v.to_ascii_lowercase();
    l.contains("http://")
        || l.contains("https://")
        || l.contains("www.")
        || l.contains('@')
        || l.split(|c: char| !c.is_ascii_digit())
            .any(|part| part.len() >= 7)
}
pub fn share_preview(
    record: &SessionRecord,
    x: &crate::experience::Experience,
    opts: &ShareOptions,
) -> SharePreview {
    let (width, height) = opts.size.dims();
    let mut lines = vec![
        format!("Size: {} ({} x {})", opts.size.label(), width, height),
        format!("Session: {} · {}", record.display_title(), crate::intelligence::share_score_text(record)),
        format!("Graph: {}", if opts.show_graph { format!("{} trace samples", record.trace.len()) } else { "off".into() }),
        format!("Tags: {}", if opts.show_tags { if record.tags().is_empty() { "none".into() } else { record.tags().iter().map(|t| crate::intelligence::display_score_tag(t)).collect::<Vec<_>>().join(", ") } } else { "off".into() }),
        format!("Background: {}", opts.background.as_ref().map_or("theme palette".into(), |p| format!("local image {}", p.file_name().and_then(|f| f.to_str()).unwrap_or("image")))),
        "Contents: title, measured tracking or historical score, date and optional graph/tags. Journal notes and transcripts are never included.".into(),
    ];
    let mut warnings = Vec::new();
    if personal_like(&record.display_title()) || personal_like(&record.device_name) {
        warnings.push("Personal text may be visible in the profile or device name; review the preview before saving.".into());
    }
    if !journal_note(x, &record.id).trim().is_empty() {
        warnings.push(format!("This session has a private journal note (excluded, but it is not part of the card). Check the preview before sharing."));
    }
    if opts.show_tags && record.tags().iter().any(|t| personal_like(t)) {
        warnings.push(
            "A tag looks personal; turn tags off or review the preview before saving.".into(),
        );
    }
    if lines.len() > 5 {
        lines.truncate(6);
    }
    SharePreview {
        width,
        height,
        lines,
        warnings,
        graph_samples: if opts.show_graph {
            record.trace.len()
        } else {
            0
        },
    }
}
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn rgba_hex(v: u32) -> String {
    format!("#{:06x}", v & 0xffffff)
}
fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if c.len() > 1 {
            T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[(b[2] & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}
fn share_background_data(opts: &ShareOptions) -> Result<Option<(String, String)>, String> {
    let Some(path) = &opts.background else {
        return Ok(None);
    };
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "bmp" => "image/bmp",
        _ => return Err("Choose a local PNG, JPEG or BMP background.".into()),
    };
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read background: {e}"))?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("Background image exceeds 8 MiB.".into());
    }
    Ok(Some((
        mime.into(),
        format!("data:{mime};base64,{}", base64_encode(&bytes)),
    )))
}
pub fn share_svg(
    record: &SessionRecord,
    opts: &ShareOptions,
    p: Palette,
) -> Result<String, String> {
    let (w, h) = opts.size.dims();
    let bg = share_background_data(opts)?;
    let title = xml_escape(&bounded_text(&record.display_title(), 42));
    let grade = xml_escape(if record.score.as_ref().is_some_and(|sc|sc.scoring_version>=3) { "—" } else {record.grade()});
    let score_text=xml_escape(&crate::intelligence::share_score_text(record));
    let date = xml_escape(&record.started_at.chars().take(10).collect::<String>());
    let pad = 70;
    let title_size =
        ((w - 236) / (record.display_title().chars().count().clamp(1, 42) as u32)).min(62);
    let grade_size = if opts.size == ShareSize::Story {
        210
    } else {
        170
    };
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><defs><linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{base}"/><stop offset="1" stop-color="{bottom}"/></linearGradient><linearGradient id="card" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{tint}" stop-opacity="0.22"/><stop offset="1" stop-color="#080d18" stop-opacity="0.88"/></linearGradient></defs><rect width="{w}" height="{h}" fill="url(#bg)"/>"##,
        base = rgba_hex(p.base),
        bottom = rgba_hex(p.bottom),
        tint = rgba_hex(p.tint)
    );
    if let Some((_, uri)) = bg {
        svg.push_str(&format!(r##"<image width="{w}" height="{h}" href="{uri}" preserveAspectRatio="xMidYMid slice" opacity="0.55"/>"##));
    }
    svg.push_str(&format!(r##"<rect x="{pad}" y="{pad}" width="{cw}" height="{ch}" rx="42" fill="url(#card)" stroke="{rim}" stroke-width="2"/>"##, cw=w-2*pad, ch=h-2*pad, rim=rgba_hex(p.pearl())));
    svg.push_str(&format!(
        r##"<rect x="{pad}" y="{pad}" width="10" height="{ch}" rx="5" fill="{accent}"/>"##,
        ch = h - 2 * pad,
        accent = rgba_hex(p.primary)
    ));
    let tx = pad + 48;
    let mut ty = pad + 115;
    svg.push_str(&format!(r##"<text x="{tx}" y="{ty}" fill="{muted}" font-family="Segoe UI,Arial,sans-serif" font-size="28" letter-spacing="4">DEWPOINT · SESSION CARD</text>"##, muted=rgba_hex(p.secondary)));
    ty += title_size + 28;
    svg.push_str(&format!(r##"<text x="{tx}" y="{ty}" fill="#f7f7fc" font-family="Segoe UI,Arial,sans-serif" font-size="{title_size}" font-weight="700">{title}</text>"##));
    ty += grade_size + 10;
    if opts.size == ShareSize::Story {
        svg.push_str(&format!(r##"<text x="{tx}" y="{ty}" fill="{accent}" font-family="Segoe UI,Arial,sans-serif" font-size="{grade_size}" font-weight="800"><animate attributeName="opacity" values="0;1;1" dur="0.9s" fill="freeze"/>{grade}</text>"##, accent=rgba_hex(p.primary)));
    } else {
        svg.push_str(&format!(r##"<text x="{tx}" y="{ty}" fill="{accent}" font-family="Segoe UI,Arial,sans-serif" font-size="{grade_size}" font-weight="800"><animate attributeName="opacity" values="0;1;1" dur="0.9s" fill="freeze"/>{grade}</text>"##, accent=rgba_hex(p.primary)));
    }
    svg.push_str(&format!(r##"<text x="{tx}" y="{ty2}" fill="#f7f7fc" font-family="Segoe UI,Arial,sans-serif" font-size="46" font-weight="600"><animate attributeName="opacity" values="0;1" dur="0.9s" fill="freeze"/>{score_text}</text>"##, ty2=ty+54));
    ty += 115;
    if opts.show_graph && record.trace.len() >= 2 {
        let gw = w - 2 * pad - 96;
        let gh = if opts.size == ShareSize::Story {
            380
        } else {
            (h - ty - 225).max(96)
        };
        let end = record.trace.iter().map(|p| p.t).fold(1.0_f64, f64::max);
        let points = |target: bool| {
            record
                .trace
                .iter()
                .map(|pt| {
                    let v = if target { pt.target_f } else { pt.actual_f };
                    let x = tx as f64 + (pt.t / end).clamp(0., 1.) * gw as f64;
                    let y = ty as f64 + gh as f64 - (v / 650.).clamp(0., 1.) * gh as f64;
                    format!("{x:.1},{y:.1}")
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        svg.push_str(&format!(r##"<rect x="{tx}" y="{ty}" width="{gw}" height="{gh}" rx="24" fill="#0a1525" opacity="0.72"/><polyline points="{t}" fill="none" stroke="{target}" stroke-width="3" stroke-dasharray="8 7" opacity="0.7"/><polyline points="{a}" fill="none" stroke="{accent}" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>"##, t=points(true), a=points(false), target=rgba_hex(p.secondary), accent=rgba_hex(p.primary)));
        ty += gh + 48;
    }
    if opts.show_tags && !record.tags().is_empty() {
        let mut x = tx;
        for tag in record.tags().iter().take(6).map(|t| crate::intelligence::display_score_tag(t)) {
            let label = xml_escape(&bounded_text(tag, 10));
            svg.push_str(&format!(r##"<rect x="{x}" y="{ty}" width="170" height="48" rx="24" fill="{tint}" fill-opacity="0.25"/><text x="{x2}" y="{ty2}" fill="#f7f7fc" font-family="Segoe UI,Arial,sans-serif" font-size="16" text-anchor="middle">{label}</text>"##, tint=rgba_hex(p.tint), x2=x+85, ty2=ty+32));
            x += 185;
            if x + 170 > w - pad {
                break;
            }
        }
    }
    svg.push_str(&format!(r##"<text x="{tx}" y="{bottom}" fill="{muted}" font-family="Segoe UI,Arial,sans-serif" font-size="26">{date} · {fam} · local export</text></svg>"##, bottom=h-pad-18, muted=rgba_hex(p.secondary), fam=format!("{:?}", record.family)));
    Ok(svg)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &v in data {
        a = (a + v as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}
fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}
fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for y in 0..height as usize {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * width as usize * 4..(y + 1) * width as usize * 4]);
    }
    let chunks = raw.chunks(65535).collect::<Vec<_>>();
    let mut z = vec![0x78, 0x01];
    for (i, c) in chunks.iter().enumerate() {
        z.push(if i + 1 == chunks.len() { 1 } else { 0 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"IDAT", &z);
    png_chunk(&mut out, b"IEND", &[]);
    out
}
fn put_pixel(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, c: [u8; 4]) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let i = ((y as u32 * w + x as u32) * 4) as usize;
    buf[i..i + 4].copy_from_slice(&c);
}
fn fill_rect(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, rw: i32, rh: i32, c: [u8; 4]) {
    for yy in y.max(0)..(y + rh).min(h as i32) {
        for xx in x.max(0)..(x + rw).min(w as i32) {
            put_pixel(buf, w, h, xx, yy, c);
        }
    }
}
fn draw_line(
    buf: &mut [u8],
    w: u32,
    h: u32,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    c: [u8; 4],
) {
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        for oy in -1..=1 {
            for ox in -1..=1 {
                put_pixel(buf, w, h, x0 + ox, y0 + oy, c);
            }
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}
fn glyph(c: char) -> [u8; 5] {
    match c.to_ascii_uppercase() {
        'A' => [0x7E, 0x11, 0x11, 0x11, 0x7E],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
        '.' => [0, 0, 0x60, 0x60, 0],
        ':' => [0, 0x36, 0x36, 0, 0],
        '-' => [0x08, 0x08, 0x08, 0x08, 0x08],
        '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
        '%' => [0x23, 0x13, 0x08, 0x64, 0x62],
        ' ' => [0; 5],
        _ => [0x7F, 0x41, 0x5D, 0x41, 0x7F],
    }
}
fn draw_text(
    buf: &mut [u8],
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    text: &str,
    scale: i32,
    c: [u8; 4],
    max_chars: usize,
) {
    let mut cx = x;
    for ch in text.chars().take(max_chars) {
        let cols = glyph(ch);
        for (col, bits) in cols.iter().enumerate() {
            for row in 0..7 {
                if bits & (1 << row) != 0 {
                    fill_rect(
                        buf,
                        w,
                        h,
                        cx + col as i32 * scale,
                        y + row as i32 * scale,
                        scale,
                        scale,
                        c,
                    );
                }
            }
        }
        cx += 6 * scale;
        if cx + 5 * scale > w as i32 {
            break;
        }
    }
}
struct Bmp {
    w: usize,
    h: usize,
    rgb: Vec<[u8; 3]>,
}
fn decode_bmp(bytes: &[u8]) -> Result<Bmp, String> {
    if !bytes.starts_with(b"BM") || bytes.len() < 54 {
        return Err("Custom PNG background supports uncompressed 24-bit BMP; use SVG for PNG/JPEG backgrounds.".into());
    }
    let le32 = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let le16 = |o: usize| u16::from_le_bytes(bytes[o..o + 2].try_into().unwrap());
    if le32(14) != 40 || le16(26) != 1 || le16(28) != 24 || le32(30) != 0 {
        return Err("Custom PNG background supports uncompressed 24-bit BMP; use SVG for PNG/JPEG backgrounds.".into());
    }
    let offset = le32(10) as usize;
    let wi = le32(18) as i32;
    let hi = le32(22) as i32;
    if wi <= 0 || wi > 8192 || hi == 0 || hi.unsigned_abs() > 8192 {
        return Err("Background BMP dimensions are unsupported.".into());
    }
    let (bw, bh) = (wi as usize, hi.unsigned_abs() as usize);
    let stride = (bw * 3 + 3) & !3;
    if offset
        .checked_add(stride * bh)
        .is_none_or(|end| end > bytes.len())
    {
        return Err("Background BMP is truncated.".into());
    }
    let mut rgb = vec![[0u8; 3]; bw * bh];
    for y in 0..bh {
        let sy = if hi < 0 { y } else { bh - 1 - y };
        for x in 0..bw {
            let i = offset + sy * stride + x * 3;
            rgb[y * bw + x] = [bytes[i + 2], bytes[i + 1], bytes[i]];
        }
    }
    Ok(Bmp { w: bw, h: bh, rgb })
}
fn rgba(color: u32, a: u8) -> [u8; 4] {
    [
        ((color >> 16) & 255) as u8,
        ((color >> 8) & 255) as u8,
        (color & 255) as u8,
        a,
    ]
}
pub fn share_png(
    record: &SessionRecord,
    opts: &ShareOptions,
    p: Palette,
) -> Result<Vec<u8>, String> {
    let (w, h) = opts.size.dims();
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let bg = rgba(p.base, 255);
    let bottom = rgba(p.bottom, 255);
    for y in 0..h {
        let t = y as f32 / h as f32;
        let c = [
            ((bg[0] as f32) * (1. - t) + bottom[0] as f32 * t) as u8,
            ((bg[1] as f32) * (1. - t) + bottom[1] as f32 * t) as u8,
            ((bg[2] as f32) * (1. - t) + bottom[2] as f32 * t) as u8,
            255,
        ];
        for x in 0..w {
            put_pixel(&mut buf, w, h, x as i32, y as i32, c);
        }
    }
    if let Some(path) = &opts.background {
        let bytes = std::fs::read(path).map_err(|e| format!("Could not read background: {e}"))?;
        let bmp = decode_bmp(&bytes)?;
        for y in 0..h as usize {
            let sy = y * bmp.h / h as usize;
            for x in 0..w as usize {
                let sx = x * bmp.w / w as usize;
                let pix = bmp.rgb[sy * bmp.w + sx];
                let bgp = [
                    (bg[0] as f32 * 0.45 + pix[0] as f32 * 0.55) as u8,
                    (bg[1] as f32 * 0.45 + pix[1] as f32 * 0.55) as u8,
                    (bg[2] as f32 * 0.45 + pix[2] as f32 * 0.55) as u8,
                    255,
                ];
                put_pixel(&mut buf, w, h, x as i32, y as i32, bgp);
            }
        }
    }
    let pad = (w as f32 * 0.065) as i32;
    let card = [
        (p.tint >> 16) as u8 / 4,
        (p.tint >> 8) as u8 / 4,
        (p.tint & 255) as u8 / 4,
        210,
    ];
    fill_rect(
        &mut buf,
        w,
        h,
        pad,
        pad,
        w as i32 - 2 * pad,
        h as i32 - 2 * pad,
        card,
    );
    fill_rect(
        &mut buf,
        w,
        h,
        pad,
        pad,
        12,
        h as i32 - 2 * pad,
        rgba(p.primary, 255),
    );
    let tx = pad + 52;
    let scale = if opts.size == ShareSize::Story { 10 } else { 8 };
    let white = [247, 247, 252, 255];
    let accent = rgba(p.primary, 255);
    let secondary = rgba(p.secondary, 255);
    draw_text(
        &mut buf,
        w,
        h,
        tx,
        pad + 58,
        "DEWPOINT · SESSION CARD",
        4,
        secondary,
        30,
    );
    draw_text(
        &mut buf,
        w,
        h,
        tx,
        pad + 110,
        &record.display_title(),
        5,
        white,
        ((w as i32 - 2 * tx) / 30) as usize,
    );
    draw_text(
        &mut buf,
        w,
        h,
        tx,
        pad + 110 + 9 * scale,
        if record.score.as_ref().is_some_and(|sc|sc.scoring_version>=3) { "-" } else {record.grade()},
        18,
        accent,
        4,
    );
    draw_text(
        &mut buf,
        w,
        h,
        tx + 390.min(w as i32 / 4),
        pad + 225,
        &crate::intelligence::share_score_text(record),
        6,
        white,
        24,
    );
    let mut ty = pad + 345;
    if opts.show_graph && record.trace.len() >= 2 {
        let gw = w as i32 - 2 * pad - 104;
        let gh = if opts.size == ShareSize::Story {
            360
        } else {
            (h as i32 - ty - 230).max(140)
        };
        fill_rect(&mut buf, w, h, tx, ty, gw, gh, [10, 21, 37, 220]);
        let end = record.trace.iter().map(|p| p.t).fold(1.0_f64, f64::max);
        let mut prev: Option<(i32, i32)> = None;
        for pt in &record.trace {
            let x = tx + ((pt.t / end).clamp(0., 1.) * gw as f64) as i32;
            let y = ty + gh - ((pt.actual_f / 650.).clamp(0., 1.) * gh as f64) as i32;
            if let Some((px, py)) = prev {
                draw_line(&mut buf, w, h, px, py, x, y, accent);
            }
            prev = Some((x, y));
        }
        ty += gh + 40;
    }
    if opts.show_tags && !record.tags().is_empty() {
        let mut x = tx;
        for tag in record.tags().iter().take(5).map(|t| crate::intelligence::display_score_tag(t)) {
            draw_text(&mut buf, w, h, x, ty, tag, 3, white, 10);
            x += 220;
            if x + 180 > w as i32 - pad {
                break;
            }
        }
        ty += 60;
    }
    let _ = ty;
    draw_text(
        &mut buf,
        w,
        h,
        tx,
        h as i32 - pad - 48,
        &format!(
            "{} · {:?} · LOCAL EXPORT",
            record.started_at.chars().take(10).collect::<String>(),
            record.family
        ),
        4,
        secondary,
        40,
    );
    Ok(encode_png(w, h, &buf))
}
pub fn save_share_card(
    record: &SessionRecord,
    opts: &ShareOptions,
    p: Palette,
    format: &str,
    path: &std::path::Path,
) -> Result<String, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = match format {
        "svg" if ext == "svg" => share_svg(record, opts, p)?.into_bytes(),
        "png" if ext == "png" => share_png(record, opts, p)?,
        _ => return Err("Choose a matching .svg or .png file path.".into()),
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("Cannot create new card file: {e}"))?;
    use std::io::Write;
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    Ok(format!("Saved {} card to {}", format, path.display()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct CorrectionPreview {
    pub phrase: String,
    pub kind: &'static str,
    pub before: String,
    pub after: String,
    pub message: String,
}
pub fn quick_correction_command(
    command: &dewpoint_voice::VoiceCommand,
    snap: &Snapshot,
) -> Result<CorrectionPreview, String> {
    use dewpoint_voice::VoiceCommand as V;
    if snap.live.stale
        || snap.connection.status != ConnStatus::Connected
        || snap.device.is_none()
        || snap.carta.is_some()
        || snap.live.updated_ms == 0
    {
        return Err("Connect a device and wait for fresh readings.".into());
    }
    let mut profiles = snap
        .profiles
        .iter()
        .filter(|p| Some(p.slot) == snap.active_slot);
    let active = profiles
        .next()
        .filter(|_| profiles.next().is_none())
        .ok_or("Waiting for the current profile.")?;
    if !active.temp_f.is_finite() || !active.duration_s.is_finite() {
        return Err("Profile unavailable.".into());
    }
    match command {
        V::AddTemp(delta) if delta.is_finite() && *delta != 0. => {
            let live = snap.live.heating || snap.session.active;
            let base = if live && snap.live.session_target_f > 1. {
                snap.live.session_target_f
            } else if live && snap.live.target_f > 1. {
                snap.live.target_f
            } else {
                active.temp_f
            };
            let wanted = base + *delta;
            let bounded = wanted.clamp(400.0, 590.0);
            let kind = if live {
                "One-time session override"
            } else {
                "Profile edit preview"
            };
            let phrase = if *delta < 0. {
                "cooler".into()
            } else {
                "warmer".into()
            };
            let mut msg = format!(
                "{} preview: {:.0} F -> {:.0} F ({}).",
                kind,
                base,
                bounded,
                if live {
                    "not saved to the profile"
                } else {
                    "profile values are not changed until you edit and save them in Flash Profiles"
                }
            );
            if (bounded - wanted).abs() > 0.01 {
                msg.push_str(&format!(
                    " Requested {wanted:.0} F was bounded to {bounded:.0} F."
                ));
            }
            msg.push_str(" Preview only; nothing was sent or heated. Confirm in Control Deck.");
            Ok(CorrectionPreview {
                phrase,
                kind,
                before: format!("{base:.0} F"),
                after: format!("{bounded:.0} F"),
                message: msg,
            })
        }
        V::AddTime(delta) | V::SetTime(delta) if delta.is_finite() && *delta != 0. => {
            let live = snap.session.active || snap.live.heating;
            let base = if live && snap.live.planned_s > 1. {
                snap.live.planned_s
            } else if live && snap.session.planned_s > 1. {
                snap.session.planned_s
            } else {
                active.duration_s
            };
            let wanted = if matches!(command, V::SetTime(_)) {
                *delta
            } else {
                base + *delta
            };
            let bounded = wanted.clamp(15.0, 120.0);
            let kind = if live {
                "One-time session override"
            } else {
                "Profile edit preview"
            };
            let phrase = if *delta < 0. {
                "shorter".into()
            } else {
                "longer".into()
            };
            let mut msg = format!(
                "{} preview: {:.0} s -> {:.0} s ({}).",
                kind,
                base,
                bounded,
                if live {
                    "not saved to the profile"
                } else {
                    "profile duration is not changed until you edit and save it"
                }
            );
            if (bounded - wanted).abs() > 0.01 {
                msg.push_str(&format!(
                    " Requested {wanted:.0} s was bounded to {bounded:.0} s."
                ));
            }
            msg.push_str(" Preview only; nothing was sent or heated. Confirm in Control Deck.");
            Ok(CorrectionPreview {
                phrase,
                kind,
                before: format!("{base:.0} s"),
                after: format!("{bounded:.0} s"),
                message: msg,
            })
        }
        V::SelectSlot(slot) if *slot < 4 => {
            let before = format!("slot {} · {}", active.slot + 1, active.name);
            let Some(target) = snap.profiles.iter().find(|p| p.slot == *slot) else {
                return Err(format!("Profile slot {} is unavailable.", *slot + 1));
            };
            let after = format!(
                "slot {} · {} · {:.0} F · {:.0} s",
                *slot + 1,
                target.name,
                target.temp_f,
                target.duration_s
            );
            let msg = format!(
                "Profile selection preview: {before} -> {after}. This selects a saved profile only; it never starts heating. Preview only; nothing was sent. Confirm in Flash Profiles."
            );
            Ok(CorrectionPreview {
                phrase: "use the second profile".into(),
                kind: "Profile selection (no heating start)",
                before,
                after,
                message: msg,
            })
        }
        _ => Err(
            "This phrase is not a bounded temperature, duration or profile correction preview."
                .into(),
        ),
    }
}
pub fn quick_correction(input: &str, snap: &Snapshot) -> Result<CorrectionPreview, String> {
    let command =
        dewpoint_voice::parse_command(input).ok_or("No bounded correction phrase recognized.")?;
    let mut preview = quick_correction_command(&command, snap)?;
    preview.phrase = bounded_text(input, 48).to_ascii_lowercase();
    Ok(preview)
}

pub const CONVERSATION_WINDOW: Duration = Duration::from_secs(120);
pub fn remember_conversation(
    x: &mut crate::experience::Experience,
    selected: Option<&str>,
    snap: &Snapshot,
    now: Instant,
) {
    let topic = if let Some(id) = selected {
        snap.sessions
            .iter()
            .find(|r| r.id == id)
            .map(|r| format!("session:{}|{}", r.id, r.title))
    } else {
        None
    }
    .or_else(|| {
        let slot = snap.active_slot?;
        snap.profiles
            .iter()
            .find(|p| p.slot == slot)
            .map(|p| format!("profile:{}|{}", p.slot, p.name))
    });
    if let Some(topic) = topic {
        if x.conversation.as_ref().is_none_or(|(t, _)| t != &topic) {
            x.conversation = Some((topic, now));
        }
    }
}
pub fn conversation_hint(x: &crate::experience::Experience, now: Instant) -> Option<String> {
    let (topic, at) = x.conversation.as_ref()?;
    if now.saturating_duration_since(*at) > CONVERSATION_WINDOW {
        return None;
    }
    let (kind, rest) = topic.split_once(':')?;
    let (_, name) = rest.split_once('|').unwrap_or(("", rest));
    Some(format!(
        "Conversation memory ({kind}): {name} · expires in {} s · context only, no heater authority.",
        CONVERSATION_WINDOW
            .saturating_sub(now.saturating_duration_since(*at))
            .as_secs()
    ))
}
#[cfg(test)]
pub fn resolve_followup(
    x: &crate::experience::Experience,
    now: Instant,
    phrase: &str,
) -> Result<String, String> {
    let (topic, at) = x
        .conversation
        .as_ref()
        .ok_or("No recent session or profile selected.")?;
    if now.saturating_duration_since(*at) > CONVERSATION_WINDOW {
        return Err("Conversation memory expired; select a session or profile again.".into());
    }
    let l = phrase.to_ascii_lowercase();
    let refers_session = l.contains("that session")
        || l.contains("this session")
        || l.contains("that dab")
        || l.contains("about it");
    let refers_profile =
        l.contains("that profile") || l.contains("this profile") || l.contains("same profile");
    let (kind, rest) = topic
        .split_once(':')
        .ok_or("Conversation memory is invalid.")?;
    let (_, name) = rest.split_once('|').unwrap_or(("", rest));
    if (refers_session && kind != "session") || (refers_profile && kind != "profile") {
        return Err("The remembered context does not match that follow-up.".into());
    }
    if !(refers_session || refers_profile || l.contains("again") || l.contains("retry")) {
        return Err("No matching follow-up reference.".into());
    }
    Ok(format!(
        "Follow-up context: {kind} {name}. Context only; no heater authority. Use normal controls to act."
    ))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceVoiceProfile {
    pub device: String,
    pub family: String,
    pub wake: String,
    pub voice: String,
    pub length: String,
    pub humor: String,
    pub speaker: String,
    pub vocabulary: Vec<String>,
}
pub fn device_voice_profile(
    x: &crate::experience::Experience,
    snap: &Snapshot,
    voice_prefs: Option<&dewpoint_voice::VoicePrefs>,
) -> DeviceVoiceProfile {
    let device = snap
        .device
        .as_ref()
        .map(|d| d.name.clone())
        .unwrap_or_else(|| "Default profile".into());
    let family = match snap.device_family() {
        dewpoint_core::fields::DeviceFamily::Peak => "Peak Pro",
        dewpoint_core::fields::DeviceFamily::Proxy => "Proxy",
        dewpoint_core::fields::DeviceFamily::Carta => "CARTA",
    };
    let carta = snap.device_family() == dewpoint_core::fields::DeviceFamily::Carta;
    let wake = voice_prefs.map_or_else(
        || if carta { "carta" } else { "puffco" }.into(),
        |p| p.for_family(carta).wake_word,
    );
    let vocab_saved = x.profile()["voice_profile"]["vocabulary"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let vocabulary = if vocab_saved.is_empty() {
        voice_prefs
            .map(|p| p.vocabulary.clone())
            .unwrap_or_default()
    } else {
        vocab_saved
    };
    DeviceVoiceProfile {
        device: device.clone(),
        family: family.into(),
        wake,
        voice: ["Off", "Minimal", "Friendly", "Professional", "Playful"]
            .get(x.setting("voice").min(4) as usize)
            .unwrap_or(&"Off")
            .to_string(),
        length: ["Normal", "Short", "Detailed"]
            .get(x.setting("length").min(2) as usize)
            .unwrap_or(&"Normal")
            .to_string(),
        humor: if x.setting("humor") == 1 { "On" } else { "Off" }.into(),
        speaker: x.setting("speaker").to_string(),
        vocabulary,
    }
}
pub fn voice_profile_lines(
    x: &crate::experience::Experience,
    snap: &Snapshot,
    voice_prefs: Option<&dewpoint_voice::VoicePrefs>,
) -> Vec<String> {
    let profile = device_voice_profile(x, snap, voice_prefs);
    vec![
        format!("Voice profile for {} ({}) · saved separately under {}", profile.device, profile.family, if x.key.starts_with("device:") { &x.key } else { "default profile" }),
        format!("Wake: {} · Voice: {} · Length: {} · Humor: {} · Speaker: {} · Vocabulary: {}", profile.wake, profile.voice, profile.length, profile.humor, profile.speaker, if profile.vocabulary.is_empty() { "none".into() } else { profile.vocabulary.join(", ") }),
        "Peak Pro, Proxy and CARTA keep their own wake word and device profile; live speech uses the saved selections after owner enablement.".into(),
    ]
}

fn line(v: impl Into<String>) -> El {
    label(v.into(), 11.5, 500., MUTED).w_full().wrap()
}
fn head(p: Palette, title: &str, key: &str) -> El {
    label(title, 11.5, 700., p.primary).key(key).w_full()
}

fn current_share_options(x: &crate::experience::Experience) -> ShareOptions {
    let bg = x.profile()["share_background"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .map(std::path::PathBuf::from);
    ShareOptions {
        size: ShareSize::from_index(x.setting("share_size")),
        show_graph: x.setting("share_graph") != 1,
        show_tags: x.setting("share_tags") != 1,
        background: bg,
    }
}
fn share_signature(record: &SessionRecord, opts: &ShareOptions) -> String {
    format!(
        "{}|{}|{}|{}|{}",
        record.id,
        opts.size.index(),
        opts.show_graph,
        opts.show_tags,
        opts.background
            .as_ref()
            .map_or(String::new(), |p| p.to_string_lossy().into_owned())
    )
}

/// Explain the existing cue admission rules without changing any sampling,
/// command, caption or speech behavior. The status is descriptive, not a safety gate.
fn coach_status_message(
    snap: &Snapshot,
    enabled: bool,
    live: bool,
    ptt: bool,
    error_popup: bool,
    sample_too_old: bool,
    voice_state: Option<dewpoint_voice::VoiceState>,
    another_caption: bool,
) -> &'static str {
    use dewpoint_core::fields::{ChamberType, OpState};
    use dewpoint_voice::VoiceState;
    if !enabled { return "Off. Turn Voice coach on to enable automatic prompts."; }
    if !live { return "Preview only. Open the live app and connect your device for real prompts and audio."; }
    if snap.connection.status != ConnStatus::Connected || snap.device.as_ref().is_none_or(|d| d.is_demo || d.serial.trim().is_empty()) {
        return "On, waiting for a connected device.";
    }
    if snap.device.as_ref().is_none_or(|d| matches!(d.chamber, ChamberType::None | ChamberType::Unknown)) {
        return "On, waiting for a recognized chamber.";
    }
    if sample_too_old || snap.live.stale || snap.live.updated_ms == 0
        || matches!(snap.live.state, OpState::Unknown | OpState::Version | OpState::Bonding | OpState::FactoryTest)
        || !snap.live.temp_f.is_finite()
        || !(if snap.live.session_target_f > 1.0 { snap.live.session_target_f } else { snap.live.target_f }).is_finite()
    { return "On, waiting for current device readings."; }
    if ptt { return "On, paused during push-to-talk."; }
    if error_popup { return "On, paused while an error is displayed."; }
    if voice_state == Some(VoiceState::Muted) {
        return "On, paused because the microphone service is muted.";
    }
    if another_caption { return "On, waiting for another reply or caption to finish."; }
    if snap.live.heating && snap.live.state.is_heating() {
        "On, watching the heating session. Prompts appear at selected device-state changes."
    } else {
        "On, waiting for heating or a session transition. No command or microphone is needed."
    }
}

fn coach_audio_ready(known_off: bool, status_present: bool, voice_busy: bool) -> bool {
    // Never announce coach audio into a listening, starting, stopping or
    // unconfirmed microphone. Treat an unobserved owner state as unavailable.
    known_off && !status_present && !voice_busy
}
fn coach_can_speak(s: &State) -> bool {
    let host = s.service_ui.status.as_ref();
    coach_audio_ready(host.is_some_and(|h| !h.closing && matches!(h.voice, crate::service_lifecycle::Phase::Off)),
        host.is_some_and(|h| h.voice_status.is_some()),
        s.bridge.service_pending() || s.local_whisper_voice_owned() || s.voice_auto_setup_pending())
}

fn coach_pace(x: &crate::experience::Experience) -> u64 {
    x.layout_value("coach_pace").as_u64().filter(|v| *v <= 100).unwrap_or(COACH_PACE_DEFAULT)
}
fn set_coach_pace(s: &mut State, value: u64, persist: bool) {
    s.experience.set("coach_pace", json!(value.min(100)), persist && s.live_launch);
}
fn coach_pace_slider(p: Palette, x: &crate::experience::Experience) -> El {
    use crate::bound_pages::PageFeedback;
    let value = coach_pace(x);
    let interval = x.coach.spacing(value).as_secs_f32();
    let w = 200.;
    let knob = 16.;
    let travel = w - knob;
    let progress = value as f32 / 100.;
    col().w_full().gap(5.)
        .child(label(format!("Status update frequency: {value}%"), 12., 650., TEXT))
        .child(label(format!("Routine status spacing: {interval:.1}s · {}", if x.coach.learned_ms.is_some() {"adapted from observed timing"} else {"default cadence"}), 11., 450., MUTED).w_full().wrap())
        .child(row().w_full().gap(6.).center_y().flex_wrap()
            .child(crate::experience::chip(p,"−").key("coach-pace-minus").label("Fewer status updates")
                .on_press(move |s:&mut State| {let next=coach_pace(&s.experience).saturating_sub(10);set_coach_pace(s,next,true);}))
            .child(rune::el().key("coach-pace-slider").role("slider").label("Status update frequency")
                .help("Fewer notifications at the left; more frequent status updates at the right. Not a device control.")
                .size(w,24.).radius(12.).with_slider_feedback(p.secondary,true)
                .on_drag(move |s:&mut State,d:&mut rune::Drag,tx:&mut rune::Tx|{
                    if matches!(d.phase,rune::Phase::Down){d.data=coach_pace(&s.experience) as f32;}
                    // Only commit on release; a lost/cancelled gesture restores
                    // the exact preference and does not write it to disk.
                    if d.cancelled(){set_coach_pace(s,d.data as u64,false);}
                    else if d.w>0.&&d.x.is_finite(){set_coach_pace(s,(100.*d.x/d.w).round().clamp(0.,100.) as u64,matches!(d.phase,rune::Phase::Up));}
                    tx.instant();
                })
                .child(rune::el().absolute(0.,9.).size(w,6.).radius(3.).fill(ca(0xffffff,0.14)))
                .child(rune::el().absolute(0.,9.).size(knob/2.+progress*travel,6.).radius(3.).fill(ca(p.secondary,0.85)))
                .child(rune::el().absolute(progress*travel,4.).size(knob,knob).radius(knob/2.).fill(c(p.secondary))))
            .child(crate::experience::chip(p,"+").key("coach-pace-plus").label("More frequent status updates")
                .on_press(move |s:&mut State| {let next=(coach_pace(&s.experience)+10).min(100);set_coach_pace(s,next,true); })))
        .child(label("Fewer ← status alerts → More frequent",10.5,450.,MUTED).wrap())
}

pub fn flow_panel(p: Palette, s: &State) -> El {
    let snap = s.bridge.snapshot();
    let now = chrono::Utc::now();
    let monotonic = Instant::now();
    let x = &s.experience;
    let mut card = col()
        .gap(8.)
        .w_full()
        .padding(12.)
        .radius(16.)
        .fill(ca(p.base, 0.35))
        .border(1., ca(p.tint, 0.22))
        .key("flow-panel");
    let Some(section) = x.section else {
        return card;
    };
    if section == 0 {
        let enabled = x.setting("coach") == 1;
        let voice_state = s.service_ui.status.as_ref().and_then(|v| v.voice_status.as_ref()).map(|st| st.state);
        let another_caption = dewpoint_rune_preview::speaking() || s.hud_subtitle.current(monotonic)
            .is_some_and(|subtitle| subtitle.kind != crate::hud_native::HudSubtitleKind::Coach);
        let status = coach_status_message(&snap, enabled, s.live_launch, x.ptt, s.error_popup.is_some(),
            s.live_launch && crate::physical_control_render::now_ms().abs_diff(snap.live.updated_ms) > 2000,
            voice_state, another_caption);
        card = card
            .child(head(p, "HOW TO USE VOICE COACH", "coach-how-to"))
            .child(line("Voice coach is an optional automatic status announcer, separate from voice commands. It uses device readings for short prewritten prompts around warm-up, target reached and session transitions. It never listens to you, starts a session or changes the device."))
            .child(line("1. Connect your device first; these preferences are saved separately per device. 2. Set Voice coach to On above. 3. Open the HUD and watch for the Voice coach caption during a session."))
            .child(label(status, 12., 650., if enabled { p.primary } else { MUTED }).w_full().wrap().key("coach-status").role("status"))
            .child(line("You can leave the microphone listening for voice commands; coach captions still appear between your own phrases and replies. Coach audio requires the microphone to be fully stopped, not just muted. Prompts pause during microphone mute, push-to-talk, other captions or replies, and errors."))
            .child(line("Coach captions are device status only. The retired timed breathing option is no longer used; existing saved preferences are preserved. The coach does not measure breathing or provide breathing instructions or safety warnings. Keep using the device's own indicators."));
        card = card.child(coach_pace_slider(p, x))
            .child(crate::experience::choice(p, x, "coach_style", "Coach style", &COACH_STYLES))
            .child(line("The slider spaces routine status updates only; warm-up, target reached, and session end remain timely. The app adapts spacing after a fully observed run, ignoring incomplete observations. Device and session timing never change."));
        card = card.child(crate::experience::choice(
            p,
            x,
            "voice",
            "Spoken replies",
            &["Off", "Minimal", "Friendly", "Professional", "Playful"],
        ));
        let audio = if !enabled || x.setting("voice") == 0 { "Coach audio: Off (captions only)." }
            else if !s.live_launch { "Coach audio: Preview only." }
            else if !dewpoint_rune_preview::local_tts::status_for(x.tts_provider(true)).present { "Coach audio: Install the selected local voice in Voice & AI. Captions only until ready." }
            else if coach_can_speak(s) { "Coach audio: Local voice files present; verified before speaking." }
            else { "Coach audio: Paused until the microphone is confirmed stopped. Captions can still appear while listening." };
        card = card.child(label(audio, 12., 600., p.secondary).w_full().wrap().key("coach-audio-status").role("status"))
            .child(line("Spoken replies Off means HUD captions only. Other modes also affect voice-command replies. Install or select the offline voice in Settings > Voice & AI > Spoken replies."));
        if enabled && let Some((text, _)) = &x.last_coach {
            card = card.child(line(format!("Last coach prompt (not a live status): {text}")));
        }
        if let Some(hint) = conversation_hint(x, monotonic) {
            card = card.child(line(hint).key("flow-conversation"));
        }
        for l in forecast_lines(&snap, x) {
            card = card.child(line(l));
        }

        let a = x;
        card = card
            .child(head(p, "ACCESSIBILITY", "flow-accessibility"))
            .child(
                row()
                    .gap(6.)
                    .flex_wrap()
                    .child(
                        crate::experience::chip(
                            p,
                            format!(
                                "Large HUD · {}",
                                if a.setting("a11y_large") == 1 {
                                    "On"
                                } else {
                                    "Off"
                                }
                            ),
                        )
                        .key("a11y-large")
                        .on_press(|s: &mut State| {
                            let v = if s.experience.setting("a11y_large") == 1 {
                                0
                            } else {
                                1
                            };
                            s.experience.set("a11y_large", json!(v), s.live_launch)
                        }),
                    )
                    .child(
                        crate::experience::chip(
                            p,
                            format!(
                                "High contrast · {}",
                                if a.setting("a11y_contrast") == 1 {
                                    "On"
                                } else {
                                    "Off"
                                }
                            ),
                        )
                        .key("a11y-contrast")
                        .on_press(|s: &mut State| {
                            let v = if s.experience.setting("a11y_contrast") == 1 {
                                0
                            } else {
                                1
                            };
                            s.experience.set("a11y_contrast", json!(v), s.live_launch)
                        }),
                    )
                    .child(
                        crate::experience::chip(
                            p,
                            format!(
                                "Reduced motion · {}",
                                if a.setting("a11y_motion") == 1 {
                                    "On"
                                } else {
                                    "Off"
                                }
                            ),
                        )
                        .key("a11y-motion")
                        .on_press(|s: &mut State| {
                            let v = if s.experience.setting("a11y_motion") == 1 {
                                0
                            } else {
                                1
                            };
                            s.experience.set("a11y_motion", json!(v), s.live_launch)
                        }),
                    )
                    .child(
                        crate::experience::chip(
                            p,
                            format!(
                                "Captions · {}",
                                if a.setting("a11y_captions") == 0 {
                                    "On"
                                } else {
                                    "Off"
                                }
                            ),
                        )
                        .key("a11y-captions")
                        .on_press(|s: &mut State| {
                            let v = if s.experience.setting("a11y_captions") == 0 {
                                1
                            } else {
                                0
                            };
                            s.experience.set("a11y_captions", json!(v), s.live_launch)
                        }),
                    ),
            );
        card = card.child(line(
            "Use Tab to move between controls and Enter to select. Eligible coach prompts remain visible independently of voice-command captions.",
        ));
    }
    if section == 1 {
        for l in taste_guide(&snap.sessions, x, now) {
            card = card.child(line(l));
        }

        let journal_id = s
            .selected_session
            .clone()
            .or_else(|| snap.sessions.first().map(|r| r.id.clone()));
        card = card.child(head(p, "SESSION JOURNAL · local only", "flow-journal"));
        if let Some(id) = journal_id {
            let entry = journal_entry(x, &id);
            let saved_note = entry.note.clone();
            let local = TextEdit::new(saved_note.clone());
            let edit = if x.journal_for == id {
                x.journal.as_ref().unwrap_or(&local)
            } else {
                &local
            };
            let title = snap
                .sessions
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.title.clone())
                .unwrap_or_else(|| "Selected session".into());
            let edit_id = id.clone();
            let edit_note = saved_note;
            card = card.child(line(format!("Journal for {title}"))).child(
                crate::text_fields::single_line(edit, TextStyle::new(12., 500.))
                    .key("journal-note")
                    .label("Session journal note")
                    .max_len(600)
                    .w_full()
                    .h(32.)
                    .px(8.)
                    .radius(8.)
                    .fill(ca(p.base, 0.5))
                    .color(c(TEXT))
                    .placeholder("Flavor, feel, technique...", c(MUTED))
                    .on_edit_opt(move |s: &mut State| {
                        if s.experience.journal_for != edit_id {
                            s.experience.journal_for = edit_id.clone();
                            s.experience.journal = Some(TextEdit::new(edit_note.clone()));
                        }
                        Some(
                            s.experience
                                .journal
                                .get_or_insert_with(|| TextEdit::new(edit_note.clone())),
                        )
                    }),
            );
            let saved_label = entry.label.clone();
            let local_label = TextEdit::new(saved_label.clone());
            let label_edit = if x.journal_label_for == id {
                x.journal_label.as_ref().unwrap_or(&local_label)
            } else {
                &local_label
            };
            let label_id = id.clone();
            let label_saved = saved_label;
            card = card.child(
                crate::text_fields::single_line(label_edit, TextStyle::new(12., 500.))
                    .key("journal-label")
                    .label("Strain or concentrate label")
                    .max_len(40)
                    .w_full()
                    .h(32.)
                    .px(8.)
                    .radius(8.)
                    .fill(ca(p.base, 0.5))
                    .color(c(TEXT))
                    .placeholder("Optional local strain or concentrate label", c(MUTED))
                    .on_edit_opt(move |s: &mut State| {
                        if s.experience.journal_label_for != label_id {
                            s.experience.journal_label_for = label_id.clone();
                            s.experience.journal_label = Some(TextEdit::new(label_saved.clone()));
                        }
                        Some(
                            s.experience
                                .journal_label
                                .get_or_insert_with(|| TextEdit::new(label_saved.clone())),
                        )
                    }),
            );
            let tags = entry.tags.clone();
            let mut tag_row = row().gap(4.).flex_wrap();
            for tag in JOURNAL_TAGS {
                let active = tags.iter().any(|t| t == tag);
                let idc = id.clone();
                tag_row = tag_row.child(
                    crate::experience::chip(p, format!("{}{tag}", if active { "• " } else { "+" }))
                        .key(format!("journal-tag-{tag}"))
                        .on_press(move |s: &mut State| {
                            let mut e = journal_entry(&s.experience, &idc);
                            if let Some(i) = e.tags.iter().position(|t| t == tag) {
                                e.tags.remove(i);
                            } else if e.tags.len() < 8 {
                                e.tags.push(tag.to_owned());
                            }
                            if let Some(edit) = &s.experience.journal {
                                if s.experience.journal_for == idc {
                                    e.note = edit.text.clone();
                                }
                            }
                            if let Some(edit) = &s.experience.journal_label {
                                if s.experience.journal_label_for == idc {
                                    e.label = edit.text.clone();
                                }
                            }
                            save_journal_entry(&mut s.experience, idc.clone(), e, s.live_launch);
                        }),
                );
            }
            for tag in tags.iter().filter(|t|!JOURNAL_TAGS.contains(&t.as_str())) {
                let tag=tag.clone();
                let id=id.clone();
                tag_row=tag_row.child(crate::experience::chip(p,format!("{tag} ×")).on_press(move|s:&mut State|{
                    let mut e=journal_entry(&s.experience,&id);
                    e.tags.retain(|t|t!=&tag);
                    save_journal_entry(&mut s.experience,id.clone(),e,s.live_launch);
                }));
            }
            let empty=TextEdit::new("");
            let tag=if x.tag_for==id{x.custom_tag.as_ref().unwrap_or(&empty)}else{&empty};
            let tag_id=id.clone();
            let add_id=id.clone();
            let new_tag=bounded_text(&tag.text,24);
            let add=crate::experience::chip(p,"Add tag").key("journal-tag-add").disabled(new_tag.is_empty()||tags.len()>=8)
                .on_press(move |s:&mut State|{
                    let mut e=journal_entry(&s.experience,&add_id);
                    if !new_tag.is_empty() && e.tags.len()<8 && !e.tags.iter().any(|t|t.eq_ignore_ascii_case(&new_tag)){
                        e.tags.push(new_tag.clone());
                        save_journal_entry(&mut s.experience,add_id.clone(),e,s.live_launch);
                        s.experience.custom_tag=None;
                    }
                });
            tag_row=tag_row.child(crate::text_fields::single_line(tag,TextStyle::new(12.,500.)).key("journal-custom-tag").label("Custom tag")
                .max_len(24).w(156.).h(30.).px(8.).radius(8.).fill(ca(p.base,0.5)).color(c(TEXT))
                .placeholder("Custom tag",c(MUTED)).on_edit_opt(move|s:&mut State|{
                    if s.experience.tag_for!=tag_id{s.experience.custom_tag=None;s.experience.tag_for=tag_id.clone();}
                    Some(s.experience.custom_tag.get_or_insert_with(||TextEdit::new("")))
                })).child(add);
            let id_mood = id.clone();
            let id_eff = id.clone();
            let draft_from_state = |s: &mut State, id: &str| {
                let mut e = journal_entry(&s.experience, id);
                if s.experience.journal_for == id {
                    if let Some(edit) = &s.experience.journal {
                        e.note = edit.text.clone();
                    }
                }
                if s.experience.journal_label_for == id {
                    if let Some(edit) = &s.experience.journal_label {
                        e.label = edit.text.clone();
                    }
                }
                e
            };
            let id_save = id.clone();
            card = card.child(tag_row)
            .child(row().gap(6.).flex_wrap()
                .child(crate::experience::chip(p, format!("Mood: {}", if entry.mood.is_empty(){"—"}else{&entry.mood})).key("journal-mood").on_press(move |s:&mut State|{
                    let mut e=draft_from_state(s,&id_mood);
                    let i=JOURNAL_MOODS.iter().position(|v|*v==e.mood).unwrap_or(0);
                    e.mood=JOURNAL_MOODS[(i+1)%JOURNAL_MOODS.len()].into();
                    save_journal_entry(&mut s.experience,id_mood.clone(),e,s.live_launch);
                }))
                .child(crate::experience::chip(p, format!("Effects: {}", if entry.effects.is_empty(){"—"}else{&entry.effects})).key("journal-effects").on_press(move |s:&mut State|{
                    let mut e=draft_from_state(s,&id_eff);
                    let i=JOURNAL_EFFECTS.iter().position(|v|*v==e.effects).unwrap_or(0);
                    e.effects=JOURNAL_EFFECTS[(i+1)%JOURNAL_EFFECTS.len()].into();
                    save_journal_entry(&mut s.experience,id_eff.clone(),e,s.live_launch);
                }))
                .child(crate::experience::chip(p, "Save journal").key("journal-save").on_press(move |s:&mut State|{
                    let e=draft_from_state(s,&id_save);
                    save_journal_entry(&mut s.experience,id_save.clone(),e,false);
                    s.experience.note=if s.live_launch {
                        match s.experience.persist(){
                            Ok(())=>"Journal saved locally.".into(),
                            Err(message)=>message,
                        }
                    }else{"Journal updated in memory.".into()};
                })));
        } else {
            card = card.child(line(
                "Select a session in History to write a local journal note.",
            ));
        }

        card = card.child(head(p, "CLOUD LAB", "flow-cloud-lab"));
        if let Some(record) = s.selected_session_detail.as_ref() {
            for l in cloud_lab_lines(record, &snap.sessions) {
                card = card.child(line(l));
            }
        } else {
            card = card.child(line("Select a scored session in History to compare draw rhythm, temperature traces and peers."));
        }

        card = card.child(head(
            p,
            "SHARE CARDS · local files only",
            "flow-share-cards",
        ));
        if let Some(record) = s.selected_session_detail.as_ref() {
            let opts = current_share_options(x);
            let sig = share_signature(record, &opts);
            let bg_name = opts
                .background
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("theme");
            card = card.child(
                row()
                    .gap(6.)
                    .flex_wrap()
                    .child(
                        crate::experience::chip(p, format!("Size: {}", opts.size.label()))
                            .key("share-size")
                            .on_press(|s: &mut State| {
                                let next = (s.experience.setting("share_size") + 1) % 3;
                                s.experience.set("share_size", json!(next), s.live_launch);
                                s.experience.share_ready = None;
                            }),
                    )
                    .child(crate::experience::choice(
                        p,
                        x,
                        "share_graph",
                        "Session graph",
                        &["On", "Off"],
                    ))
                    .child(crate::experience::choice(
                        p,
                        x,
                        "share_tags",
                        "Session tags",
                        &["On", "Off"],
                    ))
                    .child(
                        crate::experience::chip(p, format!("Background: {bg_name}"))
                            .key("share-background")
                            .on_press(|_: &mut State, tx: &mut rune::Tx| {
                                let options = rune::FileDialogOptions {
                                    title: "Choose a local share-card background".into(),
                                    ..Default::default()
                                }
                                .filter("PNG/JPEG (SVG) or 24-bit BMP (PNG)", &["png", "jpg", "jpeg", "bmp"]);
                                tx.open_file(options, |s: &mut State, result, _| match result {
                                    Ok(Some(path)) => {
                                        s.experience.set(
                                            "share_background",
                                            json!(path.to_string_lossy()),
                                            s.live_launch,
                                        );
                                        s.experience.share_ready = None;
                                    }
                                    Ok(None) => {}
                                    Err(e) => {
                                        s.experience.note = format!("Background not selected: {e}")
                                    }
                                });
                            }),
                    )
                    .child(
                        crate::experience::chip(p, "Use theme background")
                            .key("share-background-clear")
                            .on_press(|s: &mut State| {
                                s.experience
                                    .set("share_background", Value::Null, s.live_launch);
                                s.experience.share_ready = None;
                            }),
                    ),
            );
            card = card.child(
                crate::experience::chip(p, "Preview privacy sheet")
                    .key("share-preview")
                    .on_press(move |s: &mut State| {
                        let snap = s.bridge.snapshot();
                        let Some(record) = s.selected_session_detail.as_ref() else {
                            s.experience.note = "Select a session first.".into();
                            return;
                        };
                        let opts = current_share_options(&s.experience);
                        let preview = share_preview(record, &s.experience, &opts);
                        s.experience.share_ready = Some(share_signature(record, &opts));
                        s.experience.note = format!(
                            "Share preview: {} x {} · {} graph samples · {} warning(s).",
                            preview.width,
                            preview.height,
                            preview.graph_samples,
                            preview.warnings.len()
                        );
                        drop(snap);
                    }),
            );
            let preview = share_preview(record, x, &opts);
            for l in &preview.lines {
                card = card.child(line(format!("Will save: {l}")));
            }
            if preview.warnings.is_empty() {
                card = card.child(line(
                    "Privacy preview: no personal text pattern detected in the included fields.",
                ));
            }
            for w in &preview.warnings {
                card = card.child(line(format!("Warning: {w}")));
            }
            let ready = x.share_ready.as_deref() == Some(sig.as_str());

            card = card.child(
                row()
                    .gap(6.)
                    .flex_wrap()
                    .child(
                        crate::experience::chip(p, "Save SVG after preview")
                            .key("share-save-svg")
                            .disabled(!ready || !s.live_launch)
                            .on_press(move |s: &mut State| {
                                let Some(record) = s.selected_session_detail.as_ref() else {
                                    return;
                                };
                                let opts = current_share_options(&s.experience);
                                if !s.live_launch
                                    || s.experience.share_ready.as_ref()
                                        != Some(&share_signature(record, &opts))
                                {
                                    return;
                                }
                                let path = dewpoint_core::store::data_dir()
                                    .join("share-cards")
                                    .join(format!(
                                        "dewpoint-card-{}-{}.svg",
                                        chrono::Local::now().format("%Y%m%d-%H%M%S"),
                                        record
                                            .id
                                            .chars()
                                            .filter(|c| c.is_ascii_alphanumeric())
                                            .take(8)
                                            .collect::<String>()
                                    ));
                                let msg = save_share_card(&record, &opts, p, "svg", &path);
                                s.experience.note =
                                    msg.unwrap_or_else(|e| format!("Share SVG failed: {e}"));
                            }),
                    )
                    .child(
                        crate::experience::chip(p, "Save PNG after preview")
                            .key("share-save-png")
                            .disabled(!ready || !s.live_launch)
                            .on_press(move |s: &mut State| {
                                let Some(record) = s.selected_session_detail.as_ref() else {
                                    return;
                                };
                                let opts = current_share_options(&s.experience);
                                if !s.live_launch
                                    || s.experience.share_ready.as_ref()
                                        != Some(&share_signature(record, &opts))
                                {
                                    return;
                                }
                                let path = dewpoint_core::store::data_dir()
                                    .join("share-cards")
                                    .join(format!(
                                        "dewpoint-card-{}-{}.png",
                                        chrono::Local::now().format("%Y%m%d-%H%M%S"),
                                        record
                                            .id
                                            .chars()
                                            .filter(|c| c.is_ascii_alphanumeric())
                                            .take(8)
                                            .collect::<String>()
                                    ));
                                let msg = save_share_card(&record, &opts, p, "png", &path);
                                s.experience.note =
                                    msg.unwrap_or_else(|e| format!("Share PNG failed: {e}"));
                            }),
                    ),
            );
            card = card.child(line("SVG animates the score. PNG is still and accepts 24-bit BMP backgrounds. Files stay on this computer."));
        } else {
            card = card.child(line(
                "Select a scored session in History to preview and export a local share card.",
            ));
        }
    }
    if section == 2 {
        card = card.child(head(p, "QUICK CORRECTION PREVIEWS", "flow-corrections"));
        card = card.child(
            row()
                .gap(6.)
                .flex_wrap()
                .child(
                    crate::experience::chip(p, "Preview cooler")
                        .key("correction-cooler")
                        .on_press(|s: &mut State| {
                            let snap = s.bridge.snapshot();
                            s.experience.correction_preview =
                                quick_correction("cooler", &snap).ok();
                        }),
                )
                .child(
                    crate::experience::chip(p, "Preview shorter")
                        .key("correction-shorter")
                        .on_press(|s: &mut State| {
                            let snap = s.bridge.snapshot();
                            s.experience.correction_preview =
                                quick_correction("shorter", &snap).ok();
                        }),
                )
                .child(
                    crate::experience::chip(p, "Preview second profile")
                        .key("correction-profile")
                        .on_press(|s: &mut State| {
                            let snap = s.bridge.snapshot();
                            s.experience.correction_preview =
                                quick_correction("use the second profile", &snap).ok();
                        }),
                ),
        );
        if let Some(c) = &x.correction_preview {
            card = card.child(line(format!(
                "{} · {} -> {} · {}",
                c.kind, c.before, c.after, c.message
            )));
        }
        card = card.child(line("Shows exact bounded profile versus one-time override before sending; no unseen heater action."));

        card = card.child(head(p, "PROFILE COLLECTIONS", "flow-collections"));
        let search_local = TextEdit::new("");
        let search = x.collection_search.as_ref().unwrap_or(&search_local);
        let query = search.text.clone();
        card = card.child(
            crate::text_fields::single_line(search, TextStyle::new(12., 500.))
                .key("collection-search")
                .label("Search profile collections")
                .max_len(40)
                .w_full()
                .h(32.)
                .px(8.)
                .radius(8.)
                .fill(ca(p.base, 0.5))
                .color(c(TEXT))
                .placeholder("Search folders, tags or profile names...", c(MUTED))
                .on_edit_opt(|s: &mut State| {
                    Some(
                        s.experience
                            .collection_search
                            .get_or_insert_with(|| TextEdit::new("")),
                    )
                }),
        );
        let folder_idx = (x.setting("collection_folder_idx") as usize) % COLLECTION_FOLDERS.len();
        let folder = COLLECTION_FOLDERS[folder_idx];
        card = card.child(
            crate::experience::chip(
                p,
                format!(
                    "Folder filter: {}",
                    if folder.is_empty() { "All" } else { folder }
                ),
            )
            .key("collection-folder-filter")
            .on_press(|s: &mut State| {
                let next = (s.experience.setting("collection_folder_idx") + 1)
                    % COLLECTION_FOLDERS.len() as u64;
                s.experience
                    .set("collection_folder_idx", json!(next), s.live_launch);
            }),
        );
        let items = collection_items(x, &snap, &query, folder);
        if items.is_empty() {
            card = card.child(line("No saved profiles match this search/folder."));
        }
        let order = profile_order(x);
        for item in items {
            let slot = item.slot;
            let pos = order.iter().position(|s| *s == slot).unwrap_or(0);
            let drag_key = format!("collection-drag-{slot}");
            card = card.child(
                row()
                    .gap(5.)
                    .center_y()
                    .flex_wrap()
                    .child(
                        label(format!("☰ {}", item.name), 11.5, 600., TEXT)
                            .w(120.)
                            .h(28.)
                            .key(&drag_key)
                            .on_drag(move |s: &mut State, d: &mut rune::Drag, _: &mut rune::Tx| {
                                if d.phase == rune::Phase::Up && !d.cancelled() {
                                    let count = s.bridge.snapshot().profiles.len().max(1).min(4);
                                    let to = (pos as i32 + (d.dy / 36.).round() as i32)
                                        .clamp(0, count as i32 - 1)
                                        as usize;
                                    move_profile_order(&mut s.experience, pos, to, s.live_launch);
                                }
                            }),
                    )
                    .child(line(format!("{} · {}", item.temp_f, item.duration_s)))
                    .child(
                        crate::experience::chip(p, if item.pinned { "Pinned" } else { "Pin" })
                            .key(format!("collection-pin-{slot}"))
                            .on_press(move |s: &mut State| {
                                toggle_profile_pin(&mut s.experience, slot, s.live_launch)
                            }),
                    )
                    .child(
                        crate::experience::chip(
                            p,
                            format!(
                                "Folder: {}",
                                if item.folder.is_empty() {
                                    "None"
                                } else {
                                    &item.folder
                                }
                            ),
                        )
                        .key(format!("collection-folder-{slot}"))
                        .on_press(move |s: &mut State| {
                            cycle_profile_folder(&mut s.experience, slot, s.live_launch)
                        }),
                    )
                    .child(
                        crate::experience::chip(
                            p,
                            format!(
                                "Tag: {}",
                                if item.tag.is_empty() {
                                    "None"
                                } else {
                                    &item.tag
                                }
                            ),
                        )
                        .key(format!("collection-tag-{slot}"))
                        .on_press(move |s: &mut State| {
                            cycle_profile_tag(&mut s.experience, slot, s.live_launch)
                        }),
                    ),
            );
        }

        card = card.child(head(p, "THEME STUDIO 2.0", "flow-theme-studio"));
        card = card.child(row().gap(6.).flex_wrap()
        .child(crate::experience::choice(p, x, "gradient", "Live glass gradient", &["Theme", "Dusk", "Glacier", "Citrus"]))
        .child(crate::experience::choice(p, x, "density", "Glass depth", &["Theme", "Clear", "Soft", "Deep"]))
        .child(crate::experience::choice(p, x, "ambient", "Particles", &["Off", "On"]))
        .child(crate::experience::choice(p, x, "type_size", "Typography", &["Standard", "Compact", "Large"]))
        .child(crate::experience::choice(p, x, "adaptive", "HUD style", &["Standard", "Adaptive"]))
        .child(crate::experience::chip(p, "Save studio preset").key("theme-save-preset").on_press(|s:&mut State|{
            let x=&mut s.experience;let slot=format!("saved{}",x.setting("preset"));
            let value=json!({"theme":s.theme,"gradient":x.setting("gradient"),"density":x.setting("density"),"look":x.setting("look"),"ambient":x.setting("ambient"),"type_size":x.setting("type_size")});
            x.set(&slot,value,s.live_launch);
            s.experience.note="Studio preset saved locally.".into();
        }))
        .child(crate::experience::chip(p, "Export presets").key("theme-export").disabled(!s.live_launch).on_press(|s:&mut State|{
            let id=crate::THEMES[s.theme].id;
            let path=dewpoint_core::store::data_dir().join("theme-presets.json");
            let res=theme_presets_json(&s.experience,id).and_then(|raw|{if let Some(d)=path.parent(){std::fs::create_dir_all(d).map_err(|e|e.to_string())?;}std::fs::write(&path,raw).map_err(|e|e.to_string())});
            s.experience.note=match res{Ok(())=>format!("Theme presets exported locally to {}.",path.display()),Err(e)=>format!("Theme export failed: {e}")};
        }))
        .child(crate::experience::chip(p, "Import presets").key("theme-import").disabled(!s.live_launch).on_press(|s:&mut State|{
            let path=dewpoint_core::store::data_dir().join("theme-presets.json");
            let res=std::fs::read_to_string(&path).map_err(|e|e.to_string()).and_then(|raw|import_theme_presets(&mut s.experience,&raw,s.live_launch));
            match res{Ok(n)=>{s.experience.set("theme_preset",json!(0),s.live_launch);s.experience.note=format!("Imported {n} validated local theme preset(s).");},Err(e)=>s.experience.note=format!("Theme import failed: {e}")}
        }))
        .child(crate::experience::chip(p, "Apply imported preset").key("theme-apply").on_press(|s:&mut State|{
            let next=(s.experience.setting("theme_preset")+1).max(1);
            s.experience.set("theme_preset",json!(next),s.live_launch);
            match apply_theme_preset(&mut s.experience,s.live_launch){
                Some(id)=>{ if let Some(i)=crate::THEMES.iter().position(|t|t.id==id){s.select_theme(i);} s.experience.note=format!("Applied local theme preset ({id})."); }
                None=>s.experience.note="Import local theme presets first.".into(),
            }
        })));
    }
    if section == 3 {
        let tr = trends(x, &snap.sessions, now);
        card = card
            .child(head(p, "TRENDS & PERSONAL RECORDS", "flow-trends"))
            .child(line(tr.weekly))
            .child(line(tr.monthly))
            .child(line(tr.favorite))
            .child(line(tr.average_temp))
            .child(line(tr.average_duration))
            .child(line(tr.battery));
        for l in personal_record_lines(x, &snap.sessions, s.selected_session_detail.as_ref()) {
            card = card.child(line(l));
        }

        let list = challenges(&snap.sessions, now);
        card = card.child(head(
            p,
            "SEASONAL CHALLENGE PATHS · non-consumption",
            "flow-challenges",
        ));
        for c in &list {
            let claimed = s.experience.prefs["challenge_rewards"][c.name] == json!(true);
            card = card.child(
                row()
                    .gap(6.)
                    .center_y()
                    .child(
                        label(
                            format!(
                                "{} · {} · {}{}",
                                c.name,
                                c.goal,
                                c.progress,
                                if claimed {
                                    " · cosmetic earned"
                                } else if c.earned {
                                    " · ready to claim"
                                } else {
                                    ""
                                }
                            ),
                            11.5,
                            500.,
                            MUTED,
                        )
                        .grow(1.)
                        .wrap(),
                    )
                    .child(if claimed {
                        label("★", 12., 600., p.primary)
                    } else {
                        crate::experience::chip(p, "Claim")
                            .key(format!("challenge-{}", c.name.replace(' ', "-")))
                            .on_press(move |s: &mut State| {
                                let n = claim_challenges(
                                    &mut s.experience,
                                    &s.bridge.snapshot().sessions,
                                    chrono::Utc::now(),
                                    s.live_launch,
                                );
                                s.experience.note =
                                    format!("Claimed {n} cosmetic challenge reward(s).");
                            })
                    }),
            );
        }
    }
    if section == 2 {
        card = card.child(head(
            p,
            "PROFILE RECIPES · validated and inert until reviewed",
            "flow-recipes",
        ));

        card = card.child(
            row()
                .gap(6.)
                .flex_wrap()
                .child(
                    crate::experience::chip(p, "Export recipes")
                        .key("recipe-export")
                        .disabled(!s.live_launch)
                        .on_press(|s: &mut State| {
                            let snap = s.bridge.snapshot();
                            let path =
                                dewpoint_core::store::data_dir().join("recipe-transfer.json");
                            match export_recipes(&snap).and_then(|raw| {
                                if let Some(d) = path.parent() {
                                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                                }
                                std::fs::write(&path, raw).map_err(|e| e.to_string())
                            }) {
                                Ok(()) => {
                                    s.experience.note =
                                        format!("Recipes exported locally to {}.", path.display())
                                }
                                Err(e) => s.experience.note = format!("Recipe export failed: {e}"),
                            }
                        }),
                )
                .child(
                    crate::experience::chip(p, "Preview import")
                        .key("recipe-preview")
                        .disabled(!s.live_launch)
                        .on_press(move |s: &mut State| {
                            match std::fs::read_to_string(
                                dewpoint_core::store::data_dir().join("recipe-transfer.json"),
                            )
                            .map_err(|e| e.to_string())
                            .and_then(|raw| validate_recipe(&raw, &s.bridge.snapshot()))
                            {
                                Ok(v) => s.experience.pending_recipe = Some(v),
                                Err(e) => s.experience.note = format!("Recipe preview failed: {e}"),
                            }
                        }),
                ),
        );
        if let Some(v) = &x.pending_recipe {
            card = card.child(line(format!(
                "Recipe from {} · {} profiles · {} curves · {}",
                v.source,
                v.profiles,
                v.curves,
                if v.compatible {
                    "compatible; review before keeping"
                } else {
                    "not compatible with this device"
                }
            )));
            for note in &v.notes {
                card = card.child(line(format!("Note: {note}")));
            }
            let compatible = v.compatible;
            card = card.child(crate::experience::chip(p, "Keep reviewed recipe (inert)").key("recipe-apply").disabled(!compatible).on_press(|s:&mut State|{
            let Some(v)=s.experience.pending_recipe.take() else{return};
            if !v.compatible || !validate_recipe(&v.raw,&s.bridge.snapshot()).is_ok_and(|r|r.compatible) {s.experience.note="Recipe is not compatible; nothing applied.".into();return;}
            s.experience.prefs["recipe_library"]=json!({"schema":"dewpoint-recipes-v1","source":v.source,"raw":v.raw});
            s.experience.save(s.live_launch);
            s.experience.note="Recipe reviewed and kept inert in the local recipe library; no device profile was written automatically.".into();
        }));
        }
    }
    if section == 4 {
        card = card.child(head(p, "DEVICE CARE", "flow-device-care"));
        for l in chamber_guidance(&snap, x) {
            card = card.child(line(l));
        }
        let checklist = chamber_checklist(x);
        let mut checks = row().gap(5.).flex_wrap();
        for (i, name) in ["ISO wipe", "Swab chamber", "Dry fully"].iter().enumerate() {
            checks = checks.child(
                crate::experience::chip(
                    p,
                    format!("{}{name}", if checklist[i] { "✓ " } else { "○ " }),
                )
                .key(format!("chamber-step-{i}"))
                .on_press(move |s: &mut State| {
                    toggle_chamber_checklist(&mut s.experience, i, s.live_launch);
                }),
            );
        }
        card = card.child(checks).child(
            crate::experience::chip(p, "Confirm maintenance (owner)")
                .key("chamber-confirm")
                .on_press(|s: &mut State| {
                    let snap = s.bridge.snapshot();
                    s.experience.note =
                        match confirm_maintenance(&mut s.experience, &snap, s.live_launch) {
                            Ok(m) => m,
                            Err(e) => format!("Maintenance not confirmed: {e}"),
                        };
                }),
        );
        for l in battery_lab(x, &snap) {
            card = card.child(line(l));
        }
        for l in thermal_insights(&snap, x) {
            card = card.child(line(l));
        }

        let report = connection_doctor(&snap, x).join("\n");
        card = card.child(head(p, "CONNECTION DOCTOR", "flow-connection-doctor"));
        for l in connection_doctor(&snap, x) {
            card = card.child(line(l));
        }
        let report_copy = report.clone();
        card = card.child(
            crate::experience::chip(p, "Copy local report")
                .key("connection-copy")
                .on_press(move |_: &mut State, tx: &mut rune::Tx| {
                    tx.copy_then(report_copy.clone(), |state: &mut State, result, _| {
                        state.experience.note = match result {
                            Ok(()) => "Report copied.".into(),
                            Err(e) => format!("Could not copy: {e}"),
                        }
                    });
                }),
        );

        let filter_idx = x.setting("timeline_filter") % 6;
        card = card
            .child(head(p, "DEVICE TIMELINE 2.0", "flow-timeline"))
            .child(crate::experience::choice(
                p,
                x,
                "timeline_filter",
                "Timeline filter",
                &TIMELINE_FILTERS,
            ));
        for l in device_events(x, &snap, TIMELINE_FILTERS[filter_idx as usize]) {
            card = card.child(line(l));
        }

        card = card.child(head(p, "MULTI-DEVICE WORKSPACE", "flow-workspace"));
        for l in workspace_lines(&snap.sessions) {
            card = card.child(line(l));
        }
        if let Some(d) = snap.device.as_ref().filter(|d| !d.is_demo) {
            let label_text = format!("{:?} · {}", d.family, d.name);
            card = card.child(
                crate::experience::chip(p, "Filter History to this device")
                    .key("workspace-filter")
                    .on_press(move |s: &mut State| {
                        s.experience.set(
                            "history_device",
                            json!(label_text.clone()),
                            s.live_launch,
                        );
                        s.selected_session = None;
                        s.selected_session_detail = None;
                        s.page(4);
                    }),
            );
        }
    }
    if section == 0 {
        card = card.child(head(p, "VOICE PROFILES PER DEVICE", "flow-voice-profiles"));
        let voice_prefs = s.service_ui.status.as_ref().map(|h| h.voice_prefs.clone());
        for l in voice_profile_lines(x, &snap, voice_prefs.as_ref()) {
            card = card.child(line(l));
        }
    }
    if section == 5 {
        card = card.child(head(p, "ROUTINES", "flow-routines"))
        .child(row().gap(6.).flex_wrap()
            .child(crate::experience::chip(p, format!("Open History on launch · {}", if x.setting("routine_history_launch")==1{"On"}else{"Off"})).key("routine-history").on_press(|s:&mut State|{let v=if s.experience.setting("routine_history_launch")==1{0}else{1};s.experience.set("routine_history_launch",json!(v),s.live_launch)}))
            .child(crate::experience::chip(p, format!("Mini-player while heating · {}", if x.setting("routine_mini_heating")==1{"On"}else{"Off"})).key("routine-mini").on_press(|s:&mut State|{let v=if s.experience.setting("routine_mini_heating")==1{0}else{1};s.experience.set("routine_mini_heating",json!(v),s.live_launch)}))
            .child(line("Routines only change local pages or display size; they can never start, schedule or change heating.")));

        card = card.child(head(p, "BACKUP & RESTORE", "flow-backup"));
        card = backups::panel(card, p, s);

        card = card.child(head(
            p,
            "DIAGNOSTIC SNAPSHOT · private local file",
            "flow-diagnostics",
        ));
        card = card.child(
            row()
                .gap(6.)
                .flex_wrap()
                .child(
                    crate::experience::chip(p, "Preview diagnostic")
                        .key("diagnostic-preview")
                        .on_press(|s: &mut State| {
                            let snap = s.bridge.snapshot();
                            let text =
                                diagnostic_snapshot(crate::BUILD_VERSION, &snap, &s.experience);
                            s.experience.diagnostic_preview = Some(text);
                        }),
                )
                .child(
                    crate::experience::chip(p, "Save diagnostic")
                        .key("diagnostic-save")
                        .disabled(!s.live_launch || x.diagnostic_preview.is_none())
                        .on_press(|s: &mut State| {
                            let Some(text) = s.experience.diagnostic_preview.as_ref() else {
                                return;
                            };
                            let dir = dewpoint_core::store::data_dir().join("diagnostics");
                            let path = dir.join(format!(
                                "dewpoint-diagnostic-{}.json",
                                chrono::Local::now().format("%Y%m%d-%H%M%S")
                            ));
                            let res = std::fs::create_dir_all(&dir)
                                .map_err(|e| e.to_string())
                                .and_then(|_| {
                                    std::fs::write(&path, &text).map_err(|e| e.to_string())
                                });
                            s.experience.note = match res {
                                Ok(()) => {
                                    format!("Private diagnostic saved to {}.", path.display())
                                }
                                Err(e) => format!("Diagnostic save failed: {e}"),
                            };
                        }),
                ),
        );
        if let Some(v) = &x.diagnostic_preview {
            card = card.child(line(format!("Preview ({} characters; excludes recordings, transcripts, journal notes, API tokens, signing keys and device serial):", v.len())));
            card = card.child(line(v.as_str()));
        }

        card = card.child(head(p, "UPDATE DELIVERY 2.0", "flow-updates"));
        if let Some(updater) = &s.updater {
            let label = updater.history_label();
            card = card.child(line(format!("Current stage: {label}")));
            if let Some(reason) = updater.blocked_reason() {
                card = card.child(line(format!("Updates blocked: {reason}")));
            }
            for step in update_steps(&label) {
                card = card.child(line(step));
            }
            card = card.child(line("Signed manifest and checksum verification stay required. The updater retries safely without touching local data; previous update stages remain in local history."));
        } else {
            card = card.child(line("Updater is not active in this mode."));
        }
        card = card.child(
            crate::experience::chip(p, "Check again safely")
                .key("update-check-again")
                .on_press(|s: &mut State| s.request_update_check()),
        );
        let history = x.profile()["update_history"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for ev in history.iter().take(8).filter_map(Value::as_str) {
            card = card.child(line(ev.to_owned()));
        }
    }
    card
}

pub fn poll(s: &mut State, tx: &mut rune::Tx) -> bool {
    let snap = s.bridge.snapshot();
    let now = Instant::now();
    let live = s.live_launch;
    let mut changed = live && backups::poll(&mut s.experience, tx, now);
    if let Some(updater) = &s.updater {
        let label = updater.history_label();
        let x = &mut s.experience;
        let label = if label.starts_with("Downloading") {
            "Downloading".to_owned()
        } else {
            label
        };
        let mut history = x.profile()["update_history"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let last = history.first().and_then(|v| v.as_str()).unwrap_or("");
        if last != label {
            history.insert(0, json!(label));
            history.truncate(20);
            x.prefs[&x.key]["update_history"] = json!(history);
            x.save(live);
            changed = true;
        }
    }
    if let Some(record) = snap.last_result.as_ref() {
        record_personal_best(&mut s.experience, record, live);
    }
    remember_conversation(&mut s.experience, s.selected_session.as_deref(), &snap, now);
    if live && !s.experience.routine_launch_done {
        s.experience.routine_launch_done = true;
        if s.experience.setting("routine_history_launch") == 1 {
            s.page(4);
            changed = true;
        }
    }
    let mini = s.experience.setting("routine_mini_heating") == 1
        && snap.connection.status == ConnStatus::Connected
        && snap.live.updated_ms > 0
        && snap.live.heating
        && !snap.live.stale;
    changed |= mini != s.experience.routine_mini_set;
    s.experience.routine_mini_set = mini;
    let voice_prefs = s.service_ui.status.as_ref().map(|h| h.voice_prefs.clone());
    if let Some(mut prefs) = voice_prefs {
        let key = s.experience.key.clone();
        if s.experience.voice_profile_key.as_deref() != Some(key.as_str()) {
            let saved = s.experience.prefs[&key]["voice_profile"]["vocabulary"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>());
            match saved {
                Some(saved) if saved != prefs.vocabulary => {
                    prefs.vocabulary = saved;
                    s.request_live_service(crate::live_service_host_candidate::HostRequest::VoicePrefs(prefs));
                    changed = true;
                }
                None => {
                    s.experience.prefs[&key]["voice_profile"]["vocabulary"] = json!(prefs.vocabulary);
                    s.experience.save(live);
                }
                _ => {}
            }
            s.experience.voice_profile_key = Some(key);
        }
    }
    let enabled = s.experience.setting("coach") == 1;
    let pace = coach_pace(&s.experience);
    let playful = s.experience.setting("coach_style") == 1;
    let voice_status = s.service_ui.status.as_ref().and_then(|v| v.voice_status.as_ref());
    let muted = s.experience.ptt
        || s.error_popup.is_some()
        || (live && crate::physical_control_render::now_ms().abs_diff(snap.live.updated_ms) > 2000)
        || voice_status.is_some_and(|st| st.state == dewpoint_voice::VoiceState::Muted);
    let another_caption = dewpoint_rune_preview::speaking()
        || voice_status.is_some_and(|st| st.partial_phrase.as_deref().is_some_and(|v| !v.trim().is_empty()))
        || s.hud_subtitle
            .current(now)
            .is_some_and(|h| h.kind != crate::hud_native::HudSubtitleKind::Coach);
    #[cfg(windows)]
    let audio_ready = coach_can_speak(s);
    if !enabled || muted || another_caption || snap.live.stale || snap.connection.status != ConnStatus::Connected {
        changed |= s.hud_subtitle.clear_coach();
    }
    let mut cue_out: Option<(String, String)> = None;
    if live && crate::physical_control_render::now_ms().abs_diff(snap.live.updated_ms) > 2000 {
        s.experience.coach.interrupt();
        return changed;
    }
    if live
        && s.experience.coach.sample == Some(snap.live.updated_ms)
        && enabled
        && !snap.live.stale
        && snap.connection.status == ConnStatus::Connected
    {
        return changed;
    }
    let pulse = {
        let x = &mut s.experience;
        if let Some(cue) =
            x.coach
                .observe(&snap, now, enabled, pace, muted, another_caption, playful)
        {
            let reply = cue.text;
            x.last_coach = Some((reply.clone(), now));
            cue_out = Some((reply.clone(), reply));
        }
        x.coach.pulse(now)
    };
    if let Some((text, reply)) = cue_out {
        s.hud_subtitle.set_coach(text, now);
        #[cfg(windows)]
        if live && enabled && !muted && audio_ready && s.experience.setting("voice") != 0 {
            dewpoint_rune_preview::local_tts::speak_once_for(s.experience.tts_provider(true),reply,s.experience.tts_speaker(true));
        }
        changed = true;
    } else if enabled && live && !muted && (snap.live.heating || snap.session.active || pulse) {
        tx.wake_after(Duration::from_millis(120));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::fields::{ChamberType, Family, OpState};
    use dewpoint_core::scoring::TracePoint;
    use dewpoint_core::snapshot::{ConnStatus, DeviceInfo};

    fn device_snapshot() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.device = Some(DeviceInfo {
            name: "Peak Pro".into(),
            serial: "SERIAL-SECRET-123".into(),
            family: Family::Peak,
            chamber: ChamberType::Xl,
            fw: "fw-1".into(),
            dabs_total: 50,
            odom_cycles: 12,
            is_demo: false,
            ..Default::default()
        });
        s.active_slot = Some(1);
        s.sessions
            .push(SessionSummary::from(&record("sess-1", "Balanced", 90.)));
        s.live.updated_ms = 1000;
        s.live.state = OpState::Active;
        s.live.heating = true;
        s.live.temp_f = 480.0;
        s.live.target_f = 505.0;
        s.live.session_target_f = 505.0;
        s.live.elapsed_s = 10.0;
        s.live.planned_s = 45.0;
        s.live.session_target_f = 505.0;
        s.session.active = true;
        s
    }
    fn record(id: &str, title: &str, total: f64) -> SessionRecord {
        let mut r = SessionRecord::new(
            id,
            (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339(),
            (chrono::Utc::now() - chrono::Duration::minutes(1)).to_rfc3339(),
        );
        r.device_name = "Peak Pro".into();
        r.profile_name = title.into();
        r.target_temp_f = 505.0;
        r.planned_duration_s = 45.0;
        for i in 0..=45 {
            r.trace.push(TracePoint {
                t: i as f64,
                target_f: 505.0,
                actual_f: 480.0 + i as f64 * 0.5,
            });
        }
        r.heater_power = vec![Some(0.8), Some(0.7)];
        // These regression fixtures exercise historical score/achievement views.
        // Real newly finalized records remain measured v3, without points.
        r.score = Some(dewpoint_core::scoring::score_session(&r.trace, r.planned_duration_s, r.kind));
        if let Some(score) = &mut r.score {
            score.total = total;
        }
        r
    }
    fn pref(x: &mut crate::experience::Experience, key: &str, v: Value) {
        x.set(key, v, false);
    }

    #[test]
    fn coach_status_distinguishes_enabled_from_paused_and_ready() {
        use dewpoint_voice::VoiceState;
        let mut snap = device_snapshot();
        let status = |snap: &Snapshot, enabled, live, voice, ptt, popup, stale, other| {
            coach_status_message(snap, enabled, live, ptt, popup, stale, voice, other)
        };
        assert!(status(&snap, false, true, None, false, false, false, false).starts_with("Off"));
        assert!(status(&snap, true, false, None, false, false, false, false).starts_with("Preview"));
        assert!(status(&snap, true, true, None, false, false, false, false).contains("watching"));
        assert!(status(&snap, true, true, Some(VoiceState::Listening), false, false, false, false).contains("watching"));
        assert!(status(&snap, true, true, Some(VoiceState::Muted), false, false, false, false).contains("muted"));
        assert!(coach_audio_ready(true, false, false));
        for (off, present, busy) in [(false,false,false), (true,true,false), (true,false,true), (false,true,true)] {
            assert!(!coach_audio_ready(off,present,busy));
        }
        assert!(status(&snap, true, true, None, true, false, false, false).contains("push-to-talk"));
        assert!(status(&snap, true, true, None, false, true, false, false).contains("error"));
        assert!(status(&snap, true, true, None, false, false, true, false).contains("current device readings"));
        assert!(status(&snap, true, true, None, false, false, false, true).contains("another reply"));
        snap.live.heating = false;
        snap.live.state = OpState::Idle;
        assert!(status(&snap, true, true, None, false, false, false, false).contains("waiting for heating"));
        snap.device.as_mut().unwrap().chamber = ChamberType::Unknown;
        assert!(status(&snap, true, true, None, false, false, false, false).contains("recognized chamber"));
        snap.connection.status = ConnStatus::Disconnected;
        assert!(status(&snap, true, true, None, false, false, false, false).contains("connected device"));
    }

    #[test]
    fn coach_cues_use_only_fresh_state_and_keep_priority_transitions_timely() {
        let t = Instant::now();
        let mut c = Coach::default();
        let mut s = device_snapshot();
        assert!(c.observe(&s,t,false,50,false,false,false).is_none());
        assert_eq!(c.observe(&s,t,true,50,false,false,false).unwrap().kind,"warming");
        s.live.temp_f=505.;
        s.live.updated_ms+=1000;
        assert_eq!(c.observe(&s,t+Duration::from_secs(1),true,50,false,false,false).unwrap().kind,"ready");
        assert!(c.observe(&s,t+Duration::from_secs(1),true,50,false,false,false).is_none(),"duplicate sample");
        for i in 2..16 {
            s.live.updated_ms += 1000;
            assert!(c.observe(&s,t+Duration::from_secs(i),true,50,false,false,false).is_none(), "routine status too soon");
        }
        s.live.updated_ms+=1000;
        assert_eq!(c.observe(&s,t+Duration::from_secs(16),true,50,false,false,false).unwrap().kind,"status");
        s.live.heating=false; s.live.state=OpState::Idle; s.session.active=false; s.live.updated_ms+=1000;
        assert_eq!(c.observe(&s,t+Duration::from_secs(17),true,50,false,false,false).unwrap().kind,"finish","finish is immediate even after routine status");
        assert_eq!(c.learned_ms,None,"cannot learn a run observed only after it began");
        s.live.updated_ms+=1000;
        assert!(c.observe(&s,t+Duration::from_secs(18),true,50,false,false,false).is_none());
        s.live.stale=true;
        assert!(c.observe(&s,t+Duration::from_secs(19),true,50,false,false,false).is_none());
        assert!(!c.heating&&!c.baseline);
    }

    #[test]
    fn coach_learns_spacing_only_from_uninterrupted_observed_run() {
        let t = Instant::now();
        let mut c = Coach::default();
        let mut s = device_snapshot();
        s.live.heating = false;
        s.live.state = OpState::Idle;
        s.session.active = false;
        assert!(c.observe(&s,t,true,50,false,false,false).is_none());
        s.live.heating = true;
        s.live.state = OpState::Active;
        s.session.active = true;
        s.live.temp_f = 505.;
        for i in 1..=73 {
            s.live.updated_ms += 1000;
            if i == 73 {
                s.live.heating = false; s.live.state=OpState::Idle; s.session.active=false;
            }
            let cue=c.observe(&s,t+Duration::from_secs(i),true,50,false,false,false);
            if i==1 {assert_eq!(cue.unwrap().kind,"ready");}
        }
        assert_eq!(c.learned_ms,Some(18_000));
        assert_eq!(c.spacing(0),Duration::from_secs(36));
        assert_eq!(c.spacing(50),Duration::from_secs(18));
        assert_eq!(c.spacing(100),Duration::from_secs(9));
        // A disconnected mid-run interval cannot change learned spacing.
        s.live.heating=true; s.live.state=OpState::Active; s.session.active=true;
        s.live.updated_ms+=1000;
        let _=c.observe(&s,t+Duration::from_secs(74),true,50,false,false,false);
        s.connection.status=ConnStatus::Disconnected;
        assert!(c.observe(&s,t+Duration::from_secs(75),true,50,false,false,false).is_none());
        s.connection.status=ConnStatus::Connected;
        s.live.heating=false; s.live.state=OpState::Idle; s.session.active=false; s.live.updated_ms+=1000;
        assert!(c.observe(&s,t+Duration::from_secs(76),true,50,false,false,false).is_none());
        assert_eq!(c.learned_ms,Some(18_000));
        s.device.as_mut().unwrap().serial="other".into();
        s.live.updated_ms+=1000;
        assert!(c.observe(&s,t+Duration::from_secs(77),true,50,false,false,false).is_none());
        assert_eq!(c.learned_ms,None);
        assert_eq!(c.spacing(50),Duration::from_secs(15));
    }

    #[test]
    fn muted_or_other_caption_drops_transitions_without_replay() {
        let t=Instant::now();
        let mut c=Coach::default();
        let mut s=device_snapshot();
        assert_eq!(c.observe(&s,t,true,50,false,false,false).unwrap().kind,"warming");
        s.live.temp_f=505.;
        s.live.updated_ms+=1000;
        assert!(c.observe(&s,t+Duration::from_secs(1),true,50,false,true,false).is_none());
        for i in 2..=9 {
            s.live.updated_ms+=1000;
            assert!(c.observe(&s,t+Duration::from_secs(i),true,50,false,false,false).is_none());
        }
        s.live.heating=false; s.live.state=OpState::Idle; s.session.active=false; s.live.updated_ms+=1000;
        assert!(c.observe(&s,t+Duration::from_secs(10),true,50,true,false,false).is_none());
        s.live.updated_ms+=1000;
        assert!(c.observe(&s,t+Duration::from_secs(11),true,50,false,false,false).is_none());
    }

    #[test]
    fn coach_pace_slider_is_local_and_cancel_restores_value() {
        let snap=device_snapshot();
        let state=crate::State::from_preview_snapshot(snap.clone());
        let mut rt=rune::Runtime::new(state, |s:&State,_| coach_pace_slider(crate::palette::THEMES[0],&s.experience), (480.,180.),rune::Env::new(true,1.));
        rt.frame(0.);
        assert_eq!(coach_pace(&rt.state.experience),50);
        rt.click("coach-pace-plus");
        assert_eq!(coach_pace(&rt.state.experience),60);
        let rect=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("coach-pace-slider")).unwrap().rect;
        rt.pointer_down(rect[0]+rect[2]*0.2,rect[1]+rect[3]*0.5);
        rt.pointer_move(rect[0]+rect[2]*0.1,rect[1]+rect[3]*0.5);
        rt.frame(0.1);
        assert!(coach_pace(&rt.state.experience)<30);
        rt.cancel_pointer();rt.frame(0.1);
        assert_eq!(coach_pace(&rt.state.experience),60);
        rt.pointer_down(rect[0]+rect[2]*0.85,rect[1]+rect[3]*0.5);
        rt.pointer_up(rect[0]+rect[2]*0.85,rect[1]+rect[3]*0.5);
        rt.frame(0.1);
        assert!((83..=87).contains(&coach_pace(&rt.state.experience)));
        assert_eq!(rt.state.bridge.pending_count(),0);
        assert_eq!(*rt.state.bridge.snapshot(),snap);
    }

    #[test]
    fn quick_corrections_show_bounded_profile_and_one_time_overrides() {
        let mut s = device_snapshot();
        s.active_slot = Some(0);
        s.profiles[0].name = "Balanced".into();
        let cool = quick_correction("cooler", &s).unwrap();
        assert!(
            cool.message.contains("One-time session override")
                && cool.message.contains("not saved to the profile")
        );
        assert!(cool.message.contains("Preview only") && cool.message.contains("nothing was sent"));
        let mut idle = s.clone();
        idle.live.heating = false;
        idle.live.state = OpState::Idle;
        idle.session.active = false;
        let longer = quick_correction("shorter", &idle).unwrap();
        assert!(longer.kind.contains("Profile edit preview"));
        assert!(longer.message.contains("Profile edit preview"));
        let profile = quick_correction("use the second profile", &s).unwrap();
        assert!(
            profile.kind.contains("Profile selection")
                && profile.message.contains("never starts heating")
        );
        assert!(profile.after.contains("slot 2"));
        s.profiles[0].temp_f = 590.0;
        s.live.session_target_f = 590.0;
        let bound = quick_correction("hotter", &s).unwrap();
        assert_eq!(bound.after, "590 F");
        assert!(bound.message.contains("bounded"));
        assert!(quick_correction("unrelated sentence", &s).is_err());
    }

    #[test]
    fn forecast_uses_estimate_labels_and_saved_evidence() {
        let mut s = device_snapshot();
        s.active_slot = Some(1);
        let mut x = crate::experience::Experience::default();
        let lines = forecast_lines(&s, &x);
        assert!(lines[0].contains("Forecast (estimate)") && lines[0].contains("Balanced"));
        assert!(
            lines[1].contains("Likely duration")
                && lines[1].contains("battery use")
                && lines[1].contains("estimate")
        );
        x.prefs["personal_records"]["fastest_heat_s"] = json!(12.0);
        let f = forecast(&s, &x);
        assert!(f.heat_up_s > 0. && f.battery_use_pct > 0. && f.evidence >= 1);
    }

    #[test]
    fn journal_fields_are_local_bounded_and_cycle_cleanly() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        let e = JournalEntry {
            note: "  calm\nflavor ".into(),
            tags: vec!["flavor".into(), " my tag ".into(), "\n".into()],
            mood: "Calm".into(),
            effects: "Smooth".into(),
            label: "  Gelato #41 ".into(),
        };
        save_journal_entry(&mut x, "s1".into(), e, false);
        assert!(x.prefs["journal"]["s1"].get("note").is_some());
        let got = journal_entry(&x, "s1");
        assert_eq!(got.note, "calmflavor");
        assert_eq!(got.tags, vec!["flavor","my tag"]);
        assert_eq!(got.label, "Gelato #41");
        assert_eq!(got.mood, "Calm");
        cycle_journal_field(&mut x, "s1".into(), "mood", false);
        assert_eq!(journal_entry(&x, "s1").mood, "Happy");
        cycle_journal_field(&mut x, "s1".into(), "effects", false);
        assert_eq!(journal_entry(&x, "s1").effects, "Flavorful");
    }

    #[test]
    fn taste_guide_reports_golden_range_and_evidence() {
        let mut x = crate::experience::Experience::default();
        x.prefs["journal"]["r0"]["note"] = json!("tasty");
        for id in ["r0", "r1"] {
            x.prefs["ratings"][id]["Overall"] = json!(5);
        }
        let mut rows = Vec::new();
        for (i, score) in [(0, 92.0), (1, 88.0), (2, 70.0)] {
            let mut r = record(
                &format!("r{i}"),
                if i < 2 { "Gelato" } else { "Hot" },
                score,
            );
            r.target_temp_f = if i < 2 { 505.0 } else { 560.0 };
            rows.push(SessionSummary::from(&r));
        }
        let now = chrono::Utc::now();
        let lines = taste_guide(&rows, &x, now);
        assert!(
            lines[0].contains("Golden range: 500-524 F")
                && lines[0].contains("across 2 sessions")
                && lines[0].contains("trace samples")
        );
        assert!(lines[1].contains("journal note") && lines[1].contains("Explainable"));
        assert!(taste_guide(&[], &x, now)[0].contains("rate at least two"));
    }

    #[test]
    fn cloud_lab_cites_samples_peers_temperature_range_and_never_audio() {
        let r = record("a", "Gelato", 91.0);
        let mut peer = record("b", "Mint", 85.0);
        peer.profile_name = "Mint".into();
        let rows = vec![SessionSummary::from(&r), SessionSummary::from(&peer)];
        let lines = cloud_lab_lines(&r, &rows);
        let all = lines.join(" ");
        assert!(
            all.contains("1 comparable peers")
                && all.contains("trace samples")
                && all.contains("recorded range")
        );
        assert!(all.contains("thermal event estimate") && all.contains("Recorded temperature graph"));
        assert!(all.contains("Heater power average") && all.contains("never microphone audio"));
    }

    #[test]
    fn trends_and_personal_records_include_evidence_and_persist() {
        let r = record("a", "Gelato", 93.0);
        let rows = vec![SessionSummary::from(&r)];
        let now = chrono::Utc::now();
        let mut x = crate::experience::Experience::default();
        let tr = trends(&x, &rows, now);
        assert!(
            tr.weekly.contains("scored sessions")
                && tr.weekly.contains("trace samples")
                && tr.weekly.contains("F")
        );
        assert!(tr.monthly.contains("scored sessions"));
        assert!(tr.favorite.contains("Gelato"));
        record_personal_best(&mut x, &r, false);
        assert!(
            personal_record_lines(&x, &rows, Some(&r))
                .iter()
                .any(|l| l.contains("Fastest heat-up") && l.contains("saved record"))
        );
        let count = x.prefs["personal_records"]
            .as_object()
            .map(|m| m.len())
            .unwrap_or(0);
        record_personal_best(&mut x, &r, false);
        assert_eq!(
            x.prefs["personal_records"]
                .as_object()
                .map(|m| m.len())
                .unwrap_or(0),
            count,
            "same record is not reprocessed"
        );
    }

    #[test]
    fn profile_collections_search_pin_folder_tag_and_reorder() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        let s = device_snapshot();
        let items = collection_items(&x, &s, "", "");
        assert_eq!(items.len(), 4);
        toggle_profile_pin(&mut x, 2, false);
        cycle_profile_folder(&mut x, 2, false);
        cycle_profile_tag(&mut x, 2, false);
        let pinned = collection_items(&x, &s, "", "");
        assert_eq!(pinned[0].slot, 2);
        assert!(pinned[0].pinned && pinned[0].folder == "Daily" && pinned[0].tag == "favorite");
        assert_eq!(collection_items(&x, &s, "daily", "").len(), 1);
        assert!(collection_items(&x, &s, "Daily", "Daily").len() == 1);
        assert!(collection_items(&x, &s, "no-such-profile", "").is_empty());
        move_profile_order(&mut x, 0, 3, false);
        assert_eq!(profile_order(&x), vec![1, 2, 3, 0]);
    }

    #[test]
    fn theme_presets_validate_import_apply_and_export() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        let raw = theme_presets_json(&x, "aurora").unwrap();
        assert!(raw.contains("dewpoint-theme-v1"));
        let good = json!({"schema":"dewpoint-theme-v1","version":1,"presets":[{"name":"Mint","theme":"nord","gradient":1,"density":2,"atmosphere":170,"look":1,"ambient":1,"type_size":2}]});
        assert_eq!(
            import_theme_presets(&mut x, &good.to_string(), false).unwrap(),
            1
        );
        assert_eq!(apply_theme_preset(&mut x, false).as_deref(), Some("nord"));
        assert_eq!(x.setting("gradient"), 1);
        assert_eq!(x.setting("atmosphere"), 170);
        assert_eq!(x.setting("type_size"), 2);
        let exported: Value = serde_json::from_str(&theme_presets_json(&x, "nord").unwrap()).unwrap();
        assert_eq!(exported["presets"][0]["atmosphere"], json!(170));
        assert!(import_theme_presets(&mut x, "not json", false).is_err());
        let bad = json!({"schema":"dewpoint-theme-v1","version":1,"presets":[{"name":"Bad","theme":"unknown","gradient":9,"density":0}]});
        assert!(import_theme_presets(&mut x, &bad.to_string(), false).is_err());
    }

    #[test]
    fn share_cards_export_sizes_svg_png_preview_privacy_and_never_overwrite() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        let r = record("card-a", "Gelato @home", 92.5);
        x.prefs["journal"]["card-a"]["note"] = json!("private note");
        for size in [ShareSize::Square, ShareSize::Widescreen, ShareSize::Story] {
            let opts = ShareOptions {
                size,
                show_graph: true,
                show_tags: true,
                background: None,
            };
            let preview = share_preview(&r, &x, &opts);
            assert_eq!((preview.width, preview.height), size.dims());
            assert_eq!(preview.graph_samples, r.trace.len());
            assert!(
                preview
                    .warnings
                    .iter()
                    .any(|w| w.contains("private journal note"))
            );
            assert!(preview.warnings.iter().any(|w| w.contains("Personal text")));
            let svg = share_svg(&r, &opts, crate::THEMES[0]).unwrap();
            assert!(
                svg.contains("width=\"") && svg.contains("<animate") && svg.contains("<polyline")
            );
            assert!(svg.contains("Gelato"));
        }
        let opts = ShareOptions {
            size: ShareSize::Square,
            show_graph: true,
            show_tags: true,
            background: None,
        };
        let png = share_png(&r, &opts, crate::THEMES[0]).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 1080);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 1080);
        let dir = std::env::temp_dir().join(format!("dewpoint-card-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let bg = dir.join("bg.bmp");
        let bmp = vec![0u8; 54 + 8];
        std::fs::write(&bg, bmp).unwrap();
        let custom = ShareOptions {
            size: ShareSize::Square,
            show_graph: false,
            show_tags: false,
            background: Some(bg.clone()),
        };
        let svg = share_svg(&r, &custom, crate::THEMES[0]).unwrap();
        assert!(svg.contains("data:image/bmp;base64,"));
        assert!(
            share_png(&r, &custom, crate::THEMES[0]).is_err(),
            "zero-dimension BMP is rejected"
        );
        let path = dir.join("card.svg");
        assert!(
            save_share_card(&r, &opts, crate::THEMES[0], "svg", &path)
                .unwrap()
                .contains("Saved svg card")
        );
        assert!(
            save_share_card(&r, &opts, crate::THEMES[0], "svg", &path).is_err(),
            "never overwrite"
        );
        let wrong = dir.join("card.png");
        assert!(save_share_card(&r, &opts, crate::THEMES[0], "png", &wrong).is_ok());
        assert!(save_share_card(&r, &opts, crate::THEMES[0], "svg", &wrong).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let mute = ShareOptions {
            show_graph: false,
            show_tags: false,
            ..opts.clone()
        };
        let preview = share_preview(&r, &x, &mute);
        assert_eq!(preview.graph_samples, 0);
        assert!(preview.lines.iter().any(|l| l.contains("Graph: off")));
    }

    #[test]
    fn challenges_reward_technique_and_cosmetic_claims_only() {
        let mut rows = Vec::new();
        for i in 0..3 {
            let mut r = record(&format!("c{i}"), ["A", "B", "C"][i], 88.0);
            r.target_temp_f = [480.0, 510.0, 545.0][i];
            let mut sum = SessionSummary::from(&r);
            sum.stability_f = 3.0;
            sum.extraction_pct = 70.0;
            sum.grade = "A".into();
            rows.push(sum);
        }
        rows.push({
            let mut r = record("c9", "A", 80.0);
            r.target_temp_f = 510.0;
            let mut sum = SessionSummary::from(&r);
            sum.stability_f = 3.0;
            sum.extraction_pct = 70.0;
            sum.grade = "A".into();
            sum
        });
        let now = chrono::Utc::now();
        let list = challenges(&rows, now);
        assert_eq!(list.len(), 4);
        assert!(list.iter().all(|c| c.earned));
        assert!(
            list.iter()
                .all(|c| !c.goal.contains("hits") && !c.goal.contains("dabs"))
        );
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        assert_eq!(claim_challenges(&mut x, &rows, now, false), 4);
        assert_eq!(claim_challenges(&mut x, &rows, now, false), 0);
        assert_eq!(x.prefs["challenge_rewards"][CHALLENGES[0]], json!(true));
    }

    #[test]
    fn recipes_validate_device_chamber_firmware_and_curves_before_inert_apply() {
        let s = device_snapshot();
        let raw = export_recipes(&s).unwrap();
        let p = validate_recipe(&raw, &s).unwrap();
        assert!(p.compatible && p.profiles == 4);
        let mut other = s.clone();
        other.device.as_mut().unwrap().fw = "fw-2".into();
        let p2 = validate_recipe(&raw, &other).unwrap();
        assert!(!p2.compatible && p2.notes.iter().any(|n| n.contains("Firmware differs")));
        let mut invasion = serde_json::from_str::<Value>(&raw).unwrap();
        invasion["profiles"][0]["temp_f"] = json!(900.0);
        assert!(validate_recipe(&invasion.to_string(), &s).is_err());
        let mut badcurve = serde_json::from_str::<Value>(&raw).unwrap();
        badcurve["curves"] = json!([{"id":"x","name":"bad","keyframes":[]}]);
        assert!(validate_recipe(&badcurve.to_string(), &s).is_err());
        assert!(validate_recipe("bad", &s).is_err());
    }

    #[test]
    fn chamber_care_is_dated_per_device_owner_confirmed_and_checklist_gated() {
        let s = device_snapshot();
        let mut x = crate::experience::Experience::default();
        x.key = "device:SERIAL-SECRET-123".into();
        let lines = chamber_guidance(&s, &x);
        assert!(lines.iter().any(|l| l.contains("Mark an inspection")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("Chamber lifetime: 50 sessions"))
        );
        assert!(confirm_maintenance(&mut x, &s, false).is_err());
        for i in 0..3 {
            toggle_chamber_checklist(&mut x, i, false);
        }
        let msg = confirm_maintenance(&mut x, &s, false).unwrap();
        assert!(msg.contains("Maintenance confirmed") && msg.contains("50 sessions"));
        let log = x.profile()["service_log"].as_array().unwrap();
        assert_eq!(log.len(), 1);
        assert!(log[0]["at"].as_str().unwrap().contains("-"));
        assert_eq!(x.profile()["service"], json!(50));
        assert_eq!(chamber_checklist(&x), [false, false, false]);
        let lines = chamber_guidance(&s, &x);
        assert!(lines.iter().any(|l| l.contains("Next chamber inspection")));
    }

    #[test]
    fn battery_lab_labels_estimates_run_count_and_low_battery() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        let mut s = device_snapshot();
        s.live.battery_pct = 20.0;
        s.active_slot = Some(0);
        let empty = battery_lab(&x, &s).join(" ");
        assert!(empty.contains("estimate") && empty.contains("Low battery"));
        pref(&mut x, "battery_runs", json!([95.0, 100.0]));
        pref(
            &mut x,
            "device_events",
            json!(["12:00  Charging started", "12:30  Running on battery"]),
        );
        let lines = battery_lab(&x, &s).join(" ");
        assert!(lines.contains("Typical runtime at") && lines.contains("estimate from 2 runs"));
        assert!(
            lines.contains("Health trend") && lines.contains("Charge-rate history: 1 charging")
        );
    }

    #[test]
    fn thermal_insights_explain_blocks_and_keep_limits() {
        let mut s = device_snapshot();
        s.activity.push(dewpoint_core::snapshot::ActivityEntry {
            at: "10:00".into(),
            kind: "error".into(),
            message: "Start blocked: chamber fault".into(),
        });
        for i in 0..2 {
            let mut r = record(&format!("t{i}"), "Hot Profile", 70.0);
            r.target_temp_f = 570.0;
            let mut sum = SessionSummary::from(&r);
            sum.max_temp_f = 585.0;
            s.sessions.push(sum);
        }
        let x = crate::experience::Experience::default();
        let lines = thermal_insights(&s, &x).join(" ");
        assert!(lines.contains("Chamber reading or fit"));
        assert!(lines.contains("Recent heat history") && lines.contains("trace samples"));
        assert!(lines.contains("Hot Profile hit high-heat limits 2 times"));
        assert!(lines.contains("never relaxes safety cutoffs"));
    }

    #[test]
    fn connection_doctor_reports_observed_timings_drops_and_signal_only() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        pref(
            &mut x,
            "device_events",
            json!(["12:00  Connection lost", "12:01  Connected"]),
        );
        x.monitor.restore_history(&[
            "12:00:00  stale".into(),
            "12:00:15  240 ms read / 20 ms interval".into(),
        ]);
        let mut s = device_snapshot();
        s.scan.devices.push(dewpoint_core::ble::ScannedDevice {
            id: "d".into(),
            name: "Peak".into(),
            address: String::new(),
            rssi: Some(-82),
            is_puffco: true,
            hint: String::new(),
            model_label: None,
            services: Vec::new(),
        });
        s.connection.device_id = Some("d".into());
        let all = connection_doctor(&s, &x).join(" ");
        assert!(
            all.contains("Stale readings observed in 1")
                && all.contains("Slow GATT replies observed: max 240 ms")
        );
        assert!(all.contains("Dropped links observed: 1") && all.contains("-82 dBm (weak)"));
        assert!(all.contains("observed timing and link events only"));
        let y = crate::experience::Experience::default();
        assert!(connection_doctor(&Snapshot::default(), &y)[0].contains("No stale reads"));
    }

    #[test]
    fn device_timeline_filters_all_event_categories() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        pref(
            &mut x,
            "device_events",
            json!([
                "12:00  Heating started",
                "12:01  Charging started",
                "12:02  Connected",
                "12:03  Firmware check",
                "12:04  Error: chamber fault"
            ]),
        );
        pref(
            &mut x,
            "service_log",
            json!([{"at":"2026-12-01 10:00","dabs":10}]),
        );
        let mut s = device_snapshot();
        s.sessions
            .push(SessionSummary::from(&record("timeline-1", "Gelato", 90.0)));
        assert!(
            device_events(&x, &s, "Heating")
                .join(" ")
                .contains("Heating started")
        );
        assert!(
            device_events(&x, &s, "Charging")
                .join(" ")
                .contains("Charging started")
        );
        assert!(
            device_events(&x, &s, "Link")
                .join(" ")
                .contains("Connected")
        );
        assert!(
            device_events(&x, &s, "Care")
                .join(" ")
                .contains("maintenance confirmed")
        );
        assert!(
            device_events(&x, &s, "Firmware")
                .join(" ")
                .contains("Firmware check")
        );
        assert!(device_events(&x, &s, "All").join(" ").contains("Session"));
    }

    #[test]
    fn conversation_memory_expires_and_never_grants_heater_authority() {
        let t = Instant::now();
        let mut x = crate::experience::Experience::default();
        let mut s = device_snapshot();
        s.sessions
            .push(SessionSummary::from(&record("sess-1", "Gelato", 90.0)));
        remember_conversation(&mut x, Some("sess-1"), &s, t);
        assert!(
            conversation_hint(&x, t)
                .unwrap()
                .contains("no heater authority")
        );
        remember_conversation(&mut x, Some("sess-1"), &s, t + Duration::from_secs(1));
        let r =
            resolve_followup(&x, t + Duration::from_secs(1), "tell me about that session").unwrap();
        assert!(r.contains("Context only; no heater authority"));
        assert!(conversation_hint(&x, t + CONVERSATION_WINDOW + Duration::from_secs(2)).is_none());
        assert!(
            resolve_followup(
                &x,
                t + CONVERSATION_WINDOW + Duration::from_secs(2),
                "that session"
            )
            .unwrap_err()
            .contains("expired")
        );
        assert!(
            resolve_followup(&x, t, "that profile").is_err(),
            "wrong context kind"
        );
    }

    #[test]
    fn voice_profiles_are_separate_per_device_and_family() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        pref(&mut x, "voice", json!(2));
        pref(&mut x, "humor", json!(1));
        pref(&mut x, "length", json!(1));
        pref(&mut x, "speaker", json!(3));
        let mut prefs = dewpoint_voice::VoicePrefs::default();
        let peak = device_snapshot();
        let a = device_voice_profile(&x, &peak, Some(&prefs));
        assert_eq!(a.voice, "Friendly");
        assert_eq!(a.humor, "On");
        assert_eq!(a.length, "Short");
        assert_eq!(a.speaker, "3");
        x.key = "device:B".into();
        let b = device_voice_profile(&x, &peak, Some(&prefs));
        assert_eq!(b.voice, "Off", "other device keeps its own preferences");
        assert_eq!(b.humor, "Off");
        let mut carta = device_snapshot();
        carta.device = None;
        carta.carta = Some(dewpoint_core::snapshot::CartaPreviewInfo {
            name: "CARTA".into(),
            model_hint: None,
            connected: true,
            stale: false,
            sample: None,
        });
        let c = device_voice_profile(&x, &carta, Some(&prefs));
        assert_eq!(c.family, "CARTA");
        prefs.set_family_wake(true, "carta");
        assert_eq!(device_voice_profile(&x, &carta, Some(&prefs)).wake, "carta");
        assert_eq!(device_voice_profile(&x, &peak, Some(&prefs)).wake, "puffco");
        assert!(
            voice_profile_lines(&x, &carta, Some(&prefs))
                .join(" ")
                .contains("CARTA")
        );
    }

    #[test]
    fn accessibility_palette_scale_cap_and_caption_space() {
        let mut x = crate::experience::Experience::default();
        let base = crate::THEMES[0];
        x.set("a11y_contrast", json!(1), false);
        let hc = palette(base, &x, &Snapshot::default());
        assert!(hc.base <= base.base && hc.primary >= base.primary);
        x.set("a11y_large", json!(1), false);
        assert_eq!(cap_limit(Some(&x)), 34);
        assert_eq!(cap_limit(None), 21);
        let sub = crate::hud_native::HudSubtitle {
            kind: crate::hud_native::HudSubtitleKind::Coach,
            text: "Draw slowly".into(),
            partial: false,
        };
        assert!(
            crate::hud_native::subtitle_space_scaled(470., &sub, 1.2)
                > crate::hud_native::subtitle_space(470., &sub)
        );
    }

    #[test]
    fn workspace_compares_saved_history_per_device_without_mixing_live() {
        let mut a = record("a", "A", 90.0);
        a.device_name = "Peak A".into();
        let mut b = record("b", "B", 80.0);
        b.device_name = "Proxy B".into();
        let rows = vec![SessionSummary::from(&a), SessionSummary::from(&b)];
        let lines = workspace_lines(&rows).join(" ");
        assert!(
            lines.contains("Peak A") && lines.contains("Proxy B") && lines.contains("never mixed")
        );
        assert_eq!(filter_history_rows(&rows, "Peak · Peak A").len(), 1);
        assert_eq!(filter_history_rows(&rows, "").len(), 2);
    }

    #[test]
    fn update_steps_and_backup_restore_validate_and_never_overwrite() {
        let steps = update_steps("Downloading and verifying");
        assert!(
            steps.iter().any(|s| s.contains("Download"))
                && steps.iter().any(|s| s.contains("signature"))
        );
        assert_eq!(steps.len(), 5);
        let dir = std::env::temp_dir().join(format!("dewpoint-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("store.json"), r#"{"sessions":[]}"#).unwrap();
        std::fs::write(dir.join("experience.json"), r#"{"default":{"coach":1}}"#).unwrap();
        let raw = build_backup(&dir).unwrap();
        assert!(raw.contains("dewpoint-backup-v1") && raw.contains("store.json"));
        let out = dir.join("backup.json");
        assert_eq!(write_backup(&dir, &out).unwrap(), 2);
        assert!(write_backup(&dir, &out).is_err(), "never overwrite");
        let preview = preview_backup(&raw).unwrap();
        assert_eq!(preview.files, vec!["experience.json", "store.json"]);
        assert!(
            preview_backup(r#"{"schema":"dewpoint-backup-v1","version":2,"files":{}}"#).is_err()
        );
        assert!(
            preview_backup(r#"{"schema":"dewpoint-backup-v1","version":1,"files":{"../evil":{}}}"#)
                .is_err()
        );
        let restore = dir.join("restore");
        std::fs::create_dir_all(&restore).unwrap();
        queue_restore(&raw, &restore).unwrap();
        assert!(!restore.join("store.json").exists());
        apply_pending_restore(&restore).unwrap();
        assert!(restore.join("experience.json").exists());
        assert_eq!(
            std::fs::read_to_string(restore.join("store.json"))
                .unwrap()
                .replace(['\n', ' '], ""),
            "{\"sessions\":[]}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn routines_only_touch_local_display_and_pages() {
        let mut snap = device_snapshot();
        let mut state = crate::State::from_preview_snapshot(snap.clone());
        state.live_launch = true;
        state
            .experience
            .set("routine_history_launch", json!(1), false);
        state
            .experience
            .set("routine_mini_heating", json!(1), false);
        let before = (*state.bridge.snapshot()).clone();
        let mut rt =
            rune::Runtime::new(state, crate::view, (1180., 760.), rune::Env::new(true, 1.));
        rt.update(|s, tx| {
            crate::flow::poll(s, tx);
        });
        assert_eq!(rt.state.page, 4);
        assert_eq!(rt.state.experience.setting("mini"), 1);
        assert_eq!(
            *rt.state.bridge.snapshot(),
            before,
            "routine never sends a device control"
        );
        assert_eq!(rt.state.bridge.pending_count(), 0);
        snap.live.heating = false;
        let _ = snap;
    }

    #[test]
    fn diagnostic_snapshot_previews_without_secrets_serial_or_journal() {
        let mut x = crate::experience::Experience::default();
        x.key = "device:A".into();
        x.prefs["api_token"] = json!("sk-secret-value");
        x.prefs["journal"]["s"]["note"] = json!("my private note");
        let s = device_snapshot();
        let raw = diagnostic_snapshot("1.2.0", &s, &x);
        let v: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["version"], "1.2.0");
        assert!(!raw.contains("SERIAL-SECRET-123"));
        assert!(!raw.contains("sk-secret-value"));
        assert!(!raw.contains("my private note"));
        assert!(
            v["excludes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e.as_str() == Some("voice recordings"))
        );
        assert!(v["preferences"]["journal"].is_null());
    }

    #[test]
    fn coach_poll_sets_matching_caption_from_fresh_telemetry() {
        let mut snap = device_snapshot();
        snap.live.temp_f = 504.0;
        let mut state = crate::State::from_preview_snapshot(snap);
        state.experience.set("coach", json!(1), false);
        let mut rt =
            rune::Runtime::new(state, crate::view, (1180., 760.), rune::Env::new(true, 1.));
        rt.update(|s, tx| {
            crate::flow::poll(s, tx);
        });
        let (cue, _) = rt.state.experience.last_coach.clone().expect("coach cue");
        let line = rt
            .state
            .hud_subtitle
            .current(Instant::now())
            .expect("caption");
        assert_eq!(line.kind, crate::hud_native::HudSubtitleKind::Coach);
        assert_eq!(line.text, cue);
        assert_eq!(rt.state.experience.setting("coach"), 1);
    }
}
