use crate::palette::Palette;
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill};
use rune::{El, Path, ScrollSpec, Shape, col, el, row};

const PRESETS: &[(&str, &str)] = &[
    ("Step Down", "535 > 485 > 430 > …  ·  60s"),
    ("Decay", "535 > 525 > 475 > …  ·  55s"),
    ("Linear Ramp", "535 > 420°F  ·  60s"),
    ("Dwell", "490 > 490 > 460 > …  ·  60s"),
    ("Temp Burst", "480 > 535 > 535 > …  ·  55s"),
    ("Cold Start", "430 > 470 > 520 > …  ·  65s"),
    ("Terp Staircase", "445 > 445 > 480 > …  ·  60s"),
    ("Hot Start Drop", "575 > 500 > 445 > …  ·  50s"),
    ("Wave Rider", "470 > 530 > 470 > …  ·  60s"),
    ("Low & Slow", "420 > 440 > 455 > …  ·  90s"),
];
const KEYFRAMES: &[(f32, f32)] = &[
    (0.0, 430.0),
    (12.0, 470.0),
    (28.0, 520.0),
    (45.0, 555.0),
    (65.0, 480.0),
];
fn control(p: Palette, title: &str, primary: bool, w: f32) -> El {
    el().w(w)
        .h(40.0)
        .radius(20.0)
        .center()
        .fill(if primary {
            ca(p.primary, 0.18)
        } else {
            ca(p.tint, 0.10)
        })
        .border(1.0, ca(if primary { p.primary } else { p.tint }, 0.18))
        .child(label(
            title,
            13.0,
            600.0,
            if primary { p.primary } else { MUTED },
        ))
}
fn catalogue(p: Palette) -> El {
    let mut cards = col()
        .w_full()
        .gap(5.0)
        .child(label("BUILT-IN PRESETS", 11.0, 700.0, MUTED).pl(3.0));
    for (title, summary) in PRESETS {
        let selected = *title == "Cold Start";
        cards = cards.child(
            col()
                .w_full()
                .h(50.0)
                .radius(13.0)
                .px(12.0)
                .py(8.0)
                .gap(4.0)
                .fill(if selected {
                    ca(p.primary, 0.10)
                } else {
                    ca(p.tint, 0.025)
                })
                .border(if selected { 1.0 } else { 0.0 }, ca(p.primary, 0.45))
                .child(label(
                    *title,
                    13.0,
                    600.0,
                    if selected { p.primary } else { TEXT },
                ))
                .child(mono(*summary, 9.0, DIM)),
        );
    }
    panel(p)
        .w(235.0)
        .padding(12.0)
        .gap(12.0)
        .child(cards)
        .child(label("MY CURVES", 11.0, 700.0, MUTED).pl(3.0))
        .child(
            label(
                "Local curve library unavailable in preview.",
                11.0,
                400.0,
                DIM,
            )
            .pl(3.0),
        )
}
fn plotting_shape(p: Palette) -> Shape {
    let (w, h) = (600.0, 210.0);
    let x = |s: f32| s / 65.0 * w;
    let y = |v: f32| h * (600.0 - v) / 250.0;
    let mut grid = Shape::new();
    for t in [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0] {
        grid = grid.stroke(vec![[x(t), 0.0], [x(t), h]], 0.8, ca(p.tint, 0.12));
    }
    for v in [350.0, 400.0, 450.0, 500.0, 550.0, 600.0] {
        grid = grid.stroke(vec![[0.0, y(v)], [w, y(v)]], 0.8, ca(p.tint, 0.14));
    }
    let mut path = Vec::new();
    for pair in KEYFRAMES.windows(2) {
        for i in 0..=24 {
            let u = i as f32 / 24.0;
            let smooth = u * u * (3.0 - 2.0 * u);
            path.push([
                x(pair[0].0 + (pair[1].0 - pair[0].0) * u),
                y(pair[0].1 + (pair[1].1 - pair[0].1) * smooth),
            ]);
        }
    }
    let mut fill = path.clone();
    fill.extend([[w, h], [0.0, h]]);
    grid = grid
        .fill_path(&Path::new().polygon(fill), ca(p.primary, 0.08))
        .stroke(path.clone(), 6.0, ca(p.primary, 0.10))
        .stroke(path, 2.0, c(p.primary));
    for (t, v) in KEYFRAMES {
        let pt = [x(*t), y(*v)];
        let circle = (0..=24)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / 24.0;
                [pt[0] + 5.0 * a.cos(), pt[1] + 5.0 * a.sin()]
            })
            .collect::<Vec<_>>();
        grid = grid
            .fill_path(&Path::new().polygon(circle.clone()), c(p.base))
            .stroke(circle, 1.6, c(TEXT));
    }
    grid.view_box(w, h)
}
fn chart(p: Palette) -> El {
    let mut ys = col().w(35.0).justify_between().h_full();
    for v in [600, 550, 500, 450, 400, 350] {
        ys = ys.child(mono(v.to_string(), 10.0, DIM));
    }
    let mut ts = row().w_full().justify_between();
    for t in [0, 10, 20, 30, 40, 50, 60] {
        ts = ts.child(mono(format!("{t}s"), 10.0, DIM));
    }
    col()
        .w_full()
        .h(260.0)
        .padding(12.0)
        .gap(5.0)
        .radius(14.0)
        .fill(ca(p.base, 0.70))
        .border(1.0, ca(p.tint, 0.10))
        .child(
            row()
                .grow(1.0)
                .gap(4.0)
                .child(ys)
                .child(el().grow(1.0).h_full().shape(plotting_shape(p))),
        )
        .child(row().gap(4.0).child(el().w(35.0)).child(ts))
}
fn stat(p: Palette, name: &str, value: &str, color: u32) -> El {
    panel(p)
        .grow(1.0)
        .radius(11.0)
        .padding(10.0)
        .gap(5.0)
        .child(label(name, 10.0, 600.0, DIM))
        .child(mono(value, 20.0, color))
}
fn stage(p: Palette) -> El {
    panel(p).grow(1.0).padding(16.0).gap(14.0)
      .child(row().w_full().center_y().justify_between()
        .child(label("Cold Start",23.0,700.0,TEXT))
        .child(row().gap(5.0).child(pill("PRESET",p.iris)).child(pill("65S PREVIEW",p.primary))))
      .child(label("Built-in example curve. This is a static design preview, not a connected heat session.",12.0,400.0,MUTED))
      .child(chart(p))
      .child(row().w_full().justify_between().center_y()
        .child(row().gap(10.0).child(label("●  Curve setpoint",11.0,500.0,p.primary))
          .child(label("○  Chamber actual unavailable",11.0,500.0,DIM)).child(label("○  Keyframe",11.0,500.0,TEXT)))
        .child(mono("5 keyframes",10.0,DIM)))
      .child(row().w_full().gap(7.0)
        .child(stat(p,"ELAPSED TIME","—",TEXT)).child(stat(p,"CURVE SETPOINT","430°F",p.primary))
        .child(stat(p,"CHAMBER","—",p.secondary)).child(stat(p,"DURATION","1:05",TEXT)))
      .child(row().gap(7.0).child(control(p,"▷ Run Curve",true,160.0)).child(control(p,"Edit",false,75.0))
        .child(control(p,"Duplicate",false,105.0)).child(control(p,"Share",false,77.0)))
      .child(label("Preview only. Run, edit and sharing controls are disabled; no flash slots are modified.",11.0,400.0,MUTED))
      .child(el().w_full().h(1.0).fill(ca(p.tint,0.16)))
      .child(row().gap(4.0).child(pill("#1 · 0s · 430°F",DIM)).child(pill("#2 · 12s · 470°F",DIM))
        .child(pill("#3 · 28s · 520°F",DIM)).child(pill("#4 · 45s · 555°F",DIM)).child(pill("#5 · 65s · 480°F",DIM)))
}
pub fn view(p: Palette) -> El {
    col()
        .w_full()
        .grow(1.0)
        .scroll(ScrollSpec::default())
        .gap(12.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label(
                    "10 built-in examples · preview only",
                    12.0,
                    500.0,
                    MUTED,
                ))
                .child(
                    row()
                        .gap(8.0)
                        .child(control(p, "+ New Curve", true, 117.0))
                        .child(control(p, "Import code", false, 104.0)),
                ),
        )
        .child(row().w_full().gap(12.0).child(catalogue(p)).child(stage(p)))
}
