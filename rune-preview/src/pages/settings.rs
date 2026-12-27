//! Native Rune settings layout. In the isolated preview, every hardware/data control is display-only.
use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, ca, label, mono, panel, pill, tile};
use rune::{El, ScrollSpec, col, el, row};
fn card(p: Palette, heading: &'static str) -> El {
    panel(p)
        .padding(18.0)
        .gap(10.0)
        .w_full()
        .child(label(heading, 11.5, 600.0, MUTED))
}
fn rule() -> El {
    el().h(1.0).w_full().fill(ca(0xffffff, 0.10))
}
fn action(name: &'static str, p: Palette) -> El {
    el().h(32.0)
        .px(12.0)
        .center()
        .radius(8.0)
        .fill(ca(p.tint, 0.14))
        .border(1.0, ca(0xffffff, 0.12))
        .child(label(name, 12.0, 600.0, DIM))
}
fn setting(p: Palette, glyph: &'static str, name: &'static str, description: &'static str) -> El {
    row()
        .gap(9.0)
        .center_y()
        .w_full()
        .child(tile(glyph, p.primary, 32.0))
        .child(
            col()
                .gap(2.0)
                .grow(1.0)
                .child(label(name, 13.5, 600.0, TEXT))
                .child(label(description, 11.5, 400.0, MUTED)),
        )
        .child(
            el().w(38.0)
                .h(22.0)
                .radius(11.0)
                .fill(ca(p.tint, 0.24))
                .border(1.0, ca(0xffffff, 0.19))
                .center()
                .child(label("—", 12.0, 600.0, DIM)),
        )
}
pub fn view(p: Palette) -> El {
    let device=card(p,"DEVICE")
        .child(row().gap(10.0).center_y().child(tile("◉",p.primary,40.0)).child(col().grow(1.0).gap(3.0).child(label("No device connected",15.0,600.0,TEXT)).child(label("Connect through the device picker when the backend integration is enabled.",12.0,400.0,MUTED))).child(pill("Disconnected",DIM)))
        .child(action("Scan for devices",p));
    let safety = card(p, "RECORDING & SAFETY")
        .child(setting(
            p,
            "●",
            "Auto-record sessions",
            "Score sessions from the live telemetry trace.",
        ))
        .child(rule())
        .child(setting(
            p,
            "✓",
            "Emergency thermal cutoff",
            "Device thermal cutoff settings remain unchanged.",
        ))
        .child(rule())
        .child(setting(
            p,
            "★",
            "Celebrate unlocks",
            "Show results and new achievements.",
        ))
        .child(rule())
        .child(setting(
            p,
            "↗",
            "Governor live driver",
            "Control options from the existing engine.",
        ))
        .child(rule())
        .child(setting(
            p,
            "◎",
            "Live scoring overlay",
            "Display the live scoring breakdown.",
        ))
        .child(rule())
        .child(setting(
            p,
            "–",
            "Minimize to tray when closed",
            "Retain the connection while the window is hidden.",
        ));
    let storage = card(p, "DATA & STORAGE")
        .child(label(
            "Local session history, settings and stored profiles",
            12.5,
            400.0,
            MUTED,
        ))
        .child(
            row()
                .gap(6.0)
                .child(action("Export data", p))
                .child(action("Clear session history", p)),
        );
    let api = card(p, "REST API SERVER")
        .child(pill("Preview • not running", DIM))
        .child(mono("http://127.0.0.1:8137", 13.0, MUTED))
        .child(rule())
        .child(setting(
            p,
            "◉",
            "Enable API server",
            "Embedded local REST and WebSocket service.",
        ))
        .child(
            row()
                .gap(6.0)
                .child(action("Copy URL", p))
                .child(action("API reference", p)),
        );
    let voice = card(p, "VOICE CONTROL")
        .child(label("Microphone and speech controls", 13.0, 600.0, TEXT))
        .child(label(
            "No microphone is opened by this preview.",
            12.0,
            400.0,
            MUTED,
        ))
        .child(action("Choose microphone", p));
    let bluetooth = card(p, "BLUETOOTH & DEVICES")
        .child(setting(
            p,
            "◉",
            "Remember device",
            "Reconnect to the chosen device on startup.",
        ))
        .child(action("Scan for devices", p));
    let about = card(p, "ABOUT")
        .child(label("Dewpoint", 18.0, 700.0, TEXT))
        .child(label(
            "Native Rune layout preview. Actual settings are not modified.",
            12.0,
            400.0,
            MUTED,
        ));
    col()
        .w_full()
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .child(
            row()
                .gap(12.0)
                .w_full()
                .child(
                    col()
                        .grow(1.0)
                        .gap(12.0)
                        .child(device)
                        .child(safety)
                        .child(storage),
                )
                .child(
                    col()
                        .grow(1.0)
                        .gap(12.0)
                        .child(api)
                        .child(voice)
                        .child(bluetooth)
                        .child(about),
                ),
        )
}
