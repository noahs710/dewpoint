use super::PageFeedback;
use crate::{
    MUTED, Palette, State, TEXT, c, ca, experience::Experience, intelligence, label, mono, panel,
    read_views, tile,
};
use dewpoint_core::snapshot::{ConnStatus, SessionSummary};
use rune::{Drag, El, Key, Path, Shape, Tx, col, el, row};
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub(crate) struct Sample {
    seconds: f32,
    last: Option<Instant>,
}

impl Sample {
    pub(crate) fn pause(&mut self) {
        self.last = None;
    }

    fn seek(&mut self, seconds: f32) {
        self.seconds = seconds.clamp(0., 60.);
        self.pause();
    }
}

pub(crate) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let sample = &mut s.experience.sample;
    let Some(last) = sample.last else {
        return false;
    };
    let snap = s.bridge.snapshot();
    let showing = match s.page {
        0 => {
            snap.connection.status != ConnStatus::Connected
                && !snap.carta.as_ref().is_some_and(|c| c.connected)
        }
        4 => s.experience.lab.tab == intelligence::Tab::Recent,
        _ => false,
    };
    if !showing
        || !snap.sessions.is_empty()
        || s.navigation.overlay != crate::navigation_model::Overlay::None
    {
        sample.pause();
        return true;
    }
    let now = Instant::now();
    sample.seconds += now.saturating_duration_since(last).as_secs_f32() * 4.;
    if sample.seconds >= 60. {
        sample.seek(60.);
    } else {
        sample.last = Some(now);
        tx.wake_after(Duration::from_millis(50));
    }
    true
}

fn temperature(t: f32) -> f32 {
    let warm = (t / 14.).clamp(0., 1.);
    let dip = |center: f32| (-((t - center) / 1.75).powi(2)).exp();
    let plateau = 402. + 5. * t.sin() - 49. * dip(23.) - 32. * dip(36.);
    76. + warm * warm * (3. - 2. * warm) * plateau * (-(t - 44.).max(0.) / 10.).exp()
}

fn trace(p: Palette, seconds: f32, w: f32, h: f32) -> Shape {
    let x = |t: f32| 10. + (w - 20.) * t / 60.;
    let y = |t: f32| h - 10. - (h - 20.) * (temperature(t) - 70.) / 425.;
    let mut shape = Shape::new();
    for i in 0..=4 {
        let at = x(15. * i as f32);
        shape = shape.stroke(vec![[at, 8.], [at, h - 6.]], 1., ca(p.pearl(), 0.12));
    }
    for (start, end, color) in [(0, 14, p.iris), (14, 44, p.primary), (44, 60, p.secondary)] {
        let line: Vec<_> = (start * 4..=end * 4)
            .map(|i| {
                let t = i as f32 / 4.;
                [x(t), y(t)]
            })
            .collect();
        let mut area = line.clone();
        area.extend([[x(end as f32), h - 6.], [x(start as f32), h - 6.]]);
        shape = shape
            .fill_path(&Path::new().polygon(area), ca(color, 0.095))
            .stroke(line.clone(), 7., ca(color, 0.075))
            .stroke(line, 2.35, c(color));
    }
    let point = [x(seconds), y(seconds)];
    shape = shape.stroke(vec![[point[0], 3.], [point[0], h - 3.]], 1., ca(TEXT, 0.75));
    for (radius, color) in [(9., ca(TEXT, 0.22)), (6., c(p.base)), (4., c(TEXT))] {
        shape = shape.fill_path(
            &Path::new().polygon(crate::session_replay::disc(point, radius)),
            color,
        );
    }
    shape.view_box(w, h)
}

pub(super) fn sample(p: Palette, sample: &Sample, width: f32, compact: bool) -> El {
    let pad = if compact { 12. } else { 20. };
    let w = (width - pad * 2.).max(100.);
    let h = if compact { 76. } else { 134. };
    let t = sample.seconds;
    let playing = sample.last.is_some();
    let value = format!(
        "{}   {:.0}°F",
        read_views::duration_label(t as f64),
        temperature(t)
    );
    let play = row()
        .key("sample-play")
        .role("button")
        .label(if playing {
            "Pause sample replay"
        } else {
            "Play sample replay"
        })
        .focusable(true)
        .center()
        .gap(6.)
        .h(34.)
        .px(12.)
        .radius(17.)
        .fill(p.inset_surface())
        .with_feedback(p.secondary, true)
        .on_press(|s: &mut State, tx: &mut Tx| {
            let sample = &mut s.experience.sample;
            if sample.last.is_some() {
                sample.pause();
            } else {
                if sample.seconds >= 60. {
                    sample.seek(0.);
                }
                sample.last = Some(Instant::now());
                tx.wake_after(Duration::from_millis(50));
            }
        })
        .child(label(
            if playing { "Pause" } else { "Play" },
            13.,
            600.,
            p.secondary,
        ))
        .child(label("4×", 11., 600., p.secondary));
    let plot = el()
        .key("sample-timeline")
        .role("slider")
        .label(format!(
            "Sample temperature, {t:.0} of 60 seconds, {:.0} degrees Fahrenheit",
            temperature(t)
        ))
        .help("Drag or use arrow keys to seek")
        .focusable(true)
        .no_window_drag()
        .w_full()
        .h(h)
        .radius(8.)
        .cursor(rune::Cursor::Grab)
        .focus_ring(2., 1., c(p.secondary))
        .hover_fill(ca(0xffffff, 0.04))
        .shape(trace(p, t, w, h))
        .on_key(|s: &mut State, e: &rune::KeyEvent, tx: &mut Tx| {
            if e.mods != rune::Mods::NONE {
                return false;
            }
            let sample = &mut s.experience.sample;
            let next = match e.key {
                Key::Home => 0.,
                Key::End => 60.,
                Key::Left => sample.seconds - 1.,
                Key::Right => sample.seconds + 1.,
                _ => return false,
            };
            sample.seek(next);
            tx.instant();
            true
        })
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if !d.cancelled() && d.x.is_finite() && d.w > 20. {
                s.experience.sample.seek(60. * (d.x - 10.) / (d.w - 20.));
                tx.instant();
            }
        });
    let mut scale = row().w_full().justify_between();
    for time in ["0:00", "0:15", "0:30", "0:45", "1:00"] {
        scale = scale.child(mono(time, 11., MUTED));
    }
    let mut card = panel(p)
        .key("sample-card")
        .w_full()
        .min_w(0.)
        .padding(pad)
        .gap(if compact { 4. } else { 10. })
        .child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(12.)
                .child(label("Sample replay", if compact { 15. } else { 18. }, 650., TEXT).grow(1.))
                .child(mono(value, 14., TEXT).key("sample-readout"))
                .child(play),
        )
        .child(col().gap(2.).w_full().child(plot).child(scale));
    if !compact {
        let mut phases = row().w_full().gap(8.);
        for (name, seconds, color, selected) in [
            ("Warm-up", 8., p.iris, t < 14.),
            ("Active", 30., p.primary, (14.0..44.0).contains(&t)),
            ("Cooling", 52., p.secondary, t >= 44.),
        ] {
            phases = phases.child(
                row()
                    .key(format!("sample-{name}"))
                    .role("button")
                    .label(name)
                    .checked(selected)
                    .focusable(true)
                    .h(34.)
                    .grow(1.)
                    .flex_basis(0.)
                    .gap(7.)
                    .center()
                    .radius(9.)
                    .fill(ca(0xffffff, if selected { 0.11 } else { 0.035 }))
                    .with_feedback(color, true)
                    .on_press(move |s: &mut State| s.experience.sample.seek(seconds))
                    .child(el().size(7., 7.).radius(3.5).fill(c(color)))
                    .child(label(name, 12., 600., if selected { color } else { MUTED })),
            );
        }
        card = card.child(phases);
    }
    card
}

fn recent(p: Palette, sessions: &[SessionSummary], x: &Experience, compact: bool) -> El {
    let filter = x.profile()["history_device"].as_str().unwrap_or("");
    let matches =
        |r: &&SessionSummary| filter.is_empty() || super::history::device_label(r) == filter;
    let mut records = sessions.iter().filter(matches).peekable();
    let filtered = !filter.is_empty() && records.peek().is_some();
    let mut list = panel(p)
        .w_full()
        .min_w(0.)
        .grow(1.)
        .padding(if compact { 12. } else { 16. })
        .gap(4.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.)
                .px(8.)
                .py(4.)
                .child(label(
                    if compact {
                        "Last session"
                    } else {
                        "Recent sessions"
                    },
                    16.,
                    650.,
                    TEXT,
                ))
                .child(
                    label(if filtered { filter } else { "" }, 12., 500., MUTED)
                        .grow(1.)
                        .min_w(0.)
                        .truncate(),
                ),
        );
    for index in 0..if compact { 1 } else { 3 } {
        let Some(session) = (if filtered {
            records.next()
        } else {
            sessions.get(index)
        }) else {
            break;
        };
        let id = session.id.clone();
        let target = if session.target_temp_f.is_finite() && session.target_temp_f > 0. {
            format!("Target {:.0}°F", session.target_temp_f)
        } else {
            String::new()
        };
        let duration = read_views::duration_label(session.duration_s);
        let date = read_views::date_label(&session.started_at);
        let key = if index == 0 {
            "landing-open-latest".to_owned()
        } else {
            format!("landing-recent-{index}")
        };
        list = list.child(
            row()
                .key(key)
                .role("button")
                .label(format!(
                    "Open {} · {date} · {target} · {duration}",
                    session.title
                ))
                .focusable(true)
                .w_full()
                .min_w(0.)
                .min_h(60.)
                .px(9.)
                .gap(12.)
                .center_y()
                .radius(10.)
                .with_feedback(p.secondary, true)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.page(4);
                    intelligence::route(s, intelligence::Tab::Recent, tx);
                    s.history_filter = read_views::SessionFilter::All;
                    if s.bridge.snapshot().sessions.iter().any(|r| r.id == id) {
                        s.select_history_record(&id);
                    }
                    tx.scroll_to_instant("history-record-list", 0., 0.);
                    super::history::reveal_detail(tx);
                })
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(4.)
                        .child(label(&session.title, 15., 600., TEXT).w_full().truncate())
                        .child(
                            label(
                                format!("{}  ·  {date}", session.family.label()),
                                12.,
                                450.,
                                MUTED,
                            )
                            .w_full()
                            .truncate(),
                        ),
                )
                .child(label(target, 12., 500., MUTED))
                .child(mono(duration, 14., p.secondary))
                .child(label("›", 20., 500., MUTED)),
        );
    }
    list
}

pub(super) fn workspace(
    p: Palette,
    sessions: &[SessionSummary],
    x: &Experience,
    width: f32,
    short: bool,
) -> El {
    let compact = width < 810. || short;
    let gap = if compact { 10. } else { 16. };
    let side = (width * 0.33).clamp(258., 380.);
    let main = if compact { width } else { width - side - gap };
    let content = if sessions.is_empty() {
        sample(p, &x.sample, main, compact)
    } else {
        recent(p, sessions, x, compact)
    };
    let mut links = if compact {
        row().w_full().gap(8.)
    } else {
        panel(p).w(side).padding(12.).justify_between()
    };
    for (page, title, color) in [
        (1, "Heat curves", p.iris),
        (3, "Mood lights", p.primary),
        (4, "History", p.secondary),
    ] {
        let mut action = row()
            .key(format!("landing-feature-{page}"))
            .role("button")
            .label(title)
            .focusable(true)
            .min_w(0.)
            .gap(10.)
            .center_y()
            .px(12.)
            .radius(11.)
            .with_feedback(color, true)
            .on_press(move |s: &mut State| s.page(page))
            .child(tile(
                crate::NAV[page].2,
                color,
                if compact { 28. } else { 36. },
            ))
            .child(label(title, 13., 600., TEXT).grow(1.).min_w(0.).wrap());
        if compact {
            action = action
                .grow(1.)
                .flex_basis(0.)
                .min_h(46.)
                .fill(p.inset_surface());
        } else {
            action = action
                .grow(1.)
                .min_h(56.)
                .child(label("›", 20., 500., MUTED));
        }
        links = links.child(action);
    }
    if compact {
        col().w_full().gap(gap).child(content).child(links)
    } else {
        row()
            .w_full()
            .gap(gap)
            .child(col().w(main).min_w(0.).child(content))
            .child(links)
    }
}
