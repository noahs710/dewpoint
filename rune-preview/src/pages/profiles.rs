use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use rune::{El, ScrollSpec, col, el, row};

const SWATCHES: [u32; 8] = [
    0xc9f25a, 0x5fe3d8, 0x9c7bff, 0xff6fb5, 0xffd166, 0x58e08f, 0x7aa7ff, 0xf0f4fc,
];
const SLOTS: [(&str, u32, u32, u32); 4] = [
    ("Low & Slow", 480, 50, 0x5fe3d8),
    ("Balanced", 505, 45, 0xc8f25a),
    ("Flavor Saver", 455, 60, 0x9c7bff),
    ("Cloud Machine", 545, 40, 0xff6fb5),
];

fn track(frac: f32, accent: u32) -> El {
    row()
        .h(6.0)
        .w_full()
        .radius(3.0)
        .fill(ca(TEXT, 0.10))
        .child(
            el().grow(frac.max(0.01))
                .h_full()
                .radius(3.0)
                .fill(ca(accent, 0.68)),
        )
        .child(el().grow((1.0 - frac).max(0.01)))
}

fn field(title: &str, value: String, frac: f32, color: u32) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(
            row()
                .center_y()
                .child(label(title, 12.0, 500.0, MUTED))
                .child(el().grow(1.0))
                .child(mono(value, 13.0, color)),
        )
        .child(track(frac, color))
}

fn inactive(title: &str) -> El {
    el().h(32.0)
        .px(10.0)
        .radius(8.0)
        .center()
        .fill(ca(TEXT, 0.025))
        .border(1.0, ca(TEXT, 0.10))
        .child(label(title, 11.0, 600.0, DIM))
}

fn profile_card(p: Palette, index: usize) -> El {
    let (name, temperature, duration, color) = SLOTS[index];
    let mut swatches = row().center_y().gap(7.0).w_full();
    for swatch in SWATCHES {
        swatches = swatches.child(
            el().size(20.0, 20.0)
                .radius(10.0)
                .fill(ca(swatch, 0.66))
                .border(1.0, ca(TEXT, 0.25)),
        );
    }
    panel(p)
        .grow(1.0)
        .padding(16.0)
        .gap(12.0)
        .child(
            row()
                .gap(12.0)
                .center_y()
                .child(tile(&(index + 1).to_string(), color, 42.0))
                .child(
                    col()
                        .gap(3.0)
                        .child(label(format!("SLOT {}", index + 1), 10.0, 600.0, DIM))
                        .child(label(name, 18.0, 650.0, TEXT)),
                )
                .child(el().grow(1.0))
                .child(
                    el().size(27.0, 27.0)
                        .radius(14.0)
                        .fill(ca(color, 0.16))
                        .center()
                        .child(el().size(15.0, 15.0).radius(8.0).fill(crate::c(color))),
                ),
        )
        .child(field(
            "Temperature",
            format!("{temperature} F"),
            (temperature as f32 - 400.0) / 244.0,
            p.primary,
        ))
        .child(field(
            "Duration",
            format!("{duration} s"),
            (duration as f32 - 15.0) / 105.0,
            p.secondary,
        ))
        .child(field("Vapor intensity", "50%".into(), 0.5, p.iris))
        .child(
            col()
                .radius(10.0)
                .padding(11.0)
                .fill(ca(TEXT, 0.025))
                .gap(8.0)
                .child(label("BOOST", 10.0, 600.0, DIM))
                .child(
                    row()
                        .gap(14.0)
                        .child(col().grow(1.0).child(field(
                            "Temp",
                            "+10 F".into(),
                            0.28,
                            p.primary,
                        )))
                        .child(col().grow(1.0).child(field(
                            "Time",
                            "+15 s".into(),
                            0.25,
                            p.secondary,
                        ))),
                ),
        )
        .child(
            col()
                .radius(10.0)
                .padding(11.0)
                .fill(ca(TEXT, 0.025))
                .gap(8.0)
                .child(
                    row()
                        .center_y()
                        .child(label("FLASH LIGHTING", 10.0, 600.0, DIM))
                        .child(el().grow(1.0))
                        .child(pill("FORMAT UNKNOWN", p.iris)),
                )
                .child(
                    row()
                        .gap(6.0)
                        .child(pill("Keep saved", p.secondary))
                        .child(inactive("Solid color"))
                        .child(inactive("Native mood")),
                )
                .child(swatches)
                .child(label(
                    "Read saved format before enabling color or native effects.",
                    11.0,
                    400.0,
                    MUTED,
                )),
        )
        .child(
            row()
                .gap(6.0)
                .center_y()
                .child(pill("Offline preview", p.iris))
                .child(el().grow(1.0))
                .child(inactive("Select saved"))
                .child(inactive("Save to flash")),
        )
}

pub fn view(p: Palette) -> El {
    col().key("profiles-page").grow(1.0).w_full().gap(12.0)
        .scroll(ScrollSpec::default())
        .child(panel(p).w_full().padding(16.0).gap(9.0)
            .child(row().center_y().gap(12.0).child(tile("i",p.secondary,40.0))
                .child(col().gap(4.0)
                    .child(label("Default profile examples",18.0,650.0,TEXT))
                    .child(label("Read-only interface preview. These examples are not connected-device settings.",12.0,400.0,MUTED)))
                .child(el().grow(1.0)).child(pill("4 FLASH SLOTS",p.secondary)))
            .child(label("A live connection and authoritative slot readback are required before editing, selecting or saving.",12.0,400.0,DIM)))
        .child(row().w_full().gap(12.0).child(profile_card(p,0)).child(profile_card(p,1)))
        .child(row().w_full().gap(12.0).child(profile_card(p,2)).child(profile_card(p,3)))
}
