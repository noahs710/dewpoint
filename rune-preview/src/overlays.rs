//! Native Rune visual content for the shell overlays; the shell owns focus and modal backdrop.
//! No device actions from view construction. This draft is read-only until explicit shell callbacks.
use crate::{DIM, MUTED, TEXT, ca, label, mono, palette::Palette, panel, pill, tile};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use rune::{El, ScrollSpec, col, el, row};
// Source sheet_frame(24): opaque dark frosted modal, not ordinary 23-alpha content glass.
fn sheet_panel() -> El {
    col()
        .radius(28.0)
        .fill(ca(0x151627, 240.0 / 255.0))
        .border(1.0, ca(0xffffff, 0.14))
        .shadow(24.0, 72.0, ca(0x000000, 190.0 / 255.0))
}
fn title(p: Palette, icon: &'static str, name: &'static str, detail: &'static str) -> El {
    row()
        .center_y()
        .gap(12.0)
        .w_full()
        .child(tile(icon, p.primary, 42.0))
        .child(
            col()
                .gap(3.0)
                .grow(1.0)
                .child(label(name, 20.0, 600.0, TEXT))
                .child(label(detail, 12.5, 400.0, MUTED)),
        )
        .child(pill("×", DIM))
}
fn cap(txt: &str) -> El {
    el().h(22.0)
        .px(7.0)
        .center()
        .radius(7.0)
        .fill(ca(0xffffff, 0.10))
        .border(1.0, ca(0xffffff, 0.16))
        .child(mono(txt, 10.0, MUTED))
}
fn shortcut(p: Palette, name: &str, caps: &[&str]) -> El {
    let mut keys = row().gap(5.0).center_y();
    for k in caps {
        keys = keys.child(cap(k));
    }
    row()
        .h(36.0)
        .center_y()
        .gap(10.0)
        .child(tile("•", p.primary, 27.0))
        .child(label(name, 13.0, 500.0, TEXT))
        .child(el().grow(1.0))
        .child(keys)
}
pub fn shortcuts(p: Palette) -> El {
    let mut nav = col()
        .gap(3.0)
        .child(label("NAVIGATION", 11.5, 600.0, MUTED));
    for (n, k) in [
        ("Command palette", &["Ctrl", "K"][..]),
        ("Switch pages", &["Ctrl", "1-8"]),
        ("HUD overlay", &["Ctrl", "Alt", "H"]),
        ("Shortcuts sheet", &["?"]),
        ("Close overlay", &["Esc"]),
    ] {
        nav = nav.child(shortcut(p, n, k));
    }
    let mut cmd = col()
        .gap(3.0)
        .child(label("COMMAND PALETTE", 11.5, 600.0, MUTED));
    for (n, k) in [
        ("Run selected command", &["Enter"][..]),
        ("Move selection", &["Up", "Down"]),
        ("Dismiss palette", &["Esc"]),
    ] {
        cmd = cmd.child(shortcut(p, n, k));
    }
    sheet_panel().w(485.0).padding(20.0).gap(14.0).child(title(p,"⌨","Keyboard shortcuts","Move around Dewpoint without leaving the keyboard.")).child(nav).child(cmd).child(label("On macOS use Cmd instead of Ctrl. Shortcuts pause while you are typing in a text field.",11.0,400.0,DIM))
}
pub fn device_picker(p: Palette, s: &Snapshot) -> El {
    let scanning = s.scan.scanning;
    let mut list = col().gap(8.0).w_full().scroll(ScrollSpec::default());
    if s.scan.devices.is_empty() {
        let msg = if scanning {
            "Scanning for nearby Bluetooth LE devices..."
        } else if s.scan.last_scan.is_some() && !s.scan.bluetooth_on {
            "Bluetooth is off or no adapter was found."
        } else if s.scan.last_scan.is_some() {
            "No devices found. Check Bluetooth and try again."
        } else {
            "Press Scan to find compatible nearby devices."
        };
        list = list.child(label(msg, 12.5, 400.0, MUTED));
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
        list = list.child(
            panel(p).padding(10.0).child(
                row()
                    .center_y()
                    .gap(8.0)
                    .child(tile(
                        "◉",
                        if d.is_puffco || d.hint == "carta" {
                            p.primary
                        } else {
                            DIM
                        },
                        34.0,
                    ))
                    .child(
                        col()
                            .grow(1.0)
                            .gap(3.0)
                            .child(label(
                                if d.name.is_empty() {
                                    "Unnamed device"
                                } else {
                                    &d.name
                                },
                                13.5,
                                600.0,
                                TEXT,
                            ))
                            .child(mono(
                                d.rssi
                                    .map(|r| format!("{r} dBm"))
                                    .unwrap_or("RSSI unavailable".into()),
                                10.5,
                                MUTED,
                            )),
                    )
                    .child(pill(mode, if connected { p.primary } else { DIM })),
            ),
        );
    }
    let mut dialog = sheet_panel()
        .w(530.0)
        .padding(20.0)
        .gap(12.0)
        .child(title(
            p,
            "◉",
            "Connect a device",
            "Puffco or CARTA compatibility preview.",
        ))
        .child(
            row()
                .center_y()
                .child(label("Bluetooth LE scan", 11.5, 600.0, MUTED))
                .child(el().grow(1.0))
                .child(pill(
                    if scanning { "Scanning..." } else { "Scan" },
                    p.primary,
                )),
        )
        .child(list);
    if let Some(e) = &s.scan.error {
        dialog = dialog.child(label(e, 12.5, 400.0, 0xf87171));
    }
    if s.connection.status == ConnStatus::Connecting || s.connection.status == ConnStatus::Error {
        dialog = dialog.child(label(&s.connection.detail, 12.5, 400.0, p.primary));
    }
    dialog
}

/// Search palette content. Shell owns the focused input and invokes only explicit local commands.
pub fn command_palette(p: Palette, navigation: &crate::navigation_model::Navigation) -> El {
    let commands = crate::navigation_model::filtered_commands(&navigation.query);
    let mut entries = col().gap(5.0).w_full().scroll(ScrollSpec::default());
    if commands.is_empty() {
        entries = entries.child(label("No matching commands", 12.5, 400.0, MUTED));
    }
    for (i, entry) in commands.iter().enumerate() {
        let selected = i == navigation.selected;
        let mut item = row()
            .h(42.0)
            .px(10.0)
            .gap(9.0)
            .center_y()
            .w_full()
            .radius(10.0)
            .fill(if selected {
                ca(p.primary, 0.16)
            } else {
                ca(p.tint, 0.06)
            })
            .child(tile("⌘", if selected { p.primary } else { DIM }, 29.0))
            .child(label(
                entry.title,
                13.5,
                600.0,
                if selected { p.primary } else { TEXT },
            ))
            .child(el().grow(1.0));
        if selected {
            item = item.child(cap("Enter"));
        }
        entries = entries.child(item);
    }
    sheet_panel()
        .w(570.0)
        .padding(18.0)
        .gap(12.0)
        .child(title(
            p,
            "⌕",
            "Command palette",
            "Find a page or local application command.",
        ))
        .child(
            el().h(40.0)
                .px(10.0)
                .center_y()
                .radius(10.0)
                .fill(ca(p.tint, 0.10))
                .border(1.0, ca(p.primary, 0.24))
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
                )),
        )
        .child(entries)
        .child(
            row()
                .gap(5.0)
                .child(cap("↑"))
                .child(cap("↓"))
                .child(label("Move selection", 11.0, 400.0, DIM))
                .child(el().grow(1.0))
                .child(cap("Esc"))
                .child(label("Close", 11.0, 400.0, DIM)),
        )
}

/// Real completed-session result; absent snapshot/record means no modal content.
fn result_button(
    title: &'static str,
    color: u32,
    id: &str,
    choice: crate::result_overlay_model::ResultChoice,
) -> El {
    use crate::result_overlay_model::ResultChoice;
    let id = id.to_owned();
    let button = match choice {
        ResultChoice::Nice => el()
            .w(180.0)
            .h(40.0)
            .radius(20.0)
            .center()
            .fill(crate::c(color))
            .border(1.0, ca(0xffffff, 0.22))
            .child(label(title, 13.5, 600.0, 0x101507)),
        ResultChoice::Sessions => el()
            .w(146.0)
            .h(40.0)
            .radius(20.0)
            .center()
            .fill(ca(0xffffff, 0.07))
            .border(1.0, ca(0xffffff, 0.15))
            .child(label(title, 13.5, 600.0, TEXT)),
        ResultChoice::Curves => el()
            .w(178.0)
            .h(40.0)
            .radius(20.0)
            .center()
            .child(label(title, 13.5, 600.0, MUTED)),
        ResultChoice::Close => el()
            .size(34.0, 32.0)
            .radius(12.0)
            .center()
            .child(label(title, 14.0, 500.0, MUTED)),
    };
    button
        .key(format!("result-{choice:?}"))
        .role("button")
        .label(title)
        .focusable(true)
        .hover(ca(color, 0.25))
        .on_press(move |state: &mut crate::State| state.result_choose(&id, choice))
}
pub fn session_result(p: Palette, s: &Snapshot, reveal:f64) -> Option<El> {
    let result = s.last_result.as_ref()?;
    let grade = result.grade();
    let grade_color = match grade {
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
        .gap(5.0)
        .child(label(
            if grade == "-" {
                "SESSION SAVED"
            } else {
                "SESSION SCORE"
            },
            10.5,
            600.0,
            grade_color,
        ))
        .child(label(result.display_title(), 23.0, 700.0, TEXT))
        .child(label(
            format!(
                "{} · {} · {:.1} pts · +{} XP",
                crate::read_views::date_label(&result.started_at),
                kind,
                result.total()*reveal,
                result.xp()
            ),
            12.5,
            400.0,
            MUTED,
        ));
    let mut tags = row().gap(5.0);
    for tag in result.tags() {
        tags = tags.child(pill(tag.clone(), p.primary));
    }
    heading = heading.child(tags);
    let badge = el()
        .size(104.0, 104.0)
        .radius(52.0)
        .fill(ca(grade_color, 0.10))
        .border(3.0, ca(grade_color, 0.95))
        .center()
        .child(mono(grade, 38.0, grade_color).dim((0.3+0.7*reveal) as f32));
    let mut modal = sheet_panel().w(648.0).padding(24.0).gap(14.0).child(
        row()
            .gap(11.0)
            .center_y()
            .child(badge)
            .child(heading)
            .child(result_button(
                "×",
                DIM,
                &result.id,
                crate::result_overlay_model::ResultChoice::Close,
            )),
    );
    if let Some(score) = &result.score {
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
                .w(294.0)
                .gap(12.0)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .child(label(name, 12.5, 500.0, MUTED))
                        .child(el().grow(1.0))
                        .child(mono(value, 11.5, TEXT)),
                )
                .child(
                    el().w_full()
                        .h(6.0)
                        .radius(3.0)
                        .fill(ca(0xffffff, 0.10))
                        .child(
                            el().w(294.0 * fraction)
                                .h(6.0)
                                .radius(3.0)
                                .fill(ca(color, 1.0)),
                        ),
                )
        };
        let v2 = score.scoring_version >= 2;
        let metrics = if v2 {
            row()
                .gap(12.0)
                .w_full()
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Consistency", score.consistency, 45.0, p.primary))
                        .child(metric("Cloud pull", score.pull, 25.0, p.secondary))
                        .child(metric("Stability", score.stability, 5.0, 0x7ddf9f)),
                )
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Extraction", score.extraction, 10.0, 0xff8dc7))
                        .child(metric("Completion", score.completion, 10.0, p.iris))
                        .child(metric("Smoothness", score.smoothness, 5.0, 0xf6ca6f)),
                )
        } else {
            row()
                .gap(12.0)
                .w_full()
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Stability", score.stability, 30.0, p.secondary))
                        .child(metric("Extraction", score.extraction, 15.0, p.primary))
                        .child(metric("Smoothness", score.smoothness, 10.0, 0xf6ca6f)),
                )
                .child(
                    col()
                        .gap(20.0)
                        .child(metric("Precision", score.precision, 30.0, 0x67e4ae))
                        .child(metric("Completion", score.completion, 15.0, p.iris))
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
            modal = modal.child(label(
                format!(
                    "{:.0}°F avg · {:.1}°F pull dip · {:.0}% consistency",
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
            ));
        }
        modal = modal
            .child(el().h(8.0))
            .child(label(
                crate::experience::comparison(&s.sessions, result),
                11.5,
                500.0,
                p.secondary,
            ))
            .child(metrics);
        if let Some(draw) = score.draw_estimate {
            modal = modal.child(label(
                format!(
                    "Draw estimate: {} detected events · {:.0}% consistency",
                    draw.events, draw.consistency_pct
                ),
                11.5,
                400.0,
                MUTED,
            ));
        }
        modal = modal
            .child(el().h(5.0))
            .child(label(score.summary.clone(), 12.5, 400.0, MUTED));
    }
    if !s.celebrations.is_empty() {
        let mut list = col().gap(6.0).child(label("UNLOCKED", 11.5, 600.0, MUTED));
        for a in &s.celebrations {
            list = list.child(
                row().dim((2.*reveal-1.).max(0.) as f32)
                    .gap(8.0)
                    .center_y()
                    .child(tile("★", p.primary, 28.0))
                    .child(
                        col()
                            .grow(1.0)
                            .gap(2.0)
                            .child(label(a.name.clone(), 13.5, 600.0, TEXT))
                            .child(label(a.description.clone(), 12.0, 400.0, MUTED)),
                    ),
            );
        }
        modal = modal.child(list);
    }
    Some(
        modal.child(
            row()
                .gap(8.0)
                .center_y()
                .child(result_button(
                    "Nice",
                    p.primary,
                    &result.id,
                    crate::result_overlay_model::ResultChoice::Nice,
                ))
                .child(result_button(
                    "View in Sessions",
                    DIM,
                    &result.id,
                    crate::result_overlay_model::ResultChoice::Sessions,
                ))
                .child(result_button(
                    "Open Heat Curve Studio",
                    DIM,
                    &result.id,
                    crate::result_overlay_model::ResultChoice::Curves,
                )),
        ),
    )
}
