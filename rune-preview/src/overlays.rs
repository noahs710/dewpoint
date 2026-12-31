//! Native Rune visual content for the shell overlays; the shell owns focus and modal backdrop.
//! No device actions from view construction. This draft is read-only until explicit shell callbacks.
use crate::{DIM, MUTED, TEXT, ca, label, mono, palette::Palette, pill};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{El, ScrollSpec, col, el, row};
/// Regular glass for a transient functional layer, with an opaque fallback
/// for the explicit high-contrast preference. Clear/no-frost still transmits
/// the backdrop; it is not equivalent to reduce transparency.
fn sheet_opacity(glass: crate::glass_surface_candidate::Glass, high_contrast: bool) -> f32 {
    // The modal already has a neutral scrim; the sheet is transparent
    // in Clear and must not independently recreate an opaque plate.
    if high_contrast { 1. } else { glass.tint() }
}

pub(crate) fn sheet_panel(p: Palette) -> El {
    // Functional overlays need to separate their own text from the busy
    // content behind them. Use a small neutral frost, not a dark tinted slab.
    let optical = if !p.high_contrast && p.glass.sigma() < 8. {
        Palette { glass:p.glass.with_value(0,8), ..p }
    } else { p };
    crate::glass_surface_candidate::chrome(optical)
        .radius(20.)
        .fill(ca(p.chrome_surface(), sheet_opacity(p.glass, p.high_contrast)))
        .shadow(10., 34., ca(0x000000, 0.44))
}
#[derive(Clone, Copy)]
pub(crate) enum SheetAction { Primary, Secondary, Destructive }

/// A consistent modal button style. Preserve the actual admission and
/// dismissal handlers at the caller, and never focus disabled actions.
pub(crate) fn sheet_action(
    p: Palette, key: impl Into<String>, title: &str, emphasis: SheetAction, enabled: bool,
) -> El {
    let key: String = key.into();
    let accent = match emphasis { SheetAction::Destructive => 0xe76b78, _ => p.primary };
    let (fill, text) = if !enabled {
        (ca(0xffffff, 0.05), DIM)
    } else {
        match emphasis {
            SheetAction::Primary | SheetAction::Destructive =>
                (ca(accent, 1.), crate::palette::accent_foreground(accent)),
            SheetAction::Secondary => if p.high_contrast { (ca(0xffffff, 0.11), TEXT) }
                else { (p.inset_surface(), TEXT) },
        }
    };
    let prominent = matches!(emphasis, SheetAction::Primary | SheetAction::Destructive);
    let button = el().key(key).role("button").label(title.to_owned())
        .aria_disabled(!enabled).disabled(!enabled).focusable(enabled)
        .min_h(36.).px(13.).py(7.).center().radius(11.).fill(fill)
        .child(label(title, 13., 600., text).wrap().min_w(0.));
    // Static bevels only; prominence is expressed by the filled accent,
    // not by brighter hover flashes or changing geometry.
    let button = if enabled && !prominent && !p.high_contrast {
        let pearl = p.pearl();
        let light = p.glass.light();
        button.linear_gradient(2.3, [
                (0., ca(pearl, 0.065 + 0.045 * light)),
                (0.42, ca(pearl, 0.012)),
                (1., ca(0x000000, 0.0)),
            ])
            .border_linear_gradient(1., 2.25, [
                (0., ca(pearl, 0.20 + 0.12 * light)),
                (0.46, ca(pearl, 0.10)),
                (1., ca(pearl, 0.16 + 0.06 * light)),
            ])
    } else if enabled {
        button.border(1., ca(0xffffff, if p.high_contrast { 0.38 } else { 0.16 }))
    } else { button };
    crate::interactive_feedback(button, if prominent { accent } else { MUTED }, enabled)
}

/// No ornamental close button: the shell owns real dismissal.
pub(crate) fn sheet_title(name: &str, detail: &str) -> El {
    col().w_full().min_w(0.).gap(5.)
        .child(label(name, 20., 650., TEXT).role("heading").wrap_anywhere().min_w(0.))
        .child(label(detail, 13., 400., MUTED).w_full().wrap().min_w(0.))
}

pub(crate) fn sheet_separator() -> El { el().h(1.).w_full().fill(ca(0xffffff, 0.10)) }

/// Readable content rows under the functional glass layer.
pub(crate) fn sheet_list_row() -> El {
    row().w_full().min_w(0.).padding(10.).gap(10.).center_y()
        .radius(9.).fill(ca(0xffffff, 0.045))
}
fn cap(txt: &str) -> El {
    el().h(22.0)
        .px(7.0)
        .center()
        .radius(5.0)
        .fill(ca(0xffffff, 0.065))
        .border(1.0, ca(0xffffff, 0.12))
        .child(mono(txt, 10.0, MUTED))
}
fn shortcut(name: &str, caps: &[&str]) -> El {
    let mut keys = row().gap(4.0).center_y().flex_wrap();
    for k in caps {
        keys = keys.child(cap(k));
    }
    sheet_list_row().padding(8.).flex_wrap()
        .child(label(name, 13., 500., TEXT).grow(1.).min_w(0.).wrap())
        .child(keys)
}
pub fn shortcuts(_p: Palette) -> El {
    let mut nav = col()
        .gap(3.0)
        .child(label("NAVIGATION", 11.5, 600.0, MUTED));
    for (n, k) in [
        ("Command palette", &["Ctrl", "K"][..]),
        ("Switch pages", &["Ctrl", "1-8"]),
        ("Hands-Free / mute", &["Ctrl", "Shift", "M"]),
        ("HUD overlay", &["Ctrl", "Alt", "H"]),
        ("Shortcuts sheet", &["?"]),
        ("Close overlay", &["Esc"]),
    ] {
        nav = nav.child(shortcut(n, k));
    }
    let mut cmd = col()
        .gap(3.0)
        .child(label("COMMAND PALETTE", 11.5, 600.0, MUTED));
    for (n, k) in [
        ("Run selected command", &["Enter"][..]),
        ("Move selection", &["Up", "Down"]),
        ("Dismiss palette", &["Esc"]),
    ] {
        cmd = cmd.child(shortcut(n, k));
    }
    col().w(485.).padding(20.).gap(12.)
        .child(sheet_title("Keyboard shortcuts", "Shortcuts pause while typing."))
        .child(nav).child(sheet_separator()).child(cmd)
}
pub fn device_picker(p: Palette, s: &Snapshot) -> El {
    let scanning = s.scan.scanning;
    let mut list = col().gap(8.0).w_full().scroll(ScrollSpec::default());
    if s.scan.devices.is_empty() {
        let msg = if scanning {
            "Scanning…"
        } else if s.scan.last_scan.is_some() && !s.scan.bluetooth_on {
            "Bluetooth is off or no adapter was found."
        } else if s.scan.last_scan.is_some() {
            "No devices found. Check Bluetooth and try again."
        } else {
            "Scanning requires the live app."
        };
        list = list.child(label(msg, 13., 400., MUTED).wrap().role("status"));
    }
    for d in &s.scan.devices {
        let connected = s.connection.status == ConnStatus::Connected
            && s.connection.device_id.as_ref() == Some(&d.id);
        let mode = if connected {
            "Connected"
        } else if d.hint == "legacy" {
            "Legacy firmware"
        } else if d.hint == "carta" {
            "Read-only preview"
        } else if d.is_puffco {
            "Puffco"
        } else {
            "Bluetooth"
        };
        list = list.child(sheet_list_row().flex_wrap()
            .child(col().grow(1.).min_w(0.).gap(4.)
                .child(label(if d.name.is_empty() { "Unnamed device" } else { &d.name },
                    13.5, 600., TEXT).wrap_anywhere().min_w(0.))
                .child(mono(d.rssi.map(|r| format!("{r} dBm"))
                    .unwrap_or("RSSI unavailable".into()), 11., MUTED).wrap_anywhere()))
            .child(pill(mode, if connected { p.primary } else { DIM })));

    }
    let mut dialog = col()
        .w(530.0)
        .padding(20.0)
        .gap(12.0)
        .child(sheet_title("Connect a device", "Puffco controls · CARTA monitoring"))
        .child(
            row()
                .center_y()
                .child(label("Bluetooth LE scan", 11.5, 600.0, MUTED))
                .child(el().grow(1.0))
                .child(pill(if scanning { "Scanning..." } else { "Preview only" }, MUTED)),
        )
        .child(list);
    if let Some(e) = &s.scan.error {
        dialog = dialog.child(label(e, 12.5, 500., 0xf87171).wrap_anywhere().role("status"));
    }
    if s.connection.status == ConnStatus::Connecting || s.connection.status == ConnStatus::Error {
        dialog = dialog.child(label(&s.connection.detail, 12.5, 400.0, p.primary).wrap_anywhere().role("status"));
    }
    dialog
}

/// Search palette content. Shell owns the focused input and invokes only explicit local commands.
pub fn command_palette(p: Palette, navigation: &crate::navigation_model::Navigation) -> El {
    let commands = crate::navigation_model::filtered_commands(&navigation.query);
    let mut entries = col().gap(5.0).w_full().scroll(ScrollSpec::default());
    if commands.is_empty() {
        entries = entries.child(label("No matching commands.", 13., 400., MUTED).wrap());
    }
    for (i, entry) in commands.iter().enumerate() {
        let selected = i == navigation.selected;
        let mut item = row().min_h(36.).padding(9.).gap(8.).center_y()
            .w_full().min_w(0.).radius(8.)
            .fill(if selected { ca(p.primary, 0.15) } else { ca(0xffffff, 0.045) })
            .child(label(entry.title, 13.5, 550., TEXT).grow(1.).min_w(0.).wrap());
        if selected {
            item = item.child(label("Selected", 11., 600., p.primary)).child(cap("Enter"));
        }
        entries = entries.child(item);
    }
    col()
        .w(570.0)
        .padding(18.0)
        .gap(12.0)
        .child(sheet_title("Command palette", "Find a page or local application command."))
        .child(
            el().h(40.0)
                .px(10.0)
                .center_y()
                .radius(10.0)
                .fill(ca(0x000000, 0.2))
                .border(1.0, ca(p.primary, 0.40))
                .child(label(
                    if navigation.query.is_empty() {
                        "Search commands..."
                    } else {
                        navigation.query.as_str()
                    },
                    14.0,
                    500.0,
                    if navigation.query.is_empty() {
                        DIM
                    } else {
                        TEXT
                    },
                ).wrap_anywhere().min_w(0.)),
        )
        .child(entries)
        .child(
            row().w_full().flex_wrap()
                .gap(5.0)
                .child(cap("Up"))
                .child(cap("Down"))
                .child(label("Move selection", 11.0, 400.0, DIM))
                .child(el().grow(1.0))
                .child(cap("Esc"))
                .child(label("Close", 11.0, 400.0, DIM)),
        )
}

/// Real completed-session result; absent snapshot/record means no modal content.
fn result_button(
    p: Palette, title: &'static str, id: &str,
    choice: crate::result_overlay_model::ResultChoice,
) -> El {
    use crate::result_overlay_model::ResultChoice;
    let id = id.to_owned();
    let key = format!("result-{choice:?}");
    let button = match choice {
        ResultChoice::Nice => sheet_action(p, key, title, SheetAction::Primary, true),
        ResultChoice::Sessions | ResultChoice::Curves =>
            sheet_action(p, key, title, SheetAction::Secondary, true),
        ResultChoice::Close => crate::interactive_feedback(
            el().key(key).size(34., 34.).radius(8.).center()
                .role("button").label("Close session result").focusable(true)
                .help("Close session result")
                .child(label("×", 18., 500., MUTED).a11y_hidden()), MUTED, true),
    };
    button.on_press(move |state: &mut crate::State| state.result_choose(&id, choice))
}
pub fn session_result(p: Palette, s: &Snapshot, reveal:f64, max_width:f32, max_height:f32) -> Option<El> {
    let max_width = max_width.clamp(360.0, 648.0);
    let metric_w = ((max_width - 48.0 - 12.0) / 2.0).max(220.0);
    let result = s.last_result.as_ref()?;
    let measured = result.score.as_ref().is_some_and(|sc| sc.scoring_version >= 3);
    let thermal_grade = result.score.as_ref().and_then(|sc|
        crate::intelligence::thermal_grade(sc.scoring_version, sc.measurement));
    let grade = thermal_grade.map(|g| g.grade.to_string()).unwrap_or_else(|| result.grade().to_owned());
    let grade_color = match grade.as_str() {
        "S+" => p.primary,
        "S" => p.secondary,
        "A" => 0x7ddf9f,
        "B" => p.iris,
        "C" => 0xf6ca6f,
        "-" => MUTED,
        _ => 0xf87171,
    };
    let kind = if result.kind == dewpoint_core::scoring::SessionKind::Curve {
        "Heat curve"
    } else {
        "Profile"
    };
    let mut heading = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(5.0)
        .child(label(
            if thermal_grade.is_some() {
                "THERMAL SCORE"
            } else if measured {
                "THERMAL TELEMETRY"
            } else if grade == "-" {
                "SESSION SAVED"
            } else {
                "LEGACY SCORE"
            },
            10.5,
            600.0,
            grade_color,
        ))
        .child(label(result.display_title(), 23.0, 700.0, TEXT).min_w(0.0).wrap_anywhere())
        .child(
            label(
                if let Some(g) = thermal_grade {
                    format!("{} · {} · {:.1} / 100", crate::read_views::date_label(&result.started_at), kind, g.total)
                } else if measured {
                    format!("{} · {} · Recorded device data", crate::read_views::date_label(&result.started_at), kind)
                } else {
                    format!("{} · {} · Legacy {:.1} pts · +{} XP", crate::read_views::date_label(&result.started_at), kind, result.total()*reveal, result.xp())
                },
                12.5,
                400.0,
                MUTED,
            )
            .min_w(0.0)
            .wrap(),
        );
    let mut tags = row().gap(5.0).flex_wrap();
    for tag in result.tags() {
        tags = tags.child(pill(crate::intelligence::display_score_tag(tag), p.primary));
    }
    if !result.tags().is_empty() {
        heading = heading.child(tags);
    }
    let badge = el().key("result-grade-badge")
        .size(52., 52.)
        .radius(12.)
        .fill(ca(grade_color, 0.11))
        .border(1., ca(grade_color, 0.36))
        .center()
        .child(mono(grade.clone(), 24., grade_color).dim((0.3+0.7*reveal) as f32));
    // Close remains at the top when the result body needs scrolling.
    let mut top = row().w_full().min_w(0.).gap(9.).center_y();
    if !measured || thermal_grade.is_some() { top = top.child(badge); }
    let mut modal = sheet_panel(p).w(max_width).max_h(max_height).scroll(ScrollSpec::default()).padding(24.).gap(12.)
        .child(row().w_full().center_y()
            .child(label("Session result", 12., 600., MUTED).grow(1.).min_w(0.))
            .child(result_button(p, "Close", &result.id, crate::result_overlay_model::ResultChoice::Close)))
        .child(top.child(heading))
        .child(sheet_separator());
    if let Some(score) = &result.score {
        if measured {
            modal = modal.child(crate::bound_pages::history::measured_details(p, score.measurement.as_ref().filter(|_| score.scoring_version == 3)));
        } else {
        let metric = |name: &str, v: f64, max: f64, color: u32| {
            let value = if v.is_finite() {
                format!("{v:.1} / {max:.0}")
            } else {
                "Unavailable".into()
            };
            let fraction = if v.is_finite() {
                (v / max).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            col()
                .w(metric_w)
                .gap(6.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(label(name, 12.5, 500.0, MUTED).grow(1.).min_w(0.).wrap())
                        .child(mono(value, 11.5, TEXT)),
                )
                .child(
                    el().w_full()
                        .h(6.0)
                        .radius(3.0)
                        .fill(ca(0xffffff, 0.10))
                        .child(
                            el().w(metric_w * fraction)
                                .h(6.0)
                                .radius(3.0)
                                .fill(ca(color, 1.0)),
                        ),
                )
        };
        let v2 = score.scoring_version == 2;
        let metrics = if v2 {
            row()
                .gap(12.0)
                .w_full()
                .flex_wrap()
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Consistency", score.consistency, 45.0, p.primary))
                        .child(metric("Temp deficit", score.pull, 25.0, p.secondary))
                        .child(metric("Stability", score.stability, 5.0, 0x7ddf9f)),
                )
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Range points", score.extraction, 10.0, 0xff8dc7))
                        .child(metric("Elapsed points", score.completion, 10.0, p.iris))
                        .child(metric("Smoothness", score.smoothness, 5.0, 0xf6ca6f)),
                )
        } else {
            row()
                .gap(12.0)
                .w_full()
                .flex_wrap()
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Stability", score.stability, 30.0, p.secondary))
                        .child(metric("Range points", score.extraction, 15.0, p.primary))
                        .child(metric("Smoothness", score.smoothness, 10.0, 0xf6ca6f)),
                )
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Target tracking", score.precision, 30.0, 0x67e4ae))
                        .child(metric("Elapsed points", score.completion, 15.0, p.iris))
                        .child(mono(
                            format!(
                                "{:.0}°F avg · {:.1}°F error",
                                score.metrics.avg_temp_f, score.metrics.mean_abs_error_f
                            ),
                            11.0,
                            MUTED,
                        )),
                )
        };
        if v2 {
            modal = modal.child(
                label(
                    format!(
                        "{:.0}°F avg · {:.1}°F temp deficit · {:.0}% consistency",
                        score.metrics.avg_temp_f,
                        score.metrics.pull_f,
                        if dewpoint_core::scoring::CONSISTENCY_MAX > 0.0 {
                            score.consistency / dewpoint_core::scoring::CONSISTENCY_MAX * 100.0
                        } else {
                            0.0
                        }
                    ),
                    11.5,
                    400.0,
                    MUTED,
                )
                .min_w(0.0)
                .wrap(),
            );
        }
        modal = modal
            .child(el().h(8.0))
            .child(
                label(
                    crate::experience::comparison(&s.sessions, result),
                    11.5,
                    500.0,
                    p.secondary,
                )
                .min_w(0.0)
                .wrap(),
            )
            .child(metrics);
        if let Some(draw) = score.draw_estimate {
            modal = modal.child(
                label(
                    format!(
                        "Legacy thermal event estimate: {} events · {:.0}% consistency",
                        draw.events, draw.consistency_pct
                    ),
                    11.5,
                    400.0,
                    MUTED,
                )
                .min_w(0.0)
                .wrap(),
            );
        }
        modal = modal.child(el().h(5.0)).child(
            label(crate::intelligence::display_score_summary(score), 12.5, 400.0, MUTED)
                .min_w(0.0)
                .wrap(),
        );
        }
    }
    if !s.celebrations.is_empty() {
        let mut list = col().gap(6.0).child(label("UNLOCKED", 11.5, 600.0, MUTED));
        for a in &s.celebrations {
            list = list.child(
                sheet_list_row().dim((2.*reveal-1.).max(0.) as f32)
                    .gap(8.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(label(a.name.clone(), 13.5, 600.0, TEXT).min_w(0.0).wrap_anywhere())
                            .child(label(a.description.clone(), 12.0, 400.0, MUTED).min_w(0.0).wrap()),
                    ),
            );
        }
        modal = modal.child(list);
    }
    Some(modal.child(sheet_separator()).child(
        row().w_full().gap(8.).center_y().justify_end().flex_wrap()
            .child(result_button(p, "View Sessions", &result.id, crate::result_overlay_model::ResultChoice::Sessions))
            .child(result_button(p, "Open Heat Curve Studio", &result.id, crate::result_overlay_model::ResultChoice::Curves))
            .child(result_button(p, "Done", &result.id, crate::result_overlay_model::ResultChoice::Nice)),
    ))

}

#[cfg(test)]
mod result_modal_tests {
    use super::*;
    use dewpoint_core::snapshot::Snapshot;
    use rune::{ElementInfo, Env, Runtime};

    fn render_result(state: &crate::State, cx: &mut rune::Cx<crate::State>) -> El {
        let snap = state.bridge.snapshot();
        let (w, h) = cx.window_size();
        let content = session_result(
            crate::palette::THEMES[0],
            &snap,
            1.0,
            w,
            h,
        )
        .expect("scored result modal")
            .key("result-test-sheet");
        col().key("result-test-viewport").size(w, h).center().child(content)
    }

    fn under(elements: &[ElementInfo], mut idx: usize, ancestor: usize) -> bool {
        while let Some(parent) = elements[idx].parent {
            if parent == ancestor {
                return true;
            }
            idx = parent;
        }
        false
    }

    fn find_text<'a>(elements: &'a [ElementInfo], ancestor: usize, text: &str) -> &'a ElementInfo {
        elements
            .iter()
            .enumerate()
            .find(|(i, e)| under(elements, *i, ancestor) && e.text.as_deref() == Some(text))
            .unwrap_or_else(|| panic!("missing text {text:?}"))
            .1
    }

    #[test]
    fn regular_sheet_preserves_transmitted_backdrop_and_opaque_fallback() {
        use crate::glass_surface_candidate::Glass;
        let clear = sheet_opacity(Glass::from_levels([1, 0, 2]), false);
        let dense = sheet_opacity(Glass::from_levels([2, 2, 0]), false);
        assert_eq!(clear, 0.0);
        assert!(dense > clear && dense <= 0.51);
        assert_eq!(sheet_opacity(Glass::from_levels([0, 0, 2]), false), clear);
        assert_eq!(sheet_opacity(Glass::from_levels([0, 2, 0]), false), dense);
        assert_eq!(sheet_opacity(Glass::from_levels([0, 0, 2]), true), 1.);
        assert_eq!(sheet_opacity(Glass::from_levels([1, 2, 0]), true), 1.);
    }

    #[test]
    fn modal_action_roles_keep_disabled_unfocusable_and_cancel_explicit() {
        fn render(_: &crate::State, _: &mut rune::Cx<crate::State>) -> El {
            let p = crate::palette::THEMES[0];
            sheet_panel(p).w(340.).padding(20.).gap(8.)
                .child(sheet_title("Review", "Check details before continuing."))
                .child(row().w_full().gap(8.).justify_end().flex_wrap()
                    .child(sheet_action(p, "review-cancel", "Cancel", SheetAction::Secondary, true))
                    .child(sheet_action(p, "review-confirm", "Run Curve", SheetAction::Primary, false)))
        }
        let mut rt = Runtime::new(crate::State::default(), render, (360.,240.), Env::new(true,1.));
        rt.frame(0.);
        let elements = rt.elements();
        let cancel = elements.iter().find(|e| e.key.as_deref()==Some("review-cancel")).unwrap();
        let confirm = elements.iter().find(|e| e.key.as_deref()==Some("review-confirm")).unwrap();
        assert_eq!(cancel.role, "button");
        assert_eq!(cancel.label.as_deref(), Some("Cancel"));
        assert!(cancel.focusable && !cancel.disabled);
        assert_eq!(confirm.label.as_deref(), Some("Run Curve"));
        assert!(!confirm.focusable && confirm.disabled);
        assert!(cancel.rect[0] < confirm.rect[0]);
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }

    #[test]
    fn measured_result_uses_only_known_telemetry_and_no_score_or_xp() {
        let mut fixture = crate::scored_result_fixture::scored_result_fixture(Snapshot::default());
        let score=fixture.last_result.as_mut().unwrap().score.as_mut().unwrap();
        score.scoring_version=3;
        score.grade="-".into(); score.total=0.; score.xp=0; score.tags.clear();
        score.measurement=Some(dewpoint_core::scoring::MeasuredSessionQuality { target_tracking_pct:Some(82.), valid_samples:8, ..Default::default() });
        let state=crate::State::from_preview_snapshot(fixture);
        let mut rt=Runtime::new(state,render_result,(720.,520.),Env::new(true,1.));
        rt.frame(0.);
        let elements=rt.elements();
        let texts=elements.iter().filter_map(|e|e.text.as_deref()).collect::<Vec<_>>();
        assert!(texts.contains(&"THERMAL TELEMETRY") && texts.contains(&"Target tracking") && texts.contains(&"82%"));
        assert!(texts.contains(&"Unavailable"));
        assert!(!texts.iter().any(|t|t.contains(" pts")||t.contains("+0 XP")||*t=="Range points"||*t=="Elapsed points"));
        assert!(!elements.iter().any(|e|e.key.as_deref()==Some("result-grade-badge")));
    }
    #[test]
    fn qualified_thermal_result_shows_perfect_grade_without_xp() {
        use dewpoint_core::scoring::{MeasuredSessionQuality, ThermalGrade, ThermalLetterGrade};
        let mut fixture=crate::scored_result_fixture::scored_result_fixture(Snapshot::default());
        let score=fixture.last_result.as_mut().unwrap().score.as_mut().unwrap();
        score.scoring_version=3;score.grade="-".into();score.total=0.;score.xp=0;score.tags.clear();
        score.measurement=Some(MeasuredSessionQuality { target_tracking_pct:Some(100.), valid_samples:20, thermal_grade:Some(ThermalGrade {total:100., grade:ThermalLetterGrade::SPlus}), ..Default::default() });
        let mut rt=Runtime::new(crate::State::from_preview_snapshot(fixture),render_result,(720.,520.),Env::new(true,1.));
        rt.frame(0.);
        let elements=rt.elements();
        let texts=elements.iter().filter_map(|e|e.text.as_deref()).collect::<Vec<_>>();
        assert!(texts.contains(&"THERMAL SCORE") && texts.contains(&"S+") && texts.iter().any(|t|t.contains("100.0 / 100")));
        assert!(texts.contains(&"Letter grade for device temperature control."));
        assert!(texts.contains(&"Temperature tracking score after warm-up."));
        assert!(!texts.iter().any(|t|t.contains("not extraction or user skill") || t.contains("Temperature and timing only")));
        assert!(!texts.iter().any(|t|t.contains(" XP")||*t=="Range points"||*t=="Elapsed points"));
    }
    #[test]
    fn measured_result_explains_every_field_and_remains_scrollable_at_narrow_width() {
        use dewpoint_core::scoring::{MeasuredSessionQuality, ThermalGrade, ThermalLetterGrade};
        let mut fixture=crate::scored_result_fixture::scored_result_fixture(Snapshot::default());
        let score=fixture.last_result.as_mut().unwrap().score.as_mut().unwrap();
        score.scoring_version=3; score.grade="-".into(); score.total=0.; score.xp=0; score.tags.clear();
        score.measurement=Some(MeasuredSessionQuality {
            target_tracking_pct:Some(100.), coverage_pct:Some(100.), stability_f:Some(0.),
            mean_abs_error_f:Some(0.), observed_elapsed_s:Some(80.), planned_s:Some(80.),
            overshoot_f:Some(0.), avg_temp_f:Some(510.), valid_samples:20,
            thermal_grade:Some(ThermalGrade {total:100., grade:ThermalLetterGrade::SPlus}),
            ..Default::default()
        });
        let definitions=[
            ("Target tracking", "Readings within \u{00b1}10\u{00b0}F of the target."),
            ("Telemetry coverage", "Recorded portion of the measured window, excluding gaps."),
            ("Temperature spread", "How much the gap from the target varied."),
            ("Mean target error", "Average distance from the target temperature."),
            ("Observed time / plan", "Device timer compared with requested duration."),
            ("Peak overshoot", "Farthest above the target temperature."),
            ("Observed average", "Average of recorded chamber temperatures."),
            ("Valid samples", "Number of usable temperature readings."),
            ("Device thermal grade", "Letter grade for device temperature control."),
            ("Device thermal score", "Temperature tracking score after warm-up."),
        ];
        for size in [(720., 520.), (360., 240.)] {
            let mut rt=Runtime::new(crate::State::from_preview_snapshot(fixture.clone()),render_result,size,Env::new(true,1.));
            rt.frame(0.);
            let elements=rt.elements();
            let sheet_idx=elements.iter().position(|e|e.key.as_deref()==Some("result-test-sheet")).unwrap();
            let sheet=elements[sheet_idx].rect;
            for (name, description) in definitions {
                let heading=find_text(&elements,sheet_idx,name);
                let detail=find_text(&elements,sheet_idx,description);
                assert!(heading.rect[1] + heading.rect[3] <= detail.rect[1]+1., "{name} overlaps its description");
                for e in [heading,detail] {
                    assert!(e.rect[0] >= sheet[0]+23. && e.rect[0]+e.rect[2] <= sheet[0]+sheet[2]-23., "{size:?}: {name} overflows: {:?}", e.rect);
                    assert!(!e.text_cut && e.rect[3]>0.,"{size:?}: {name} cut: {:?}",e.rect);
                }
            }
            assert!(!elements.iter().filter_map(|e|e.text.as_deref()).any(|t|
                t.starts_with("Fun grade") || t.starts_with("Temperature and timing only") || t.starts_with("Tracking within")));
            rt.update(|_,tx|tx.scroll_to_bottom_instant("result-test-sheet"));
            rt.frame(0.);
            let elements=rt.elements();
            let done=elements.iter().find(|e|e.key.as_deref()==Some("result-Nice")).unwrap();
            assert!(done.visible[2]+1.>=done.rect[2] && done.visible[3]+1.>=done.rect[3], "Done not reachable at {size:?}: {:?}",done.visible);
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
    #[test]
    fn session_result_fits_and_keeps_metrics_and_buttons_reachable() {
        let fixture = crate::scored_result_fixture::scored_result_fixture(Snapshot::default());
        let v2_metrics = [
            "Consistency",
            "Temp deficit",
            "Stability",
            "Range points",
            "Elapsed points",
            "Smoothness",
        ];
        for size in [(720.0, 520.0), (360.0, 240.0)] {
            for version in [1u32, 2] {
                let mut snap = fixture.clone();
                if let Some(score) = snap.last_result.as_mut().and_then(|r| r.score.as_mut()) {
                    score.scoring_version = version;
                }
                let state = crate::State::from_preview_snapshot(snap);
                let mut rt = Runtime::new(state, render_result, size, Env::new(true, 1.0));
                rt.frame(0.0);
                let elements = rt.elements();
                let sheet_idx = elements
                    .iter()
                    .position(|e| e.key.as_deref() == Some("result-test-sheet"))
                    .expect("result sheet");
                let sheet = &elements[sheet_idx];
                assert_eq!(
                    sheet.scroll_axes,
                    [false, true],
                    "v{version} {size:?}: result sheet scrolls vertically"
                );
                assert!(sheet.clips, "v{version} {size:?}: result sheet clips its scroll viewport");
                assert!(
                    sheet.rect[0] >= 0.0
                        && sheet.rect[0] + sheet.rect[2] <= size.0 + 1.0
                        && sheet.rect[1] >= 0.0
                        && sheet.rect[1] + sheet.rect[3] <= size.1 + 1.0,
                    "v{version} {size:?}: sheet overflows passed max size: {:?}",
                    sheet.rect
                );
                let content_left = sheet.rect[0] + 24.0;
                let content_right = sheet.rect[0] + sheet.rect[2] - 24.0;
                for (i, e) in elements.iter().enumerate() {
                    if !under(&elements, i, sheet_idx) {
                        continue;
                    }
                    assert!(
                        e.rect.into_iter().all(f32::is_finite),
                        "v{version} {size:?}: nonfinite element {:?}",
                        e.key
                    );
                    if e.rect[2] > 0.0 {
                        assert!(
                            e.rect[0] >= content_left - 1.0
                                && e.rect[0] + e.rect[2] <= content_right + 1.0,
                            "v{version} {size:?}: horizontal overflow {:?} text={:?} rect={:?} content=[{content_left}, {content_right}]",
                            e.key,
                            e.text,
                            e.rect
                        );
                    }
                    if let Some(text_size) = e.text_size {
                        assert!(
                            text_size[0] <= e.rect[2] + 1.0,
                            "v{version} {size:?}: text overflows its box {:?} {:?} text_size={:?} rect={:?}",
                            e.key,
                            e.text,
                            text_size,
                            e.rect
                        );
                    }
                }
                let metric_names: &[&str] = if version == 2 {
                    &v2_metrics
                } else {
                    &["Stability", "Range points", "Smoothness", "Target tracking", "Elapsed points"]
                };
                for name in metric_names {
                    let e = find_text(&elements, sheet_idx, name);
                    assert!(
                        e.rect[2] > 0.0 && e.rect[3] > 0.0 && !e.text_cut,
                        "v{version} {size:?}: metric {name} unreadable: {:?}",
                        e.rect
                    );
                }
                for key in ["result-Close", "result-Nice", "result-Sessions", "result-Curves"] {
                    let e = elements
                        .iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .unwrap_or_else(|| panic!("v{version} {size:?}: missing button {key}"));
                    assert_eq!(e.role, "button", "v{version} {size:?}: {key} role");
                    assert!(
                        e.label.is_some() && e.focusable,
                        "v{version} {size:?}: {key} not accessible"
                    );
                    assert!(
                        e.rect[2] > 0.0 && e.rect[3] > 0.0,
                        "v{version} {size:?}: {key} not laid out"
                    );
                }
                let close = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some("result-Close"))
                    .unwrap();
                assert!(
                    close.visible[2] > 0.0 && close.visible[3] > 0.0,
                    "v{version} {size:?}: close button clipped at top: rect={:?} visible={:?}",
                    close.rect,
                    close.visible
                );
                // Bottom actions are reachable by scrolling the result sheet itself.
                let sheet_rect = sheet.rect;
                drop(elements);
                rt.update(|_, tx| tx.scroll_to_bottom_instant("result-test-sheet"));
                rt.frame(0.0);
                let elements = rt.elements();
                for key in ["result-Nice", "result-Sessions", "result-Curves"] {
                    let e = elements
                        .iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .unwrap();
                    assert!(
                        e.visible[2] + 1.0 >= e.rect[2]
                            && e.visible[3] + 1.0 >= e.rect[3]
                            && e.rect[1] >= sheet_rect[1] - 1.0
                            && e.rect[1] + e.rect[3] <= sheet_rect[1] + sheet_rect[3] + 1.0,
                        "v{version} {size:?}: {key} not reachable after scroll: rect={:?} visible={:?} sheet={:?}",
                        e.rect,
                        e.visible,
                        sheet_rect
                    );
                }
                rt.try_click("result-Nice")
                    .unwrap_or_else(|e| panic!("v{version} {size:?}: Nice not clickable: {e}"));
            }
        }
    }
}
