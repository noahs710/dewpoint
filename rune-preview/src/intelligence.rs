use crate::{
    DIM, MUTED, Palette, State, TEXT, c, ca,
    experience::{Experience, chip},
    label, mono, panel, session_replay,
};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use dewpoint_core::{
    session::{SessionIndex, SessionRecord},
    snapshot::SessionSummary,
};
use rune::{Drag, El, ScrollSpec, Shape, TextEdit, TextStyle, Tx, col, el, row};
use serde_json::json;
use std::time::{Duration, Instant};

mod compare;
mod reports;
#[cfg(test)]
use compare::replay_svg;
use compare::{compare, export_button};
use reports::{ask, calendar, reports};
#[cfg(test)]
#[path = "intelligence_tests.rs"]
mod tests;

#[derive(Default, Debug, PartialEq, Clone, Copy)]
pub enum Tab {
    #[default]
    Recent,
    Library,
    Compare,
    Reports,
    Ask,
    Detail,
}

#[derive(Debug, Default)]
pub struct Lab {
    pub tab: Tab,
    library: Library,
    replay_analysis: session_replay::ReplayAnalysisCache,
    query: Option<TextEdit>,
    question: Option<TextEdit>,
    page: usize,
    filters_open: bool,
    kind: usize,
    device: String,
    chamber: String,
    period: usize,
    date: Option<NaiveDate>,
    calendar: Option<NaiveDate>,
    report_month: bool,
    report_offset: u32,
    pins: Vec<SessionRecord>,
    split: bool,
    playing: bool,
    last: Option<Instant>,
    time: f64,
    review: Option<String>,
    notice: String,
    source: Option<(u32, String)>,
}

impl Lab {
    pub(crate) fn replay_analysis(&self, record: &SessionRecord) -> Option<std::sync::Arc<session_replay::ReplayAnalysis>> {
        self.replay_analysis.get(record)
    }
    pub(crate) fn clear_replay_analysis(&self) { self.replay_analysis.clear(); }
    fn clear_filters(&mut self) {
        self.filters_open = false;
        self.kind = 0;
        self.date = None;
        self.query = None;
        self.device.clear();
        self.chamber.clear();
        self.period = 0;
        self.page = 0;
        self.calendar = None;
        self.notice.clear();
    }
}

#[derive(Debug)]
struct Entry {
    index: SessionIndex,
    day: Option<NaiveDate>,
    search: String,
    device: String,
}
impl Entry {
    fn row(&self) -> &SessionSummary {
        &self.index.summary
    }
    fn chamber(&self) -> &str {
        self.index.chamber.map_or("Unrecorded", |v| v.label())
    }
    fn new(index: SessionIndex) -> Self {
        let r = &index.summary;
        let day = local_day(&r.started_at);
        let device = format!("{:?} · {}", r.family, r.device_name);
        let search = format!(
            "{} {} {} {}",
            r.title,
            device,
            index.chamber.map_or("Unrecorded", |v| v.label()),
            day.map_or(String::new(), |v| v.to_string())
        )
        .to_lowercase();
        Self {
            index,
            day,
            search,
            device,
        }
    }
}
/// One immutable projection of history. The cache belongs to this exact set
/// of entries and is dropped on replacement, including edits that leave count
/// and first ID unchanged. No mutable slice is exposed to child views.
#[derive(Debug, Default)]
struct Library {
    entries: Vec<Entry>,
    cache: std::cell::RefCell<Option<FilterCache>>,
}
impl std::iter::FromIterator<Entry> for Library {
    fn from_iter<I: IntoIterator<Item = Entry>>(iter: I) -> Self {
        Self { entries: iter.into_iter().collect(), cache: Default::default() }
    }
}
impl std::ops::Deref for Library {
    type Target = [Entry];
    fn deref(&self) -> &[Entry] { &self.entries }
}
impl<'a> IntoIterator for &'a Library {
    type Item = &'a Entry;
    type IntoIter = std::slice::Iter<'a,Entry>;
    fn into_iter(self) -> Self::IntoIter { self.entries.iter() }
}

#[derive(Clone, Copy)]
struct FilterQuery<'a> {
    text: &'a str,
    kind: usize,
    device: &'a str,
    chamber: &'a str,
    period: usize,
    date: Option<NaiveDate>,
    today: NaiveDate,
}
#[derive(Debug)]
struct FilterKey {
    text: String,
    kind: usize,
    device: String,
    chamber: String,
    period: usize,
    date: Option<NaiveDate>,
    today: NaiveDate,
}
impl FilterKey {
    fn new(q: FilterQuery<'_>) -> Self {
        Self { text: q.text.to_owned(), kind: q.kind, device: q.device.to_owned(),
            chamber: q.chamber.to_owned(), period: q.period, date: q.date, today: q.today }
    }
    fn matches(&self, q: FilterQuery<'_>) -> bool {
        self.text == q.text && self.kind == q.kind && self.device == q.device
            && self.chamber == q.chamber && self.period == q.period && self.date == q.date
            && self.today == q.today
    }
}
#[derive(Debug)]
struct FilterCache {
    key: FilterKey,
    indices: std::sync::Arc<[usize]>,
}
const MAX_CACHED_LIBRARY_ROWS: usize = 16_384;
const MAX_CACHED_FILTER_BYTES: usize = 4096;

fn filter_indices(entries: &[Entry], q: FilterQuery<'_>) -> Vec<usize> {
    let words = q.text.to_lowercase();
    let terms: Vec<_> = words.split_whitespace().collect();
    let start = match q.period {
        1 => q.today.checked_sub_days(Days::new(6)),
        2 => q.today.checked_sub_days(Days::new(29)),
        _ => None,
    };
    entries.iter().enumerate().filter_map(|(index,e)| {
        let r = e.row();
        ((q.kind == 0 || (q.kind == 1) == (r.kind == dewpoint_core::scoring::SessionKind::Profile))
            && (q.device.is_empty() || q.device == e.device)
            && (q.chamber.is_empty() || q.chamber == e.chamber())
            && (q.date.is_none() || q.date == e.day)
            && start.is_none_or(|a| e.day.is_some_and(|d| d >= a && d <= q.today))
            && terms.iter().all(|w| e.search.contains(w))).then_some(index)
    }).collect()
}
impl Library {
    fn filtered(&self, q: FilterQuery<'_>) -> std::sync::Arc<[usize]> {
        let cacheable = self.len() <= MAX_CACHED_LIBRARY_ROWS
            && q.text.len().saturating_add(q.device.len()).saturating_add(q.chamber.len()) <= MAX_CACHED_FILTER_BYTES;
        if !cacheable { return filter_indices(&self.entries, q).into(); }
        let mut cache = self.cache.borrow_mut();
        if let Some(cached) = cache.as_ref().filter(|cache| cache.key.matches(q)) {
            return cached.indices.clone();
        }
        let indices: std::sync::Arc<[usize]> = filter_indices(&self.entries, q).into();
        *cache = Some(FilterCache { key: FilterKey::new(q), indices: indices.clone() });
        indices
    }
}

pub fn fixture(s: &mut State, tab: Tab) {
    let mut snap = dewpoint_core::snapshot::Snapshot::default();
    let mut records = Vec::new();
    for index in 0..6 {
        let stamp = Local::now() - chrono::Duration::hours(8 * index);
        let mut r = SessionRecord::new(
            format!("preview-{index}"),
            stamp.to_rfc3339(),
            (stamp + chrono::Duration::seconds(48)).to_rfc3339(),
        );
        r.profile_name = if index % 2 == 0 { "Glacier" } else { "Sunset" }.into();
        r.family = if index % 2 == 0 {
            dewpoint_core::fields::Family::Peak
        } else {
            dewpoint_core::fields::Family::Proxy
        };
        r.device_name = "Synthetic preview".into();
        r.planned_duration_s = 48.;
        r.target_temp_f = if index % 2 == 0 { 465. } else { 510. };
        for k in 0..=192 {
            let t = k as f64 / 4.;
            let target = r.target_temp_f;
            let actual = 80.
                + (target - 80.) * (1. - (-t / (3. + (index % 2) as f64 * 2.)).exp())
                + 7. * (t * 0.9).sin()
                - 36. * (-((t - 22. - 3. * index as f64) / 1.5).powi(2)).exp();
            r.trace.push(dewpoint_core::scoring::TracePoint {
                t,
                actual_f: actual,
                target_f: target,
            });
        }
        // Synthetic preview includes both preserved historical scoring and new
        // measured telemetry so report/replay layouts exercise both regimes.
        if index < 3 {
            r.score=Some(dewpoint_core::scoring::score_session(&r.trace,r.planned_duration_s,r.kind));
        } else {
            r.finalize();
        }
        snap.sessions.push(SessionSummary::from(&r));
        records.push(r);
    }
    snap.stats.total_sessions = records.len() as u32;
    *s = State::from_preview_snapshot(snap);
    s.page(4);
    let library = records
        .iter()
        .map(|r| Entry::new(r.into()))
        .collect();
    let stamp = source(s);
    s.experience.lab = Lab {
        library,
        tab,
        pins: records.into_iter().take(2).collect(),
        time: 23.,
        source: Some(stamp),
        ..Default::default()
    };
}
fn local_day(value: &str) -> Option<NaiveDate> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|t| t.with_timezone(&Local).date_naive())
}
fn score(r: &SessionSummary) -> Option<f64> {
    (r.scoring_version < 3 && r.total.is_finite() && r.grade != "-" && !r.grade.trim().is_empty()).then_some(r.total)
}
fn text(value: impl Into<String>) -> El {
    label(value, 12., 450., MUTED)
        .w_full()
        .min_w(0.)
        .wrap_anywhere()
}
fn title(_p: Palette, value: impl Into<String>) -> El {
    label(value, 16., 650., TEXT)
        .w_full()
        .min_w(0.)
        .wrap()
}
fn card(p: Palette) -> El {
    panel(p).w_full().min_w(0.).radius(12.).padding(18.).gap(12.)
}
fn line() -> El {
    row().w_full().min_w(0.).center_y().flex_wrap().gap(7.)
}
fn option(p: Palette, name: impl Into<String>, active: bool) -> El {
    chip(p, name)
        .checked(active)
        .fill(ca(0xffffff, if active { 0.14 } else { 0.035 }))
        .border(1., ca(0xffffff, if active { 0.10 } else { 0.04 }))
}
fn source(s: &State) -> (u32, String) {
    let snap = s.bridge.snapshot();
    (
        snap.stats.total_sessions,
        snap.sessions
            .first()
            .map(|r| r.id.clone())
            .unwrap_or_default(),
    )
}
fn refresh(s: &mut State) {
    let stamp = source(s);
    let index = if s.bridge.owned_mode().is_some() {
        s.bridge.session_index()
    } else {
        s.bridge
            .snapshot()
            .sessions
            .iter()
            .map(|r| SessionIndex {
                summary: r.clone(),
                serial: String::new(),
                chamber: None,
                battery_drop: None,
                version: None,
                overshoot: None,
            })
            .collect()
    };
    let library: Library = index.into_iter().map(Entry::new).collect();
    let lab = &mut s.experience.lab;
    lab.pins.retain(|r| {
        library
            .iter()
            .any(|e| e.row().id == r.id && *e.row() == SessionSummary::from(r))
    });
    lab.library = library;
    lab.source = Some(stamp);
    lab.review = None;
}
pub(crate) fn route(s: &mut State, tab: Tab, tx: &mut Tx) {
    if tab == Tab::Recent
        && s.selected_session
            .as_ref()
            .is_some_and(|id| !s.bridge.snapshot().sessions.iter().any(|r| &r.id == id))
    {
        s.selected_session = None;
        s.selected_session_detail = None;
    }
    if tab != Tab::Recent
        && s.experience.lab.source.as_ref() != Some(&source(s))
    {
        refresh(s);
    }
    let lab = &mut s.experience.lab;
    lab.tab = tab;
    lab.playing = false;
    lab.review = None;
    lab.notice.clear();
    tx.scroll_to_instant("lab-body", 0., 0.);
}
pub fn navigation(p: Palette, s: &State) -> El {
    let lab = &s.experience.lab;
    let mut bar = row()
        .center_y()
        .flex_wrap()
        .gap(2.)
        .padding(4.)
        .radius(11.)
        .fill(ca(0xffffff,0.055))
        .key("history-navigation");
    for (tab, key, name) in [
        (Tab::Recent, "recent", "Recent"),
        (Tab::Library, "library", "Library"),
        (Tab::Compare, "compare", "Compare"),
        (Tab::Reports, "reports", "Reports"),
        (Tab::Ask, "ask", "Ask history"),
    ] {
        let label = if tab == Tab::Compare && !lab.pins.is_empty() {
            format!("Compare · {}", lab.pins.len())
        } else {
            name.into()
        };
        bar = bar.child(
            {
                let active = tab == lab.tab || tab == Tab::Library && lab.tab == Tab::Detail;
                let b = row()
                    .key(format!("lab-{key}"))
                    .role("button")
                    .label(&label)
                    .focusable(true)
                    .checked(active)
                    .h(32.)
                    .center()
                    .px(13.)
                    .radius(8.)
                    .fill(ca(0xffffff, if active { 0.15 } else { 0. }))
                    .child(crate::label(
                        label,
                        12.5,
                        600.,
                        if active { TEXT } else { MUTED },
                    ));
                crate::interactive_feedback(b, p.primary, true)
            }
            .on_press(move |s: &mut State, tx: &mut Tx| route(s, tab, tx)),
        );
    }
    bar
}

pub fn view_lab(p: Palette, s: &State, width: f32) -> El {
    let lab = &s.experience.lab;
    let mut body = col()
        .key("lab-body")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(10.)
        .scroll(ScrollSpec::default())
        .py(4.);
    if !lab.notice.is_empty() {
        body = body.child(text(&lab.notice).key("lab-notice").role("status"));
    }
    body.child(match lab.tab {
        Tab::Library => library(p, s),
        Tab::Compare => compare(p, s, width),
        Tab::Reports => reports(p, s),
        Tab::Ask => ask(p, s),
        Tab::Detail => detail(p, s),
        Tab::Recent => el(),
    })
}

fn open_record(s: &mut State, id: &str, tx: &mut Tx) {
    s.select_history_record(id);
    route(s, Tab::Detail, tx);
}
fn pin(s: &mut State, id: &str) {
    let lab = &mut s.experience.lab;
    lab.time = 0.;
    lab.review = None;
    lab.notice.clear();
    lab.playing = false;
    if let Some(i) = lab.pins.iter().position(|r| r.id == id) {
        lab.pins.remove(i);
    } else if lab.pins.len() >= 4 {
        lab.notice = "Remove a session before adding a fifth.".into();
    } else if let Some(r) = s.bridge.owned_session_detail(id) {
        lab.pins.push(r);
    } else {
        lab.notice =
            "This snapshot has no full record. Open a saved library to compare traces.".into();
    }
}
fn session_link(p: Palette, x: &Experience, e: &Entry) -> El {
    let r = e.row();
    let id = r.id.clone();
    let pin_id = id.clone();
    let active = x.lab.pins.iter().position(|r| r.id == id);
    let score = session_score_label(r);
    let when = chrono::DateTime::parse_from_rfc3339(&r.started_at)
        .ok()
        .map(|t| {
            t.with_timezone(&Local)
                .format("%b %d, %Y  %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "Date unavailable".into());
    let info = format!("{when}   ·   {}   ·   {} samples", e.device, r.trace_len);
    row()
        .key(format!("library-entry-{id}"))
        .w_full()
        .min_w(0.)
        .gap(10.)
        .center_y().flex_wrap()
        .padding(10.)
        .radius(8.)
        .fill(ca(0xffffff,if active.is_some() {0.10}else{0.025}))
        .child(
            el().w(3.)
                .h(28.)
                .radius(1.5)
                .fill(ca(
                    if active.is_some() {
                        p.secondary
                    } else {
                        p.tint
                    },
                    if active.is_some() { 1. } else { 0. },
                )),
        )
        .child(
            crate::interactive_feedback(
                col()
                    .min_w(0.)
                    .grow(1.)
                    .gap(3.)
                    .role("button")
                    .focusable(true)
                    .key(format!("open-{id}"))
                    .label(format!("Open {} {when}", r.title))
                    .child(label(&r.title, 14., 600., TEXT).w_full().min_w(0.).wrap_anywhere())
                    .child(label(info, 12., 400., MUTED).w_full().min_w(0.).wrap_anywhere())
                    .child(mono(score.as_str(),12.,TEXT).w_full().wrap()),
                p.primary,
                true,
            )
            .on_press(move |s: &mut State, tx: &mut Tx| open_record(s, &id, tx)),
        )
        .child(
            option(
                p,
                active.map_or("+ Compare".into(), |i| format!("Selected · {}", i + 1)),
                active.is_some(),
            )
            .key(format!("pin-{pin_id}"))
            .label(if active.is_some() {
                "Remove from comparison"
            } else {
                "Add to comparison"
            })
            .help(if active.is_some() {
                "Remove from comparison"
            } else {
                "Add to comparison"
            })
            .on_press(move |s: &mut State| pin(s, &pin_id)),
        )
}
fn input(p: Palette, edit: &TextEdit, ask: bool) -> El {
    let hint = if ask {
        "Ask about scores, sessions or stability…"
    } else {
        "Search profiles, devices, chambers or dates"
    };
    crate::text_fields::single_line(edit, TextStyle::new(13., 500.))
        .key(if ask { "lab-question" } else { "lab-query" })
        .label(hint)
        .max_len(120)
        .grow(1.)
        .min_w(0.)
        .h(36.)
        .py(8.)
        .focus_ring(2., 1., ca(p.secondary, 0.8))
        .px(10.)
        .radius(10.)
        .fill(p.inset_surface())
        .color(c(TEXT))
        .placeholder(hint, c(MUTED))
        .on_edit_opt(move |s: &mut State| {
            let lab = &mut s.experience.lab;
            lab.page = 0;
            let value = if ask {
                &mut lab.question
            } else {
                &mut lab.query
            };
            Some(value.get_or_insert_with(|| TextEdit::new("")))
        })
}
fn cycle_filter(p: Palette, lab: &Lab, device: bool) -> El {
    let value = if device { &lab.device } else { &lab.chamber };
    let choices: std::collections::BTreeSet<_> = lab
        .library
        .iter()
        .map(|e| {
            if device {
                e.device.as_str()
            } else {
                e.chamber()
            }
        })
        .collect();
    let next = choices
        .into_iter()
        .find(|name| *name > value.as_str())
        .unwrap_or_default()
        .to_string();
    let name = if value.is_empty() {
        if device {
            "All devices"
        } else {
            "All chambers"
        }
    } else {
        value
    };
    option(
        p,
        name.chars().take(32).collect::<String>(),
        !value.is_empty(),
    )
    .key(if device { "lab-device" } else { "lab-chamber" })
    .on_press(move |s: &mut State| {
        let lab = &mut s.experience.lab;
        if device {
            lab.device = next.clone();
        } else {
            lab.chamber = next.clone();
        }
        lab.page = 0;
    })
}
fn library(p: Palette, s: &State) -> El {
    let x = &s.experience;
    let lab = &x.lab;
    let empty = TextEdit::new("");
    let q = lab.query.as_ref().unwrap_or(&empty);
    let today = Local::now().date_naive();
    let found = lab.library.filtered(FilterQuery { text: &q.text, kind: lab.kind,
        device: &lab.device, chamber: &lab.chamber,
        period: lab.period, date: lab.date, today });
    let filters = || {
        line()
            .child(
                option(
                    p,
                    ["All types", "Profiles", "Curves"][lab.kind],
                    lab.kind > 0,
                )
                .key("lab-kind")
                .on_press(|s: &mut State| {
                    let l = &mut s.experience.lab;
                    l.kind = (l.kind + 1) % 3;
                    l.page = 0;
                }),
            )
            .child(cycle_filter(p, lab, true))
            .child(cycle_filter(p, lab, false))
            .child(
                option(
                    p,
                    ["All dates", "Last 7 days", "Last 30 days"][lab.period],
                    lab.period > 0,
                )
                .key("lab-period")
                .on_press(|s: &mut State| {
                    let l = &mut s.experience.lab;
                    l.period = (l.period + 1) % 3;
                    l.date = None;
                    l.page = 0;
                }),
            )
    };
    let calendar_button = option(
        p,
        lab.date.map_or("Calendar".into(), |d| d.to_string()),
        lab.calendar.is_some() || lab.date.is_some(),
    )
    .key("lab-calendar")
    .on_press(move |s: &mut State| {
        let l = &mut s.experience.lab;
        l.calendar = if l.calendar.is_some() {
            None
        } else {
            Some(l.date.unwrap_or(today))
        };
    });
    let num = [
        lab.kind != 0,
        !lab.device.is_empty(),
        !lab.chamber.is_empty(),
        lab.period != 0,
    ]
    .into_iter()
    .filter(|x| *x)
    .count();
    let filter_label = if num == 0 {
        "Filters".into()
    } else {
        format!("Filters · {num}")
    };
    let mut toolbar = row()
        .w_full()
        .center_y().min_w(0.).flex_wrap()
        .gap(8.)
        .child(input(p, q, false).min_w(132.))
        .child(
            option(p, filter_label, lab.filters_open || num > 0)
                .key("lab-filters")
                .on_press(|s: &mut State| {
                    s.experience.lab.filters_open = !s.experience.lab.filters_open
                }),
        )
        .child(calendar_button);
    if num > 0 || lab.date.is_some() || !q.text.is_empty() {
        toolbar = toolbar.child(
            chip(p, "Clear")
                .key("lab-clear")
                .on_press(|s: &mut State| s.experience.lab.clear_filters()),
        );
    }
    let mut page = card(p).key("library-results")
        .child(title(p,"Session library"))
        .child(toolbar);
    if lab.filters_open {
        page = page.child(filters().key("lib-filters"));
    }
    if let Some(d) = lab.calendar {
        page = page.child(calendar(p, lab, d));
    }
    let pages = found.len().div_ceil(12).max(1);
    let n = lab.page.min(pages - 1);
    let mut bar = line()
        .key("result-count")
        .child(label(
            if found.len() == lab.library.len() {
                format!("{} sessions", found.len())
            } else {
                format!("{} of {} sessions", found.len(), lab.library.len())
            },
            13.,
            600.,
            TEXT,
        ))
        .child(el().grow(1.));
    if pages > 1 {
        for (label, target) in [
            ("Previous", n.saturating_sub(1)),
            ("Next", (n + 1).min(pages - 1)),
        ] {
            if label == "Next" {
                bar = bar.child(mono(format!("{} / {pages}", n + 1), 11., DIM));
            }
            bar = bar.child(chip(p, label).disabled(n == target).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    s.experience.lab.page = target;
                    tx.scroll_to_instant("lab-body", 0., 0.);
                },
            ));
        }
    }
    page = page.child(bar);
    if found.is_empty() {
        page = page.child(text(if lab.library.is_empty() {
            "No saved sessions in this library."
        } else {
            "No matches. Clear filters."
        }));
    }
    for &index in found.iter().skip(n * 12).take(12) {
        page = page.child(session_link(p, x, &lab.library[index]));
    }
    page
}
fn detail(p: Palette, s: &State) -> El {
    let x = &s.experience;
    let Some(r) = s
        .selected_session_detail
        .as_ref()
        .filter(|r| x.lab.library.iter().any(|e| e.row().id == r.id))
    else {
        return card(p).child(text("Only a summary is available for this session."));
    };
    let id = r.id.clone();
    let mut d = card(p)
        .key(format!("detail-{}", r.id))
        .child(title(p, r.display_title()))
        .child(
            line()
                .child(
                    chip(p, "Back to library")
                        .on_press(|s: &mut State, tx: &mut Tx| route(s, Tab::Library, tx)),
                )
                .child(
                    chip(
                        p,
                        if x.lab.pins.iter().any(|a| a.id == id) {
                            "Remove from comparison"
                        } else {
                            "Add to comparison"
                        },
                    )
                    .on_press(move |s: &mut State| pin(s, &id)),
                ),
        )
        .child(session_replay::view(p, x, r, p.secondary))
        .child(export_button(p, x, r, s.can_curve_persist()));
    if let Some(sc) = &r.score {
        d = d
            .child(text(version(sc.scoring_version)))
            .child(crate::bound_pages::history::score_details(p, sc));
    } else {
        d = d.child(text("No score was recorded."));
    }
    d
}

pub fn version(v: u32) -> String {
    match v {
        3=>"Device temperature tracking only · No airflow or material rating".into(),
        2=>"Legacy score v2 · Thermal events are estimates, not airflow measurements.".into(),
        0|1=>"Legacy score · Temperature only".into(),
        _=>format!("Score v{v} · Stored result. Component weights are unavailable.")
    }
}
/// Display-only translation of historical algorithm tags; stored records stay unchanged.
pub(crate) fn display_score_tag(tag: &str) -> &str {
    match tag {
        "Full Extraction" => "Legacy plan elapsed",
        "Big Pull" => "Legacy temp deficit",
        "Smooth Flow" => "Legacy thermal pattern",
        "Cloud Chaser" => "High average temp",
        "Terp Purist" => "Lower temp range",
        "Quick Rip" => "Brief session",
        "Perfect Session" => "Legacy high score",
        _ => tag,
    }
}
/// Varied XP for every dab result: stored XP for legacy scores, otherwise the
/// rounded display total (thermal grade, then target tracking, then total).
pub(crate) fn display_xp(s: &SessionSummary) -> u32 {
    if s.xp > 0 {
        return s.xp;
    }
    if let Some(t) = thermal_grade(s.scoring_version, s.measurement) {
        return t.total.round().max(0.) as u32;
    }
    if let Some(p) = s
        .measurement
        .and_then(|m| m.target_tracking_pct)
        .filter(|v| v.is_finite())
    {
        return p.round().max(0.) as u32;
    }
    s.total.round().max(0.) as u32
}

/// Fun dab labels: stored score tags (display-translated) plus the legacy
/// labels re-derived from summary metrics for measured sessions, which store
/// no tags. Thresholds mirror dewpoint-core legacy scoring.
pub(crate) fn session_labels(s: &SessionSummary) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    let mut push = |t: &str| {
        if !labels.iter().any(|x| x == t) {
            labels.push(t.to_string());
        }
    };
    for tag in &s.tags {
        push(display_score_tag(tag));
    }
    let avg_temp = s
        .measurement
        .and_then(|m| m.avg_temp_f)
        .filter(|v| v.is_finite() && *v > 0.)
        .unwrap_or(s.avg_temp_f);
    if avg_temp >= 520. {
        push("High average temp");
    }
    if s.duration_s >= 85. {
        push("Marathon");
    }
    let stability = if s.stability_f > 0. {
        s.stability_f
    } else {
        s.measurement
            .and_then(|m| m.stability_f)
            .filter(|v| v.is_finite())
            .unwrap_or(f64::INFINITY)
    };
    if stability <= 6. && s.trace_len >= 5 {
        push("Steady Hand");
    }
    if s.kind == dewpoint_core::scoring::SessionKind::Profile && s.target_temp_f >= 540. {
        push("Hot Start");
    }
    if s.duration_s > 0. && s.duration_s <= 25. {
        push("Brief session");
    }
    labels
}

pub(crate) fn measured_value(value: Option<f64>, precision: usize, unit: &str) -> String {
    value.filter(|v| v.is_finite() && *v >= 0. && (unit != "%" || *v <= 100.))
        .map_or("Unavailable".into(), |v| format!("{v:.precision$}{unit}"))
}

pub(crate) fn short_tracking(quality: Option<dewpoint_core::scoring::MeasuredSessionQuality>) -> String {
    let text=measured_value(quality.and_then(|q|q.target_tracking_pct),0,"%");
    if text=="Unavailable" { "—".into() } else { text }
}

/// Only v3 measurements with finite, bounded thermal points may be displayed
/// as a device-control grade. Earlier v3 records and future unknown schemas
/// must not be retrospectively assigned a grade from tracking percentages.
pub(crate) fn thermal_grade(version: u32, measurement: Option<dewpoint_core::scoring::MeasuredSessionQuality>) -> Option<dewpoint_core::scoring::ThermalGrade> {
    if version != 3 { return None; }
    measurement.and_then(|q| q.thermal_grade).filter(|g| g.valid())
}

pub(crate) fn session_grade(s: &SessionSummary) -> String {
    if s.scoring_version < 3 { s.grade.clone() }
    else { thermal_grade(s.scoring_version,s.measurement).map_or("-".into(), |g| g.grade.to_string()) }
}

fn session_score_label(s: &SessionSummary) -> String {
    if let Some(g)=thermal_grade(s.scoring_version,s.measurement) {
        format!("Device thermal {:.1}/100 · {}",g.total,g.grade)
    } else if s.scoring_version >= 3 {
        format!("Tracking {} · No grade",short_tracking(s.measurement.filter(|_|s.scoring_version==3)))
    } else {
        score(s).map_or("Unscored".into(), |v| format!("Legacy {v:.1} · {}", s.grade))
    }
}

pub(crate) fn share_score_text(record: &dewpoint_core::session::SessionRecord) -> String {
    match record.score.as_ref() {
        Some(s) if s.scoring_version >= 3 => {
            thermal_grade(s.scoring_version,s.measurement).map_or_else(|| format!("Target tracking: {}", short_tracking(s.measurement.filter(|_|s.scoring_version==3))),
                |g| format!("Device thermal control: {:.1}/100 · {}",g.total,g.grade))
        },
        Some(s) => format!("Legacy {:.1} points · +{} XP",s.total,s.xp),
        None => "Recorded telemetry".into(),
    }
}

pub(crate) fn measurement_lines(quality: &dewpoint_core::scoring::MeasuredSessionQuality) -> Vec<(&'static str, String)> {
    let pct = |v| measured_value(v, 0, "%");
    let temp = |v| measured_value(v, 1, "°F");
    let elapsed = match (quality.observed_elapsed_s, quality.planned_s) {
        (Some(observed), Some(planned)) if observed.is_finite() && observed >= 0. && planned.is_finite() && planned > 0. => format!("{:.1} / {:.1}s", observed, planned),
        _ => "Unavailable".into(),
    };
    let mut rows = vec![
        ("Target tracking", pct(quality.target_tracking_pct)),
        ("Telemetry coverage", pct(quality.coverage_pct)),
        ("Temperature spread", temp(quality.stability_f)),
        ("Mean target error", temp(quality.mean_abs_error_f)),
        ("Observed time / plan", elapsed),
        ("Peak overshoot", temp(quality.overshoot_f)),
        ("Observed average", temp(quality.avg_temp_f)),
        ("Valid samples", quality.valid_samples.to_string()),
    ];
    if let Some(g)=thermal_grade(3,Some(*quality)) {
        rows.push(("Device thermal grade", g.grade.to_string()));
        rows.push(("Device thermal score", format!("{:.1} / 100",g.total)));
    }
    rows
}

pub(crate) fn display_score_summary(score: &dewpoint_core::scoring::ScoreBreakdown) -> String {
    if score.metrics.samples < 2 || !score.metrics.duration_s.is_finite() || score.metrics.duration_s <= 0. {
        return "Insufficient data · Stored score retained".into();
    }
    format!("Legacy thermal score (v{}): based on recorded temperatures and estimated timing; does not measure material, consumption or airflow.", score.scoring_version)
}

#[cfg(test)]
mod score_display_tests {
    #[test]
    fn thermal_grade_is_displayed_only_for_valid_v3_measurements() {
        use dewpoint_core::{scoring::{MeasuredSessionQuality,ScoreBreakdown,ThermalGrade,ThermalLetterGrade},session::SessionRecord,snapshot::SessionSummary};
        let mut record=SessionRecord::new("graded-fixture","old","new");
        record.score=Some(ScoreBreakdown{scoring_version:3,
            measurement:Some(MeasuredSessionQuality{target_tracking_pct:Some(92.),
                thermal_grade:Some(ThermalGrade{total:95.,grade:ThermalLetterGrade::S}),..Default::default()}),
            ..Default::default()});
        let row=SessionSummary::from(&record);
        assert_eq!(super::session_grade(&row),"S");
        assert!(super::session_score_label(&row).contains("Device thermal 95.0/100"));
        assert!(super::share_score_text(&record).contains("Device thermal control: 95.0/100"));
        assert!(super::score(&row).is_none(),"thermal scores are not legacy report points");
        let rows=super::measurement_lines(row.measurement.as_ref().unwrap());
        assert!(rows.contains(&("Device thermal grade","S".into())));
        assert!(rows.contains(&("Device thermal score","95.0 / 100".into())));
        let m=record.score.as_mut().unwrap().measurement.as_mut().unwrap();
        m.thermal_grade=None;
        let older=SessionSummary::from(&record);
        assert_eq!(super::session_grade(&older),"-");
        assert!(super::session_score_label(&older).contains("No grade"));
        assert!(!super::measurement_lines(older.measurement.as_ref().unwrap()).iter().any(|(name,_)|name.contains("grade")));
        let invalid=MeasuredSessionQuality{thermal_grade:Some(ThermalGrade{total:f64::NAN,grade:ThermalLetterGrade::SPlus}),..Default::default()};
        assert!(super::thermal_grade(3,Some(invalid)).is_none());
        assert!(super::thermal_grade(4,row.measurement).is_none());
        assert!(super::thermal_grade(2,row.measurement).is_none());
    }

    #[test]
    fn legacy_score_display_preserves_values_without_material_claims() {
        let mut score = dewpoint_core::scoring::ScoreBreakdown::default();
        score.scoring_version=2;
        score.summary="Full Extraction".into();
        score.tags.push("Full Extraction".into());
        score.metrics.samples=3;
        score.metrics.duration_s=5.;
        assert_eq!(super::display_score_tag(&score.tags[0]), "Legacy plan elapsed");
        assert!(super::display_score_summary(&score).contains("does not measure material"));
        assert_eq!(score.summary, "Full Extraction");
        let measurement = dewpoint_core::scoring::MeasuredSessionQuality { target_tracking_pct: Some(82.), coverage_pct: None, ..Default::default() };
        let rows=super::measurement_lines(&measurement);
        assert_eq!(rows[0], ("Target tracking", "82%".into()));
        assert_eq!(rows[1], ("Telemetry coverage", "Unavailable".into()));
        assert_eq!(rows[4], ("Observed time / plan", "Unavailable".into()));
        assert_eq!(super::measured_value(Some(f64::NAN), 0, "%"), "Unavailable");
        score.metrics.samples=0;
        assert_eq!(super::display_score_summary(&score), "Insufficient data · Stored score retained");
    }

    #[test]
    fn measured_sessions_recover_legacy_labels_and_varied_xp() {
        use dewpoint_core::{scoring::{MeasuredSessionQuality,ScoreBreakdown,SessionKind,SessionMetrics,ThermalGrade,ThermalLetterGrade},session::SessionRecord,snapshot::SessionSummary};
        let mut record = SessionRecord::new("labels-fixture", "old", "new");
        record.kind = SessionKind::Profile;
        record.target_temp_f = 565.;
        record.score = Some(ScoreBreakdown{scoring_version:3,
            metrics: SessionMetrics{avg_temp_f:565., stability_f:3., samples:40, ..Default::default()},
            measurement: Some(MeasuredSessionQuality{thermal_grade:Some(ThermalGrade{total:71.2,grade:ThermalLetterGrade::B}), ..Default::default()}),
            ..Default::default()});
        let mut row = SessionSummary::from(&record);
        row.duration_s = 120.;
        row.trace_len = 40;
        assert_eq!(super::session_labels(&row), ["High average temp", "Marathon", "Steady Hand", "Hot Start"]);
        assert_eq!(super::display_xp(&row), 71);
        row.scoring_version = 2;
        row.xp = 78;
        row.tags = vec!["Cloud Chaser".into()];
        assert_eq!(super::display_xp(&row), 78);
        assert_eq!(super::session_labels(&row)[0], "High average temp");
        assert!(!super::session_labels(&row).iter().any(|l| l == "Cloud Chaser"));
    }}

pub fn preferences(p: Palette, x: &Experience) -> El {
    col().gap(8.).w_full()
        .child(crate::experience::choice(p,x,"awareness","Usage summary",&["Off","On"]))
        .child(crate::experience::choice(p,x,"breaks","Break reminder",&["Off","15 min","30 min","60 min"]))
        .child(text("One reminder after each recorded session. Scores stay unchanged."))
}
pub fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let mut changed = false;
    let now = Instant::now();
    if s.page == 4
        && s.experience.lab.tab != Tab::Recent
        && s.experience.lab.source.as_ref() != Some(&source(s))
    {
        refresh(s);
        changed = true;
    }
    let snap = s.bridge.snapshot();
    let minutes = [0, 15, 30, 60][s.experience.setting("breaks").min(3) as usize];
    let reminder = &mut s.experience.break_reminder;
    if let Some(r) = snap.sessions.first() {
        if reminder.as_ref().is_none_or(|(id, _, _)| *id != r.id) {
            let fresh = snap
                .last_result
                .as_ref()
                .is_some_and(|result| result.id == r.id);
            *reminder = Some((r.id.clone(), now, !fresh || reminder.is_none()));
        }
        if let Some((_, at, done)) = reminder {
            if minutes == 0 {
                *done = true;
            }
            if !*done {
                let remaining = Duration::from_secs(minutes * 60)
                    .saturating_sub(now.saturating_duration_since(*at));
                if remaining.is_zero() {
                    *done = true;
                    s.action_note = Some(format!(
                        "Break reminder · {minutes} minutes since the last session. Take a moment away."
                    ));
                    changed = true;
                } else {
                    tx.wake_after(remaining);
                }
            }
        }
    } else {
        if reminder.as_ref().is_none_or(|(id, _, _)| !id.is_empty()) {
            *reminder = Some((String::new(), now, true));
        }
    }
    let lab = &mut s.experience.lab;
    if lab.tab != Tab::Compare || s.page != 4 {
        lab.playing = false;
    }
    if lab.playing {
        let end = compare::duration(&lab.pins);
        let dt = lab
            .last
            .replace(now)
            .map_or(0., |t| now.saturating_duration_since(t).as_secs_f64());
        lab.time = (lab.time + dt).min(end);
        lab.playing = lab.time < end;
        if lab.playing {
            tx.wake_after(Duration::from_millis(16));
        }
        changed = true;
    }
    changed
}
