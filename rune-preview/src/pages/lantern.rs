use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use rune::{El, ScrollSpec, col, el, row};

const COLORS: [u32; 16] = [
    0xc8f26b, 0x6fe7e0, 0xae9bff, 0xff8dc7, 0xffd36e, 0x5fe6a0, 0x6fa0ff, 0xff6b7d, 0xff9646,
    0xff5cb0, 0xfaf7ff, 0x8cffbe, 0x46c8ff, 0xff4646, 0x785aff, 0xffecaa,
];
const EFFECTS: [(&str, u32); 15] = [
    ("Static", 0xfaf7ff),
    ("Breathing", 0xc8f26b),
    ("Candle Flicker", 0xffd36e),
    ("Campfire", 0xff9646),
    ("Night Light", 0xffecaa),
    ("Rainbow Flow", 0xff8dc7),
    ("Waterfall", 0x6fe7e0),
    ("Disco", 0xff5cb0),
    ("Aurora", 0xae9bff),
    ("Pulse", 0x8cffbe),
    ("Strobe", 0xeeeeff),
    ("Fireworks", 0xff6b7d),
    ("Meteor", 0x785aff),
    ("Tide", 0x46c8ff),
    ("Glitter", 0xffd36e),
];

fn action(title: &str) -> El {
    el().h(34.0)
        .px(11.0)
        .radius(9.0)
        .center()
        .fill(ca(TEXT, 0.035))
        .border(1.0, ca(TEXT, 0.11))
        .child(label(title, 12.0, 600.0, DIM))
}

fn section(p: Palette, title: &str, status: &str) -> El {
    row()
        .center_y()
        .gap(6.0)
        .child(label(title, 14.0, 650.0, TEXT))
        .child(el().grow(1.0))
        .child(pill(status, p.iris))
}

fn strip(colors: &[u32]) -> El {
    let mut bar = row().h(24.0).w_full().gap(3.0);
    for &v in colors {
        bar = bar.child(el().grow(1.0).h_full().radius(5.0).fill(ca(v, 0.83)));
    }
    bar
}

fn slider(name: &str, val: &str, fraction: f32, accent: u32) -> El {
    col()
        .gap(6.0)
        .w_full()
        .child(
            row()
                .center_y()
                .child(label(name, 12.0, 500.0, MUTED))
                .child(el().grow(1.0))
                .child(mono(val, 12.0, accent)),
        )
        .child(
            row()
                .w_full()
                .h(6.0)
                .radius(3.0)
                .fill(ca(TEXT, 0.10))
                .child(
                    el().h_full()
                        .grow(fraction)
                        .radius(3.0)
                        .fill(ca(accent, 0.72)),
                )
                .child(el().grow(1.0 - fraction)),
        )
}
fn orb() -> El {
    el().w(180.0)
        .h(180.0)
        .center()
        .radius(90.0)
        .fill(ca(0x6fe7e0, 0.05))
        .border(1.0, ca(0x6fe7e0, 0.15))
        .child(
            el().size(144.0, 144.0)
                .radius(72.0)
                .center()
                .fill(ca(0x6fe7e0, 0.08))
                .border(1.0, ca(0x6fe7e0, 0.25))
                .child(
                    el().size(105.0, 105.0)
                        .radius(53.0)
                        .center()
                        .fill(ca(0xae9bff, 0.32))
                        .child(
                            el().size(75.0, 75.0)
                                .radius(38.0)
                                .gradient(crate::c(0xd4fbdf), crate::c(0x6a60b0)),
                        ),
                ),
        )
}
fn hero(p: Palette) -> El {
    panel(p).padding(18.0).gap(12.0).w_full().child(
        row().center_y().gap(18.0).child(orb()).child(
            col()
                .grow(1.0)
                .gap(9.0)
                .child(
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(pill("LIGHTING STUDIO", p.secondary))
                        .child(pill("LOCAL PREVIEW", p.iris)),
                )
                .child(label("Aurora", 27.0, 700.0, TEXT))
                .child(label(
                    "Emerald, cyan and violet drifting on a slow loop.",
                    13.0,
                    400.0,
                    MUTED,
                ))
                .child(strip(&[
                    0x5fe6a0, 0x79e8e4, 0x83b9f4, 0xae9bff, 0x9c7bff, 0x5fe6a0,
                ]))
                .child(
                    row()
                        .gap(7.0)
                        .child(action("Start effect"))
                        .child(action("Stop"))
                        .child(action("Stealth")),
                )
                .child(label(
                    "Illustration only. No active output or device connection.",
                    11.0,
                    400.0,
                    DIM,
                )),
        ),
    )
}
fn effects(p: Palette) -> El {
    let mut grid = col().gap(8.0).w_full();
    for chunk in EFFECTS.chunks(3) {
        let mut line = row().w_full().gap(7.0);
        for &(name, accent) in chunk {
            line = line.child(
                row()
                    .grow(1.0)
                    .h(46.0)
                    .gap(7.0)
                    .px(8.0)
                    .center_y()
                    .radius(9.0)
                    .fill(ca(accent, 0.06))
                    .border(1.0, ca(accent, 0.15))
                    .child(tile("*", accent, 23.0))
                    .child(label(name, 11.0, 500.0, TEXT)),
            );
        }
        grid = grid.child(line);
    }
    panel(p)
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(p, "Effect library", "15 EFFECTS"))
        .child(
            row()
                .gap(4.0)
                .child(pill("All", p.primary))
                .child(pill("Ambient", DIM))
                .child(pill("Color flow", DIM))
                .child(pill("Dynamic", DIM)),
        )
        .child(grid)
}
fn color_card(p: Palette) -> El {
    let mut grid = col().gap(8.0).w_full();
    for chunk in COLORS.chunks(8) {
        let mut line = row().gap(7.0).w_full();
        for &v in chunk {
            line = line.child(
                el().grow(1.0)
                    .h(25.0)
                    .radius(9.0)
                    .fill(ca(v, 0.85))
                    .border(1.0, ca(TEXT, 0.25)),
            );
        }
        grid = grid.child(line);
    }
    panel(p)
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(p, "Color studio", "SWATCHES"))
        .child(strip(&[
            0xff4646, 0xffd36e, 0x8cffbe, 0x46c8ff, 0x785aff, 0xff5cb0, 0xff4646,
        ]))
        .child(grid)
        .child(
            row()
                .center_y()
                .gap(10.0)
                .child(el().size(28.0, 28.0).radius(14.0).fill(crate::c(0x6fe7e0)))
                .child(mono("#6FE7E0", 13.0, TEXT))
                .child(el().grow(1.0))
                .child(action("Apply color")),
        )
}
fn tuning(p: Palette) -> El {
    panel(p)
        .padding(14.0)
        .gap(12.0)
        .w_full()
        .child(section(p, "Effect tuning", "PREVIEW"))
        .child(label("Palette", 12.0, 500.0, MUTED))
        .child(strip(&[0x5fe6a0, 0x46c8ff, 0xae9bff, 0x785aff]))
        .child(label("Aurora spectrum", 12.0, 500.0, TEXT))
        .child(slider("Speed", "1.0x", 0.45, p.primary))
        .child(slider("Intensity", "100%", 0.92, p.secondary))
        .child(slider("Brightness", "75%", 0.75, p.iris))
        .child(action("Apply tuning"))
}
fn shows(p: Palette) -> El {
    panel(p)
        .padding(14.0)
        .gap(10.0)
        .w_full()
        .child(section(p, "Light shows", "OFFLINE"))
        .child(label(
            "Compose multiple effects into a timed sequence.",
            12.0,
            400.0,
            MUTED,
        ))
        .child(
            col()
                .gap(6.0)
                .child(label("Example scene structure", 11.0, 600.0, DIM))
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .child(tile("1", p.primary, 26.0))
                        .child(label("Breathing", 12.0, 500.0, TEXT))
                        .child(el().grow(1.0))
                        .child(mono("4 s", 12.0, MUTED)),
                )
                .child(
                    row()
                        .gap(7.0)
                        .center_y()
                        .child(tile("2", p.secondary, 26.0))
                        .child(label("Aurora", 12.0, 500.0, TEXT))
                        .child(el().grow(1.0))
                        .child(mono("6 s", 12.0, MUTED)),
                ),
        )
        .child(action("New light show"))
}
fn schedule(p: Palette) -> El {
    panel(p)
        .padding(14.0)
        .gap(8.0)
        .w_full()
        .child(section(p, "Automation", "OFFLINE"))
        .child(label(
            "Schedule device lighting when connected.",
            12.0,
            400.0,
            MUTED,
        ))
        .child(label(
            "No schedule enabled in this preview.",
            11.0,
            400.0,
            DIM,
        ))
        .child(action("Edit schedule"))
}
pub fn view(p: Palette) -> El {
    col()
        .key("lantern-page")
        .grow(1.0)
        .w_full()
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(hero(p))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .child(
                    col()
                        .grow(1.6)
                        .gap(12.0)
                        .child(effects(p))
                        .child(color_card(p)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .gap(12.0)
                        .child(tuning(p))
                        .child(shows(p))
                        .child(schedule(p)),
                ),
        )
}
