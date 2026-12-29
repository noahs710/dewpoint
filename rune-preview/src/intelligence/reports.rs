use super::*;
use std::collections::BTreeMap;

pub(super) fn calendar(p: Palette, lab: &Lab, date: NaiveDate) -> El {
    let first = date.with_day(1).unwrap_or(date);
    let mut counts = BTreeMap::new();
    for e in &lab.library {
        if let Some(day) = e.day {
            *counts.entry(day).or_insert(0usize) += 1;
        }
    }
    let mut head = line();
    for (name, next) in [
        ("Earlier", first.checked_sub_months(Months::new(1))),
        ("Later", first.checked_add_months(Months::new(1))),
    ] {
        if name == "Later" {
            head = head.child(label(first.format("%B %Y").to_string(), 14., 600., TEXT));
        }
        head = head.child(
            chip(p, name)
                .disabled(next.is_none())
                .on_press(move |s: &mut State| s.experience.lab.calendar = next),
        );
    }
    let mut body = col().w_full().gap(4.).key("calendar-month").child(head);
    let mut days = row().gap(4.).w_full();
    for day in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] {
        days = days.child(el().w(0.).grow(1.).center().child(mono(day, 11., DIM)));
    }
    body = body.child(days);
    let start = first.weekday().num_days_from_monday() as usize;
    for week in 0..6 {
        let mut band = row().w_full().gap(4.);
        let mut has_day = false;
        for i in 0..7 {
            let slot = week * 7 + i;
            if slot < start {
                band = band.child(el().w(0.).grow(1.));
                continue;
            }
            let Some(day) = first.with_day((slot - start + 1) as u32) else {
                band = band.child(el().w(0.).grow(1.));
                continue;
            };
            has_day = true;
            let n = counts.get(&day).copied().unwrap_or_default();
            let active = lab.date == Some(day);
            let title = if n == 0 {
                day.day().to_string()
            } else {
                format!("{} · {n}", day.day())
            };
            band = band.child(
                option(p, title, active)
                    .key(format!("day-{day}"))
                    .label(format!("{day}, {n} sessions"))
                    .w(0.)
                    .min_w(0.)
                    .grow(1.)
                    .px(1.)
                    .disabled(n == 0)
                    .fill(ca(
                        p.secondary,
                        if active {
                            0.45
                        } else if n > 0 {
                            0.19
                        } else {
                            0.03
                        },
                    ))
                    .on_press(move |s: &mut State| {
                        let l = &mut s.experience.lab;
                        l.date = (!active).then_some(day);
                        l.page = 0;
                        l.calendar = None;
                        l.period = 0;
                    }),
            );
        }
        if has_day {
            body = body.child(band);
        }
    }
    body.child(text(
        "Day · sessions in the full library. Choose a date to filter the list.",
    ))
}

fn range(today: NaiveDate, monthly: bool, offset: u32) -> (NaiveDate, NaiveDate) {
    let first = if monthly {
        today
            .with_day(1)
            .and_then(|v| v.checked_sub_months(Months::new(offset)))
            .unwrap_or(today)
    } else {
        today
            .checked_sub_days(Days::new(
                today.weekday().num_days_from_monday() as u64 + 7 * offset as u64,
            ))
            .unwrap_or(today)
    };
    let end = if monthly {
        first
            .checked_add_months(Months::new(1))
            .and_then(|v| v.pred_opt())
    } else {
        first.checked_add_days(Days::new(6))
    };
    (first, end.unwrap_or(today).min(today))
}
fn mean(values: impl Iterator<Item = f64>) -> Option<(f64, usize)> {
    let (sum, n) = values
        .filter(|v| v.is_finite())
        .fold((0., 0usize), |(sum, n), v| (sum + v, n + 1));
    (n > 0).then(|| (sum / n as f64, n))
}
fn measure(values: impl Iterator<Item = f64>, unit: &str) -> String {
    mean(values).map_or("insufficient data (n=0)".into(), |(m, n)| {
        format!("{m:.1}{unit} (n={n})")
    })
}
fn reliable(e: &Entry) -> bool {
    e.index.overshoot.is_some()
        && e.row().trace_len >= 2
        && e.row().stability_f.is_finite()
        && score(e.row()).is_some()
}
fn ranked(rows: &[&Entry], kind: &str) -> Vec<String> {
    let mut groups: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for e in rows {
        let r = e.row();
        let group = match kind {
            "Family" => format!("{:?}", r.family),
            "Chamber" => e.chamber().to_owned(),
            _ => format!("{:?} · {}", r.kind, r.title),
        };
        if let Some(v) = score(r) {
            groups.entry(group).or_default().push(v);
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    groups
        .into_iter()
        .take(6)
        .map(|(name, vs)| format!("{name}    {}", measure(vs.into_iter(), " pts")))
        .collect()
}
fn patterns(x: &Experience, rows: &[&Entry]) -> Vec<String> {
    let mut lines = vec![];
    let mut by_rating: BTreeMap<u64, Vec<f64>> = BTreeMap::new();
    for e in rows {
        let r = e.row();
        if let Some(n) =
            overall(x, &r.id).filter(|_| r.target_temp_f.is_finite() && r.target_temp_f > 0.)
        {
            by_rating.entry(n).or_default().push(r.target_temp_f);
        }
    }
    if by_rating.len() >= 2 {
        for (n, v) in by_rating {
            lines.push(format!(
                "Overall {n}/5 · Mean recorded target {}",
                measure(v.into_iter(), "°F")
            ));
        }
    } else {
        lines.push(
            "Need two different Overall ratings with saved targets to compare settings.".into(),
        );
    }
    let mut devices: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    for e in rows {
        if !e.index.serial.is_empty() {
            devices.entry(&e.index.serial).or_default().push(e);
        }
    }
    let mut care = false;
    for (serial, events) in devices {
        let log = &x.prefs[format!("device:{serial}")]["service_log"];
        let Some(when) = log
            .as_array()
            .and_then(|v| v.first())
            .and_then(|v| v["at"].as_str())
            .and_then(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M").ok())
        else {
            continue;
        };
        let (before, after): (Vec<_>, Vec<_>) = events
            .iter()
            .copied()
            .filter(|e| e.day.is_some_and(|d| d != when.date()))
            .partition(|e| e.day.is_some_and(|d| d < when.date()));
        if before.is_empty() || after.is_empty() {
            continue;
        }
        let summarize = |set: &[&Entry]| {
            let stability = measure(
                set.iter()
                    .filter(|e| reliable(e))
                    .map(|e| e.row().stability_f),
                "°F",
            );
            let drop = measure(
                set.iter()
                    .filter_map(|e| e.index.battery_drop.map(f64::from)),
                " pp",
            );
            format!("spread {stability} · battery drop {drop}")
        };
        lines.push(format!(
            "{} · Last care {} · Before, {}. After, {}.",
            events[0].device,
            when.date(),
            summarize(&before),
            summarize(&after)
        ));
        care = true;
    }
    if !care {
        lines.push("Care trends need dated maintenance and sessions on both sides of that day for the same device.".into());
    }
    lines
}
fn timeline(p: Palette, rows: &[&Entry], first: NaiveDate, last: NaiveDate) -> El {
    let length = ((last - first).num_days() + 1).clamp(1, 31) as usize;
    let mut days = vec![(0., 0usize); length];
    for e in rows {
        if let (Some(date), Some(v)) = (e.day, score(e.row())) {
            if let Some((sum, n)) = days.get_mut((date - first).num_days() as usize) {
                *sum += v;
                *n += 1;
            }
        }
    }
    let mut band = row().w_full().gap(if length > 14 { 3. } else { 9. });
    let latest = days.iter().rposition(|(_, n)| *n > 0);
    for (i, (sum, n)) in days.into_iter().enumerate() {
        let day = first.checked_add_days(Days::new(i as u64)).unwrap_or(first);
        let average = if n == 0 { 0. } else { sum / n as f64 };
        let mut bar = col()
            .key(format!("trend-{day}"))
            .role("button")
            .focusable(n > 0)
            .disabled(n == 0)
            .label(if n == 0 {
                format!("{day} · No scores")
            } else {
                format!("{day} · {average:.1} points from {n} scored sessions")
            })
            .help(if n == 0 {
                format!("{day} · No scores")
            } else {
                format!("{day} · {average:.1} points from {n} scored sessions")
            })
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .gap(4.)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                let lab = &mut s.experience.lab;
                lab.clear_filters();
                lab.date = Some(day);
                route(s, Tab::Library, tx);
            });
        let hue = if latest == Some(i) {
            p.primary
        } else {
            p.secondary
        };
        let height = (average.clamp(0., 100.) * 0.84) as f32;
        let mut column = col()
            .w_full()
            .h(88.)
            .radius(7.)
            .padding(2.)
            .center()
            .fill(ca(p.base, 0.32))
            .child(el().grow(1.));
        if n > 0 {
            let top = crate::mix(hue, 0xffffff, 0.24);
            let fill = el()
                .animated_height(height.max(2.), rune::Spring::new(0.32, 0.))
                .radius(5.)
                .gradient(ca(hue, 0.86), ca(hue, 0.23))
                .child(el().w_full().h(2.).radius(1.).fill(c(top)));
            column = column.child(if length < 11 {
                fill.w(27.)
            } else {
                fill.w_full()
            });
        }
        bar = bar.center().radius(8.).child(column);
        if length <= 10 {
            bar = bar
                .child(mono(
                    if n == 0 {
                        "–".into()
                    } else {
                        format!("{average:.1}")
                    },
                    12.,
                    if n > 0 { hue } else { DIM },
                ))
                .child(label(day.format("%a %d").to_string(), 11., 500., MUTED));
        }
        band = band.child(crate::interactive_feedback(bar, p.secondary, n > 0));
    }
    let mut chart = col()
        .w_full()
        .gap(8.)
        .key("report-chart")
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label("Daily score  /  100", 13., 600., TEXT))
                .child(label("Select a day to view sessions", 11.5, 450., MUTED)),
        )
        .child(band);
    if length > 10 {
        chart = chart.child(
            row()
                .w_full()
                .justify_between()
                .child(mono(first.format("%b %d").to_string(), 11., DIM))
                .child(mono(last.format("%b %d").to_string(), 11., DIM)),
        );
    }
    chart
}

fn metric(_p: Palette, caption: &str, value: String, _accent: u32) -> El {
    col()
        .grow(1.)
        .min_w(0.)
        .gap(6.)
        .radius(8.)
        .padding(12.)
        .fill(ca(0xffffff,0.04))
        .child(label(caption, 12., 500., MUTED).w_full().wrap())
        .child(label(value, 18., 600., TEXT).w_full().wrap())
}

pub(super) fn reports(p: Palette, s: &State) -> El {
    let x = &s.experience;
    let lab = &x.lab;
    let today = Local::now().date_naive();
    let (a, b) = range(today, lab.report_month, lab.report_offset);
    let rows: Vec<_> = lab
        .library
        .iter()
        .filter(|e| e.day.is_some_and(|d| d >= a && d <= b))
        .collect();
    let detailed = x.profile()["report_detail"].as_u64() == Some(0);
    let mut actions = line();
    for (name, monthly) in [("Week", false), ("Month", true)] {
        actions = actions.child(
            option(p, name, lab.report_month == monthly)
                .key(format!("report-{name}"))
                .on_press(move |s: &mut State| {
                    let l = &mut s.experience.lab;
                    l.report_month = monthly;
                    l.report_offset = 0;
                }),
        );
    }
    actions = actions
        .child(
            chip(p, "Earlier")
                .key("report-prev")
                .on_press(|s: &mut State| {
                    let l = &mut s.experience.lab;
                    l.report_offset = (l.report_offset + 1).min(5200);
                }),
        )
        .child(
            chip(p, "Later")
                .disabled(lab.report_offset == 0)
                .on_press(|s: &mut State| {
                    let l = &mut s.experience.lab;
                    l.report_offset = l.report_offset.saturating_sub(1);
                }),
        )
        .child(el().grow(1.))
        .child(
            option(
                p,
                if detailed {
                    "Hide details"
                } else {
                    "Show details"
                },
                detailed,
            )
            .key("experience-report_detail")
            .on_press(move |s: &mut State| {
                s.experience.set(
                    "report_detail",
                    json!(if detailed { 1 } else { 0 }),
                    s.live_launch,
                )
            }),
        );
    let omitted = lab.library.iter().filter(|e| e.day.is_none()).count();
    let mut caption = format!(
        "{} sessions · {} with telemetry",
        rows.len(),
        rows.iter().filter(|e| reliable(e)).count()
    );
    if omitted > 0 {
        caption += &format!(" · {omitted} undated excluded");
    }
    let range_label = if a == b {
        a.format("%B %e, %Y").to_string()
    } else {
        format!("{} to {}", a.format("%b %d"), b.format("%b %d, %Y"))
    };
    let mut body = card(p).key("lab-summary").child(title(p,"History report")).child(actions).child(
        line()
            .child(label(range_label, 19., 600., TEXT).wrap())
            .child(el().grow(1.))
            .child(label(caption, 12., 500., MUTED).wrap()),
    );
    if rows.is_empty() {
        return body.child(text(
            "No records in this period. Choose an earlier period or open Library.",
        ));
    }

    let avg = measure(rows.iter().filter_map(|e| score(e.row())), " pts");
    let baseline = mean(
        lab.library
            .iter()
            .filter(|e| e.day.is_some_and(|d| d < a && (a - d).num_days() <= 90))
            .filter_map(|e| score(e.row())),
    );
    let previous = baseline.map_or("No earlier scores".into(), |(v, n)| {
        format!("{v:.1} pts (n={n})")
    });
    body = body
        .child(
            row()
                .w_full()
                .gap(10.).min_w(0.).flex_wrap()
                .child(metric(p, "Average score", avg, p.primary))
                .child(metric(p, "Previous 90 days", previous, p.secondary)),
        )
        .child(timeline(p, &rows, a, b));
    let spread = measure(
        rows.iter()
            .filter(|e| reliable(e))
            .map(|e| e.row().stability_f),
        "°F",
    );
    let overshoot = measure(
        rows.iter()
            .filter(|e| reliable(e))
            .filter_map(|e| e.index.overshoot),
        "°F",
    );
    let battery = measure(
        rows.iter()
            .filter_map(|e| e.index.battery_drop.map(f64::from)),
        " percentage points",
    );
    if detailed {
        body = body
            .child(text(format!(
                "Mean spread {spread} · Mean overshoot {overshoot}"
            )))
            .child(text(format!("Battery drop per session {battery}")));
    }
    if x.setting("awareness") == 1 {
        let days = rows
            .iter()
            .filter_map(|e| e.day)
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let minutes = rows
            .iter()
            .filter(|e| reliable(e))
            .map(|e| e.row().duration_s)
            .sum::<f64>()
            / 60.;
        body = body.child(text(format!(
            "Usage summary · {days} active days · {minutes:.1} recorded minutes with telemetry"
        )));
    }
    let group = ["Profile & curve", "Family", "Chamber"][x.setting("report_group").min(2) as usize];
    body = body.child(
        line()
            .child(label("Score breakdown", 15., 600., TEXT))
            .child(el().grow(1.))
            .child(crate::experience::choice(
                p,
                x,
                "report_group",
                "Group",
                &["Profile & curve", "Family", "Chamber"],
            )),
    );
    for name in ranked(&rows, group) {
        body = body.child(text(name));
    }
    if detailed {
        body = body.child(title(p, "Ratings & care")).child(text(
            "These are associations. Different profiles, durations and devices can affect results.",
        ));
        for msg in patterns(x, &rows) {
            body = body.child(text(msg));
        }
    }
    let versions = rows
        .iter()
        .filter_map(|e| e.index.version)
        .collect::<std::collections::BTreeSet<_>>();
    if versions.len() > 1 {
        body = body.child(text(
            "This report mixes score versions. Their weights differ.",
        ));
    }
    if !detailed {
        return body;
    }
    body = body.child(title(p, "Supporting sessions"));
    for e in rows.iter().take(3) {
        body = body.child(session_link(p, x, e));
    }
    body
}

pub(super) fn ask(p: Palette, s: &State) -> El {
    let x = &s.experience;
    let lab = &x.lab;
    let empty = TextEdit::new("");
    let q = lab.question.as_ref().unwrap_or(&empty);
    let mut prompts = line();
    for prompt in [
        "Best score this week",
        "Latest session",
        "Most stable this month",
        "Unusual overshoot",
        "How many sessions this month?",
    ] {
        prompts = prompts.child(chip(p, prompt).on_press(move |s: &mut State| {
            s.experience.lab.question = Some(TextEdit::new(prompt))
        }));
    }
    let mut body=card(p).key("ask-history").child(title(p,"Ask your history")).child(text("Search recorded session facts locally. Ask about scores, counts, recent sessions, stability and overshoot."))
        .child(row().w_full().gap(8.).center_y().child(input(p,q,true)).child(chip(p,"Clear").on_press(|s:&mut State|s.experience.lab.question=None))).child(prompts);
    let words = q.text.to_lowercase();
    if words.trim().is_empty() {
        return body;
    }
    let today = Local::now().date_naive();
    if words.contains("year")
        || words.contains("yesterday")
        || words.contains("today")
        || words.contains("days")
        || words.contains("weeks")
        || words.contains("months")
    {
        return body.child(text("Choose this week, last week, this month or last month. Library can filter a specific day."));
    }
    let period = if words.contains("month") {
        Some(range(today, true, u32::from(words.contains("last month"))))
    } else if words.contains("week") {
        Some(range(today, false, u32::from(words.contains("last week"))))
    } else {
        None
    };
    let mut rows: Vec<_> = lab
        .library
        .iter()
        .filter(|e| {
            e.day
                .is_some_and(|d| d <= today && period.is_none_or(|(a, b)| d >= a && d <= b))
        })
        .filter(|e| {
            (!words.contains("proxy") || e.row().family == dewpoint_core::fields::Family::Proxy)
                && (!words.contains("peak")
                    || e.row().family == dewpoint_core::fields::Family::Peak)
        })
        .collect();
    let query = if words.contains("how many") || words.contains("count") {
        0
    } else if words.contains("unusual") || words.contains("anomal") {
        1
    } else if words.contains("overshoot") {
        2
    } else if words.contains("stable") || words.contains("stability") {
        3
    } else if words.contains("best") || words.contains("highest") {
        4
    } else if words.contains("latest") || words.contains("recent") || words.contains("last session")
    {
        5
    } else if words.contains("average") || words.contains("mean") {
        if words.contains("target") {
            7
        } else if words.contains("temp") {
            8
        } else if words.contains("score") {
            6
        } else {
            return body.child(text("Specify average score, target or temperature."));
        }
    } else {
        return body.child(text(
            "I couldn't match that question. Try one of the examples above.",
        ));
    };
    let scope = period.map_or("All dated history".to_owned(), |(a, b)| {
        format!("{a} to {b}")
    });
    let total = rows.len();
    if (1..=3).contains(&query) {
        rows.retain(|e| reliable(e));
    }
    if query == 7 {
        rows.retain(|e| e.row().target_temp_f > 0. && e.row().target_temp_f.is_finite());
    }
    if query == 8 {
        rows.retain(|e| reliable(e) && e.row().avg_temp_f.is_finite());
    }
    if matches!(query, 4 | 6) {
        rows.retain(|e| score(e.row()).is_some());
    }
    let n = rows.len();
    body = body.child(text(format!("{scope} · {n} eligible of {total} sessions")));
    if n == 0 {
        return body.child(text("No matching evidence in saved history."));
    }
    rows.sort_by_cached_key(|e| {
        std::cmp::Reverse(chrono::DateTime::parse_from_rfc3339(&e.row().started_at).ok())
    });
    let answer = match query {
        0 => format!("{n} sessions recorded. Most recent matches below."),
        1 | 2 => {
            rows.sort_by(|a, b| {
                b.index
                    .overshoot
                    .unwrap_or_default()
                    .total_cmp(&a.index.overshoot.unwrap_or_default())
            });
            let high = rows[0].index.overshoot.unwrap_or_default();
            if query == 1 {
                if n < 5 {
                    return body.child(text("At least five traces with saved metrics are needed to check for unusual overshoot."));
                }
                let mid = rows[n / 2].index.overshoot.unwrap_or_default();
                let threshold = mid + 10.;
                rows.retain(|e| e.index.overshoot.is_some_and(|v| v > threshold));
                format!(
                    "{} above the review threshold of {threshold:.1}°F, set 10°F above the middle observation. This is a comparison, not a fault diagnosis.",
                    rows.len()
                )
            } else {
                format!("Largest recorded overshoot {high:.1}°F.")
            }
        }
        3 => {
            rows.sort_by(|a, b| a.row().stability_f.total_cmp(&b.row().stability_f));
            format!(
                "Smallest recorded spread {:.1}°F.",
                rows[0].row().stability_f
            )
        }
        4 => {
            rows.sort_by(|a, b| b.row().total.total_cmp(&a.row().total));
            format!("Highest saved score {:.1} points.", rows[0].row().total)
        }
        5 => "Latest dated session".into(),
        7 => format!(
            "Mean recorded target {}.",
            measure(rows.iter().map(|e| e.row().target_temp_f), "°F")
        ),
        8 => format!(
            "Mean of session temperatures {}.",
            measure(rows.iter().map(|e| e.row().avg_temp_f), "°F")
        ),
        _ => format!(
            "Average saved score {}.",
            measure(rows.iter().map(|e| e.row().total), " pts")
        ),
    };
    body = body.child(label(answer, 14., 550., p.primary).w_full().wrap());
    for e in rows.into_iter().take(if query == 5 { 1 } else { 5 }) {
        body = body.child(session_link(p, x, e));
    }
    body
}
