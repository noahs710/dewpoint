use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill, tile};
use rune::{Color, El, ScrollSpec, Shape, col, el, row};

fn inset(p: Palette) -> El {
    col()
        .radius(14.0)
        .fill(ca(p.base, 0.68))
        .border(1.0, ca(p.tint, 0.08))
}
fn disabled_button(p: Palette, text: &str, accent: bool) -> El {
    el().grow(1.0)
        .h(40.0)
        .radius(20.0)
        .center()
        .fill(if accent {
            ca(p.primary, 0.17)
        } else {
            ca(p.tint, 0.06)
        })
        .border(1.0, ca(p.tint, 0.13))
        .child(label(
            text,
            13.0,
            600.0,
            if accent { p.primary } else { DIM },
        ))
}
fn heading(p: Palette, title: &str, trailing: &str) -> El {
    row()
        .w_full()
        .center_y()
        .justify_between()
        .child(label(title, 11.0, 700.0, MUTED))
        .child(label(trailing, 11.0, 500.0, DIM))
}
fn gauge(p: Palette) -> El {
    let arc = |start: f32, end: f32, radius: f32| -> Vec<[f32; 2]> {
        (0..=48)
            .map(|i| {
                let a = std::f32::consts::PI * (start + (end - start) * i as f32 / 48.0);
                [124.0 + radius * a.cos(), 124.0 + radius * a.sin()]
            })
            .collect()
    };
    let mut shape = Shape::new().stroke(arc(0.77, 2.23, 108.0), 8.0, ca(p.tint, 0.20));
    for i in 0..=24 {
        let a = std::f32::consts::PI * (0.77 + 1.46 * (i as f32 / 24.0));
        let a1 = if i % 4 == 0 { 90.0 } else { 94.0 };
        let a2 = 100.0;
        shape = shape.stroke(
            vec![
                [124.0 + a1 * a.cos(), 124.0 + a1 * a.sin()],
                [124.0 + a2 * a.cos(), 124.0 + a2 * a.sin()],
            ],
            if i % 4 == 0 { 1.5 } else { 0.75 },
            ca(p.tint, if i % 4 == 0 { 0.65 } else { 0.28 }),
        );
    }
    inset(p).w_full().h(260.0).center().child(
        el().size(248.0, 240.0)
            .center()
            .child(
                el().absolute(0.0, 0.0)
                    .size(248.0, 248.0)
                    .shape(shape.view_box(248.0, 248.0)),
            )
            .child(
                el().size(178.0, 178.0)
                    .radius(89.0)
                    .center()
                    .fill(ca(p.tint, 0.05))
                    .border(1.0, ca(p.tint, 0.08))
                    .child(
                        col()
                            .gap(5.0)
                            .center()
                            .child(label("CHAMBER", 11.0, 700.0, MUTED))
                            .child(
                                row()
                                    .gap(7.0)
                                    .center_y()
                                    .child(mono("--", 48.0, TEXT))
                                    .child(label("°F", 18.0, 600.0, MUTED)),
                            )
                            .child(label("No live telemetry", 12.0, 500.0, p.primary)),
                    ),
            )
            .child(
                el().absolute(0.0, 228.0).w(248.0).child(
                    row()
                        .justify_between()
                        .child(mono("400°F", 10.0, DIM))
                        .child(mono("640°F", 10.0, DIM)),
                ),
            ),
    )
}
fn profile(p: Palette, slot: u32, title: &str, range: &str, accent: u32, highlight: bool) -> El {
    panel(p)
        .grow(1.0)
        .h(87.0)
        .padding(12.0)
        .gap(6.0)
        .radius(13.0)
        .fill(if highlight {
            ca(p.primary, 0.10)
        } else {
            ca(p.tint, 0.04)
        })
        .border(
            1.0,
            ca(
                if highlight { p.primary } else { p.tint },
                if highlight { 0.64 } else { 0.10 },
            ),
        )
        .child(
            row()
                .center_y()
                .justify_between()
                .child(label(format!("SLOT {slot}"), 10.0, 700.0, DIM))
                .child(el().size(10.0, 10.0).radius(5.0).fill(c(accent))),
        )
        .child(label(title, 14.0, 600.0, TEXT))
        .child(mono(range, 15.0, if highlight { p.primary } else { TEXT }))
}
fn stat(p: Palette, icon: &str, key: &str, val: &str) -> El {
    panel(p).grow(1.0).radius(10.0).padding(9.0).child(
        row()
            .gap(9.0)
            .center_y()
            .child(tile(icon, p.secondary, 27.0))
            .child(
                col()
                    .gap(4.0)
                    .child(label(key, 10.0, 500.0, MUTED))
                    .child(label(val, 13.0, 600.0, TEXT)),
            ),
    )
}
fn empty_chart(p: Palette) -> El {
    let mut grid = Shape::new();
    for y in [14.0, 51.0, 88.0, 125.0, 162.0] {
        grid = grid.stroke(vec![[35.0, y], [570.0, y]], 0.6, ca(p.tint, 0.14));
    }
    for x in [35.0, 142.0, 249.0, 356.0, 463.0, 570.0] {
        grid = grid.stroke(vec![[x, 14.0], [x, 162.0]], 0.6, ca(p.tint, 0.14));
    }
    inset(p)
        .w_full()
        .h(170.0)
        .center()
        .child(
            el().absolute(0.0, 0.0)
                .w_full()
                .h_full()
                .shape(grid.view_box(580.0, 174.0)),
        )
        .child(pill("No recorded session", DIM))
}
fn left(p: Palette) -> El {
    col()
        .grow(1.28)
        .gap(12.0)
        .child(
            panel(p)
                .padding(16.0)
                .gap(10.0)
                .child(
                    row()
                        .center_y()
                        .justify_between()
                        .child(pill("○ OFFLINE PREVIEW", p.secondary))
                        .child(label("LIVE TELEMETRY UNAVAILABLE", 10.0, 600.0, DIM)),
                )
                .child(gauge(p))
                .child(
                    row()
                        .gap(7.0)
                        .child(disabled_button(p, "▷ Start Session", true))
                        .child(disabled_button(p, "Boost", false))
                        .child(disabled_button(p, "□ Stop", false)),
                )
                .child(
                    el().w_full()
                        .h(30.0)
                        .radius(10.0)
                        .fill(ca(p.tint, 0.05))
                        .px(10.0)
                        .center_y()
                        .child(label(
                            "No active device or session. Controls disabled in preview.",
                            11.0,
                            500.0,
                            MUTED,
                        )),
                ),
        )
        .child(
            panel(p)
                .padding(14.0)
                .gap(9.0)
                .border(1.0, ca(p.secondary, 0.30))
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .child(tile("⚡", p.secondary, 38.0))
                        .child(
                            col()
                                .grow(1.0)
                                .gap(5.0)
                                .child(label("DAILY CHALLENGE", 11.0, 700.0, p.secondary))
                                .child(label("No challenge loaded", 16.0, 600.0, TEXT))
                                .child(label(
                                    "Connect to the live application for your saved progress.",
                                    11.0,
                                    400.0,
                                    MUTED,
                                )),
                        ),
                )
                .child(el().h(5.0).radius(3.0).fill(ca(p.tint, 0.12)))
                .child(
                    row()
                        .justify_between()
                        .child(mono("— / —", 11.0, DIM))
                        .child(pill("PREVIEW", p.secondary)),
                ),
        )
        .child(
            panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(p, "SESSION HEAT CURVE", "Chamber  •  Target"))
                .child(empty_chart(p)),
        )
}
fn right(p: Palette) -> El {
    col()
        .grow(1.0)
        .gap(12.0)
        .child(
            panel(p)
                .padding(15.0)
                .gap(9.0)
                .child(heading(p, "FLASH PROFILES", "Sample presets"))
                .child(
                    row()
                        .gap(8.0)
                        .child(profile(
                            p,
                            1,
                            "Low & Slow",
                            "480°F · 50s",
                            p.secondary,
                            true,
                        ))
                        .child(profile(p, 2, "Balanced", "505°F · 45s", p.primary, false)),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(profile(p, 3, "Flavor Saver", "455°F · 60s", p.iris, false))
                        .child(profile(
                            p,
                            4,
                            "Cloud Machine",
                            "545°F · 40s",
                            0xff6fb5,
                            false,
                        )),
                ),
        )
        .child(
            panel(p)
                .padding(15.0)
                .gap(12.0)
                .child(heading(p, "TARGET SETPOINT", "No active profile"))
                .child(
                    row()
                        .center_y()
                        .justify_between()
                        .child(
                            row()
                                .gap(5.0)
                                .center_y()
                                .child(mono("--", 32.0, TEXT))
                                .child(label("°F", 14.0, 600.0, MUTED)),
                        )
                        .child(row().gap(5.0).child(pill("−5", DIM)).child(pill("+5", DIM))),
                )
                .child(el().w_full().h(5.0).radius(3.0).fill(ca(p.tint, 0.18)))
                .child(
                    row()
                        .gap(5.0)
                        .child(pill("450 · Terps", DIM))
                        .child(pill("485 · Balanced", DIM))
                        .child(pill("520 · Vapor", DIM)),
                )
                .child(disabled_button(p, "Apply to active profile", true))
                .child(label(
                    "Setpoint changes are disabled until the device is connected.",
                    11.0,
                    400.0,
                    MUTED,
                )),
        )
        .child(
            panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(p, "HARDWARE & BATTERY", "Disconnected"))
                .child(
                    row()
                        .gap(8.0)
                        .child(stat(p, "T", "Chamber", "—"))
                        .child(stat(p, "#", "Lifetime sessions", "—")),
                )
                .child(
                    row()
                        .gap(8.0)
                        .child(stat(p, "◉", "Odometer", "—"))
                        .child(stat(p, "F", "Firmware", "—")),
                )
                .child(
                    row()
                        .justify_between()
                        .child(label("Battery level", 11.0, 500.0, MUTED))
                        .child(mono("—", 11.0, DIM)),
                )
                .child(el().h(6.0).radius(3.0).fill(ca(p.tint, 0.14))),
        )
        .child(
            panel(p)
                .padding(15.0)
                .gap(10.0)
                .child(heading(p, "MOOD LIGHTS", "Preview only"))
                .child(label("No active device lighting", 14.0, 600.0, MUTED)),
        )
}
pub fn view(p: Palette) -> El {
    col()
        .w_full()
        .grow(1.0)
        .scroll(ScrollSpec::default())
        .gap(10.0)
        .child(row().w_full().gap(12.0).child(left(p)).child(right(p)))
}
