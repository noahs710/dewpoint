// Toolkit-independent read-only projections of a single immutable engine Snapshot.
// Caller owns snapshot sampling and selected-record lookup. No storage/device access.
use dewpoint_core::{
    achievements::{AchievementView, Category, LevelInfo},
    scoring::{ScoreBreakdown, SessionKind, TracePoint},
    session::SessionRecord,
    snapshot::{SessionSummary, Snapshot, StatsView},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionFilter {
    #[default]
    All,
    Profile,
    Curve,
}
impl SessionFilter {
    fn accepts(self, kind: SessionKind) -> bool {
        matches!(self, Self::All)
            || matches!(
                (self, kind),
                (Self::Profile, SessionKind::Profile) | (Self::Curve, SessionKind::Curve)
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SessionCounts {
    pub all: usize,
    pub profiles: usize,
    pub curves: usize,
}
#[derive(Debug)]
pub struct HistoryRow<'a> {
    pub summary: &'a SessionSummary,
    pub selected: bool,
    pub date_label: String,
    pub duration_label: String,
}
/// Full score/details are present only if caller passes the corresponding fetched record
/// (or Snapshot::last_result matches the selected id). Never use Snapshot::trace here;
/// it belongs to live telemetry, not historical recordings.
#[derive(Debug)]
pub enum SelectedDetail<'a> {
    NoSelection,
    SummaryOnly(&'a SessionSummary),
    Complete {
        summary: &'a SessionSummary,
        record: &'a SessionRecord,
        #[allow(dead_code)]
        trace: &'a [TracePoint],
        score: Option<&'a ScoreBreakdown>,
    },
}
#[derive(Debug)]
pub struct HistoryView<'a> {
    pub stats: &'a StatsView,
    pub counts: SessionCounts,
    pub filter: SessionFilter,
    pub device_filter: Option<String>,
    pub rows: Vec<HistoryRow<'a>>,
    pub selected_id: Option<&'a str>,
    pub selected_explicitly: bool,
    pub detail: SelectedDetail<'a>,
    /// True means no records match the selected filter, not necessarily no history globally.
    pub empty: bool,
    pub truncated: bool,
}
pub const HISTORY_LIST_LIMIT: usize = 80;
pub(crate) fn history_device_label(session: &SessionSummary) -> String {
    format!("{:?} · {}", session.family, session.device_name)
}

#[cfg(test)]
pub fn history<'a>(
    snap: &'a Snapshot,
    filter: SessionFilter,
    requested_id: Option<&str>,
    fetched: Option<&'a SessionRecord>,
) -> HistoryView<'a> {
    history_for_device(snap, filter, requested_id, fetched, "")
}

pub(crate) fn history_for_device<'a>(
    snap: &'a Snapshot,
    filter: SessionFilter,
    requested_id: Option<&str>,
    fetched: Option<&'a SessionRecord>,
    saved_device: &str,
) -> HistoryView<'a> {
    // Resolve stale preferences to All, like the device picker. Apply the
    // active device before the display cap, counts and detail selection.
    let device_filter = (!saved_device.is_empty()
        && snap.sessions.iter().any(|s| history_device_label(s) == saved_device))
        .then(|| saved_device.to_owned());
    let device_sessions = snap.sessions.iter().filter(|s| {
        device_filter.as_deref().is_none_or(|device| history_device_label(s) == device)
    }).collect::<Vec<_>>();
    let counts = SessionCounts {
        all: device_sessions.len(),
        profiles: device_sessions.iter().filter(|s| s.kind == SessionKind::Profile).count(),
        curves: device_sessions.iter().filter(|s| s.kind == SessionKind::Curve).count(),
    };
    let matching = || device_sessions.iter().copied().filter(|s| filter.accepts(s.kind));
    let selected = requested_id
        .and_then(|id| matching().take(HISTORY_LIST_LIMIT).find(|s| s.id == id))
        .or_else(|| matching().next());
    let selected_id = selected.map(|s| s.id.as_str());
    let n = matching().count();
    let rows = matching()
        .take(HISTORY_LIST_LIMIT)
        .map(|s| HistoryRow {
            summary: s,
            selected: selected_id == Some(s.id.as_str()),
            date_label: date_label(&s.started_at),
            duration_label: duration_label(s.duration_s),
        })
        .collect();
    let detail = match selected {
        None => SelectedDetail::NoSelection,
        Some(s) => {
            let record = fetched
                .filter(|r| record_matches(s, r))
                .or_else(|| snap.last_result.as_ref().filter(|r| record_matches(s, r)));
            match record {
                None => SelectedDetail::SummaryOnly(s),
                Some(r) => SelectedDetail::Complete {
                    summary: s,
                    record: r,
                    trace: &r.trace,
                    score: r.score.as_ref(),
                },
            }
        }
    };
    HistoryView {
        stats: &snap.stats,
        counts,
        filter,
        device_filter,
        rows,
        selected_id,
        selected_explicitly: selected_id.is_some() && selected_id == requested_id,
        detail,
        empty: n == 0,
        truncated: n > HISTORY_LIST_LIMIT,
    }
}
// A job completing after filter change/deletion cannot replace the current selection.
// Reject stale/mismatched same-id metadata rather than showing another generation.
fn record_matches(s: &SessionSummary, r: &SessionRecord) -> bool {
    s.id == r.id && *s == SessionSummary::from(r)
}
pub fn kind_label(s: &SessionSummary) -> &'static str {
    if s.kind == SessionKind::Curve {
        "heat curve"
    } else if s.profile_slot.is_some() {
        "flash profile"
    } else {
        "profile"
    }
}
pub fn duration_label(s: f64) -> String {
    if !s.is_finite() || s < 0. {
        return "—".into();
    }
    let t = s.round() as u64;
    format!("{}:{:02}", t / 60, t % 60)
}
pub fn duration_long(s: f64) -> String {
    if !s.is_finite() || s < 0. {
        return "—".into();
    }
    let t = s as u64;
    if t >= 3600 {
        format!("{}h {:02}m", t / 3600, (t % 3600) / 60)
    } else {
        format!("{}m {:02}s", t / 60, t % 60)
    }
}
// Mirrors egui's RFC3339 calendar display without introducing another dependency.
// Handles canonical stored RFC3339 UTC or offset timestamps (keeps original offset,
// not ambient machine time); malformed and legacy values are truncated, as egui did.
pub fn date_label(ts: &str) -> String {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let b = ts.as_bytes();
    let parse = |a: usize, z: usize| {
        ts.get(a..z).and_then(|s| {
            if s.bytes().all(|x| x.is_ascii_digit()) {
                s.parse::<usize>().ok()
            } else {
                None
            }
        })
    };
    let timestamp = (|| {
        if b.len() < 20
            || b[4] != b'-'
            || b[7] != b'-'
            || !matches!(b[10], b'T' | b't' | b' ')
            || b[13] != b':'
            || b[16] != b':'
        {
            return None;
        }
        let y = parse(0, 4)?;
        let m = parse(5, 7)?;
        let d = parse(8, 10)?;
        let h = parse(11, 13)?;
        let mi = parse(14, 16)?;
        let sec = parse(17, 19)?;
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let days = [
            31,
            if leap { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        if !(1..=12).contains(&m)
            || !(1..=days[m - 1]).contains(&d)
            || h > 23
            || mi > 59
            || sec > 60
        {
            return None;
        }
        let mut pos = 19;
        if b[pos] == b'.' {
            pos += 1;
            let begin = pos;
            while pos < b.len() && b[pos].is_ascii_digit() {
                pos += 1;
            }
            if pos == begin {
                return None;
            }
        }
        let zone = ts.get(pos..)?;
        let valid_zone = matches!(zone, "Z" | "z")
            || (zone.len() == 6
                && matches!(zone.as_bytes()[0], b'+' | b'-')
                && zone.as_bytes()[3] == b':'
                && parse(pos + 1, pos + 3).is_some_and(|x| x < 24)
                && parse(pos + 4, pos + 6).is_some_and(|x| x < 60));
        if !valid_zone {
            return None;
        }
        Some(format!("{} {:02} • {:02}:{:02}", months[m - 1], d, h, mi))
    })();
    timestamp.unwrap_or_else(|| ts.chars().take(16).collect())
}

pub const ACH_CATEGORIES: [Category; 5] = [
    Category::Sessions,
    Category::Skill,
    Category::Curves,
    Category::Lighting,
    Category::Collector,
];
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AchievementFilter {
    #[default]
    All,
    Category(Category),
}
#[derive(Debug)]
pub struct AchievementCard<'a> {
    pub achievement: &'a AchievementView,
    pub fraction: Option<f64>,
    pub progress_label: String,
}
#[derive(Debug)]
pub struct AchievementGroup<'a> {
    // The original page suppresses grouped headings when a category is selected.
    pub heading: Option<&'static str>,
    pub category: Category,
    pub cards: Vec<AchievementCard<'a>>,
}
#[derive(Debug)]
pub struct AchievementsView<'a> {
    pub carta: bool,
    pub level: &'a LevelInfo,
    pub filter: AchievementFilter,
    pub total: usize,
    pub unlocked: usize,
    pub groups: Vec<AchievementGroup<'a>>,
}
pub fn achievements(snap: &Snapshot, filter: AchievementFilter) -> AchievementsView<'_> {
    let total = snap.achievements.len();
    let unlocked = snap.achievements.iter().filter(|a| a.unlocked).count();
    let groups = ACH_CATEGORIES
        .into_iter()
        .filter(|cat| {
            matches!(filter, AchievementFilter::All) || filter == AchievementFilter::Category(*cat)
        })
        .filter_map(|cat| {
            let cards: Vec<_> = snap
                .achievements
                .iter()
                .filter(|a| a.category == cat)
                .map(achievement_card)
                .collect();
            if cards.is_empty() {
                return None;
            }
            Some(AchievementGroup {
                heading: if filter == AchievementFilter::All {
                    Some(cat.label())
                } else {
                    None
                },
                category: cat,
                cards,
            })
        })
        .collect();
    AchievementsView {
        carta: snap.carta.as_ref().is_some_and(|c| c.connected),
        level: &snap.level,
        filter,
        total,
        unlocked,
        groups,
    }
}
fn fraction(a: f64, b: f64) -> Option<f64> {
    if !a.is_finite() || !b.is_finite() || a < 0. || b <= 0. {
        None
    } else {
        Some((a / b).clamp(0.0, 1.0))
    }
}
fn achievement_card(a: &AchievementView) -> AchievementCard<'_> {
    let progress =
        if a.progress.is_finite() && a.goal.is_finite() && a.goal > 0. && a.progress >= 0. {
            Some(a.progress.min(a.goal))
        } else {
            None
        };
    let unlocked_date = if a.unlocked {
        a.unlocked_at
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(date_label)
    } else {
        None
    };
    let fraction = if a.unlocked {
        Some(1.0)
    } else {
        fraction(a.progress, a.goal)
    };
    let progress_label = if a.unlocked {
        unlocked_date
            .as_ref()
            .map(|s| format!("Unlocked {s}"))
            .unwrap_or_else(|| "Unlocked".into())
    } else if let Some(p) = progress {
        match a.id.as_str() {
            "marathon" => format!(
                "{} / {}",
                duration_label(p.floor()),
                duration_label(a.goal.floor())
            ),
            "hour_of_vapor" | "lantern_hour" => {
                format!("{} / {}", fmt_minutes(p), fmt_minutes(a.goal))
            }
            "alchemist" => format!("{} / {} XP", fmt_progress(p), fmt_progress(a.goal)),
            _ => format!("{} / {}", fmt_progress(p), fmt_progress(a.goal)),
        }
    } else {
        "—".into()
    };
    AchievementCard {
        achievement: a,
        fraction,
        progress_label,
    }
}
fn fmt_minutes(s: f64) -> String {
    let t = s.floor() as u64;
    if t >= 60 {
        format!("{}h {:02}m", t / 60, t % 60)
    } else {
        format!("{t}m")
    }
}
fn fmt_progress(s: f64) -> String {
    if (s - s.round()).abs() < 0.05 {
        format!("{s:.0}")
    } else {
        format!("{s:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::achievements::Tier;
    fn record(id: &str, kind: SessionKind) -> SessionRecord {
        let mut r = SessionRecord::new(id, "2026-12-26T10:00:00Z", "2026-12-26T10:00:45Z");
        r.kind = kind;
        r.planned_duration_s = 45.;
        r.target_temp_f = 480.;
        r.trace = vec![
            TracePoint {
                t: 0.,
                target_f: 480.,
                actual_f: 470.,
            },
            TracePoint {
                t: 45.,
                target_f: 480.,
                actual_f: 480.,
            },
        ];
        r
    }
    fn ach(
        id: &str,
        category: Category,
        goal: f64,
        progress: f64,
        unlocked: bool,
    ) -> AchievementView {
        AchievementView {
            id: id.into(),
            name: id.into(),
            description: "Fixture only".into(),
            icon: "STAR".into(),
            tier: Tier::Bronze,
            category,
            goal,
            progress,
            unlocked_at: unlocked.then(|| "2026-12-26T09:03:00-05:00".into()),
            unlocked,
        }
    }
    #[test]
    fn history_filter_selection_and_detail_identity() {
        let p = record("p", SessionKind::Profile);
        let c = record("c", SessionKind::Curve);
        let mut s = Snapshot::default();
        s.sessions = vec![(&p).into(), (&c).into()];
        s.last_result = Some(c.clone());
        s.stats.total_sessions = 42;
        let h = history(&s, SessionFilter::All, None, None);
        assert_eq!(
            h.counts,
            SessionCounts {
                all: 2,
                profiles: 1,
                curves: 1
            }
        );
        assert_eq!(h.stats.total_sessions, 42);
        assert_eq!(h.selected_id, Some("p"));
        assert!(matches!(h.detail, SelectedDetail::SummaryOnly(_)));
        let h = history(&s, SessionFilter::Curve, Some("p"), Some(&p));
        assert_eq!(h.selected_id, Some("c"));
        assert!(matches!(h.detail,SelectedDetail::Complete{trace,..} if trace.len()==2));
        let h = history(&s, SessionFilter::All, Some("p"), Some(&p));
        assert!(matches!(h.detail,SelectedDetail::Complete{record,..} if record.id=="p"));
        let mut stale = p.clone();
        stale.trace.clear();
        assert!(matches!(
            history(&s, SessionFilter::Profile, None, Some(&stale)).detail,
            SelectedDetail::SummaryOnly(_)
        ));
        s.sessions.clear();
        let h = history(&s, SessionFilter::All, None, Some(&p));
        assert!(h.empty);
        assert!(matches!(h.detail, SelectedDetail::NoSelection));
    }
    #[test]
    fn history_limit_preserves_full_counts() {
        let r = record("p", SessionKind::Profile);
        let mut s = Snapshot::default();
        s.sessions = (0..81)
            .map(|i| {
                let mut r = SessionSummary::from(&r);
                r.id = i.to_string();
                r
            })
            .collect();
        let h = history(&s, SessionFilter::All, None, None);
        assert!(h.truncated);
        assert_eq!(h.counts.all, 81);
        assert_eq!(h.rows.len(), 80);
    }
    #[test]
    fn history_device_filter_precedes_cap_and_scopes_detail_and_counts() {
        let newer = record("other", SessionKind::Profile);
        let mut selected = record("wanted", SessionKind::Curve);
        selected.device_name = "Selected device".into();
        let selected_summary = SessionSummary::from(&selected);
        let key = history_device_label(&selected_summary);
        let mut s = Snapshot::default();
        s.sessions = (0..HISTORY_LIST_LIMIT + 1)
            .map(|i| {
                let mut r = SessionSummary::from(&newer);
                r.id = format!("other-{i}");
                r
            })
            .collect();
        s.sessions.push(selected_summary);
        let h = history_for_device(&s, SessionFilter::All, Some("wanted"), Some(&selected), &key);
        assert_eq!(h.device_filter.as_deref(), Some(key.as_str()));
        assert_eq!(h.counts, SessionCounts { all: 1, profiles: 0, curves: 1 });
        assert!(!h.empty && !h.truncated);
        assert_eq!(h.rows.len(), 1);
        assert_eq!(h.rows[0].summary.id, "wanted");
        assert!(h.rows[0].selected && h.selected_explicitly);
        assert!(matches!(h.detail, SelectedDetail::Complete { record, .. } if record.id == "wanted"));

        let mismatch = history_for_device(&s, SessionFilter::All, Some("other-0"), Some(&newer), &key);
        assert_eq!(mismatch.selected_id, Some("wanted"));
        assert!(!mismatch.selected_explicitly);
        assert!(matches!(mismatch.detail, SelectedDetail::SummaryOnly(summary) if summary.id == "wanted"));
        let empty_kind = history_for_device(&s, SessionFilter::Profile, None, None, &key);
        assert!(empty_kind.empty);
        assert!(matches!(empty_kind.detail, SelectedDetail::NoSelection));

        let stale = history_for_device(&s, SessionFilter::All, None, None, "missing device");
        assert!(stale.device_filter.is_none() && stale.truncated);
        assert_eq!(stale.counts.all, HISTORY_LIST_LIMIT + 2);
        assert_eq!(stale.rows.len(), HISTORY_LIST_LIMIT);
    }
    #[test]
    fn real_achievement_state_and_filter() {
        let mut s = Snapshot::default();
        s.achievements = vec![
            ach("first", Category::Sessions, 1., 1., true),
            ach("marathon", Category::Sessions, 85., 30., false),
            ach("curve", Category::Curves, 5., 2., false),
            ach("broken", Category::Skill, 0., f64::NAN, false),
        ];
        let a = achievements(&s, AchievementFilter::All);
        assert_eq!(a.groups.iter().map(|g|g.cards.len()).collect::<Vec<_>>(),vec![2,1,1]);
        assert_eq!(a.total, 4);
        assert_eq!(a.unlocked, 1);
        assert_eq!(a.groups[0].cards[0].fraction, Some(1.));
        assert_eq!(
            a.groups[0].cards[0].progress_label,
            "Unlocked Dec 26 • 09:03"
        );
        assert_eq!(a.groups[0].cards[1].progress_label, "0:30 / 1:25");
        assert_eq!(a.groups[1].cards[0].fraction, None);
        let filtered = achievements(&s, AchievementFilter::Category(Category::Curves));
        assert_eq!(filtered.groups.len(), 1);
        assert_eq!(filtered.groups[0].heading, None);
        assert_eq!(filtered.groups[0].category, Category::Curves);
        assert_eq!(filtered.groups[0].cards[0].fraction, Some(0.4));
        s.achievements.clear();
        let empty=achievements(&s, AchievementFilter::All);
        assert_eq!(empty.total,0);
        assert!(empty.groups.is_empty());
    }
    #[test]
    fn numeric_and_date_defensiveness() {
        assert_eq!(date_label("2024-02-29T02:03:00.123Z"), "Feb 29 • 02:03");
        assert_eq!(date_label("2025-02-29T02:03:00Z"), "2025-02-29T02:03");
        assert_eq!(date_label("bogus"), "bogus");
        assert_eq!(duration_label(f64::NAN), "—");
        assert_eq!(duration_long(3661.), "1h 01m");
    }
}
