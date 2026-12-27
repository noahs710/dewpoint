// Native Rune visual preview of Session History. No engine, stored sessions or device I/O.
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use rune::{El, ScrollSpec, col, el, row};

fn stat(name: &str, value: &str, glyph: &str, accent: u32) -> El {
    row()
        .grow(1.0)
        .h(76.0)
        .radius(18.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .fill(ca(0xffffff, 13.0 / 255.0))
        .border(1.0, ca(0xffffff, 20.0 / 255.0))
        .child(tile(glyph, accent, 32.0))
        .child(
            col()
                .grow(1.0)
                .gap(3.0)
                .child(label(name, 11.0, 400.0, MUTED))
                .child(label(value, 15.5, 600.0, TEXT)),
        )
}
fn chip(name: &str, selected: bool, accent: u32) -> El {
    el().h(30.0)
        .radius(15.0)
        .px(14.0)
        .center()
        .fill(ca(
            if selected { accent } else { 0xffffff },
            if selected { 0.13 } else { 0.05 },
        ))
        .border(
            1.0,
            ca(
                if selected { accent } else { 0xffffff },
                if selected { 0.52 } else { 0.10 },
            ),
        )
        .child(label(
            name,
            12.5,
            500.0,
            if selected { accent } else { MUTED },
        ))
}
pub fn view(p: Palette) -> El {
    let gold = 0xffd36e;
    col().key("history-page").grow(1.0).w_full().gap(12.0).scroll(ScrollSpec::default())
        .child(row().w_full().center_y()
            .child(pill("PREVIEW • empty fixture", p.secondary))
            .child(el().grow(1.0))
            .child(mono("No data linked",11.0,DIM)))
        .child(row().gap(10.0).w_full()
            .child(stat("Total Sessions","0","●",p.secondary))
            .child(stat("Best Score","–","★",gold))
            .child(stat("Average Score","0.0","◎",p.secondary))
            .child(stat("Time Dabbled","0s","◷",p.secondary))
            .child(stat("Total XP","0","ϟ",p.iris))
            .child(stat("Day streak","0 days","▣",p.iris)))
        .child(row().w_full().gap(8.0).center_y()
            .child(chip("All  0",true,p.primary))
            .child(chip("Profiles  0",false,p.primary))
            .child(chip("Heat curves  0",false,p.primary))
            .child(el().grow(1.0))
            .child(label("Session scores use device telemetry.",11.5,400.0,DIM)))
        .child(panel(p).w_full().radius(24.0).padding(22.0)
            .child(col().w_full().gap(8.0).center()
                .child(el().h(16.0))
                .child(tile("◴",p.primary,64.0))
                .child(el().h(4.0))
                .child(label("No sessions yet",21.0,600.0,TEXT))
                .child(label("Start a session from the Control Deck, or run a curve in Heat Curve Studio.",13.0,400.0,MUTED))
                .child(label("When it ends, the trace and telemetry score are saved here.",13.0,400.0,MUTED))
                .child(el().h(2.0))
                .child(el().h(40.0).w(200.0).radius(20.0).center()
                    .fill(ca(p.primary,0.40))
                    .child(label("Go to Control Deck",13.5,600.0,0x0c1105)))
                .child(label("Navigation controls are visual-only in this fixture.",11.0,400.0,DIM))
                .child(el().h(16.0))))
}
