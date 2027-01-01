use crate::{Palette, c, ca, icon, mix};
use rune::{Beat, El, LoopSpec, Sequence, Shape, el};

pub fn signal(p: Palette, size: f32, busy: bool) -> El {
    let r = size * 0.5;
    let mut lines = Shape::new();
    for i in 0..16 {
        let f = i as f32 / 15.;
        let tone = mix(p.secondary, p.primary, f);
        let path = (0..=96)
            .map(|k| {
                let a = std::f32::consts::TAU * k as f32 / 96.;
                let radius = r
                    * (0.46 + 0.43 * f)
                    * (1. + 0.08 * (3. * a - 5. * f).cos() + 0.03 * (5. * a + f).sin());
                [r + radius * a.cos(), r + radius * a.sin()]
            })
            .collect::<Vec<_>>();
        lines = lines.stroke(
            path,
            if i % 5 == 0 { 1.5 } else { 0.85 },
            ca(tone, 0.6 - 0.45 * f),
        );
    }
    let mut field = el().size(size, size).center().a11y_hidden().child(
        el().absolute(0., 0.)
            .size(size, size)
            .shape(lines.view_box(size, size)),
    );
    for (i, (x, y, s)) in [
        (-0.75, -0.31, 0.045),
        (0.70, -0.45, 0.025),
        (0.40, 0.70, 0.032),
    ]
    .into_iter()
    .enumerate()
    {
        let color = if i == 1 { p.primary } else { p.secondary };
        let b = r * s;
        let mut orbit = el().absolute(0., 0.).size(size, size).child(
            el().absolute(r * (1. + x) - b, r * (1. + y) - b)
                .size(b * 2., b * 2.)
                .radius(b)
                .fill(c(color))
                .shadow(0., 8., ca(color, 0.75)),
        );
        if busy {
            orbit = orbit.looping(
                LoopSpec::rotation(3.5 + i as f64).fps(24.),
            );
        }
        field = field.child(orbit);
    }
    let lens = el()
        .size(r * 0.81, r * 0.81)
        .radius(r * 0.405)
        .center()
        .fill(p.inset_surface())
        .linear_gradient(
            2.55,
            [
                (0., ca(0xffffff, 0.20)),
                (0.28, ca(0xffffff, 0.025)),
                (0.72, ca(0xffffff, 0.0)),
                (1., ca(0xffffff, 0.03)),
            ],
        )
        .border_linear_gradient(
            2.,
            2.45,
            [
                (0., ca(p.pearl(), 0.94)),
                (0.48, ca(0xffffff, 0.20)),
                (1., ca(0xffffff, 0.40)),
            ],
        )
        .shadow(0., 17., ca(0x000000, 0.12))
        .child(icon("\u{E0DA}", r * 0.49, p.primary, false));
    field.child(lens)
}

pub fn lamp(color: u32, accent: u32, moving: bool, active: bool) -> El {
    const PREVIEW: &[Beat] = &[
        Beat::new(0.0),
        Beat::new(1.9).scale(0.88),
        Beat::new(3.8),
    ];
    let rim = mix(color, 0xffffff, 0.60);
    let mut body = el().size(180., 180.).center().a11y_hidden();
    for i in 0..4 {
        let d = 178. - i as f32 * 14.;
        let origin = (180. - d) / 2.;
        let mut ring = el()
            .absolute(origin, origin)
            .size(d, d)
            .radius(d / 2.)
            .border_linear_gradient(
                1.1,
                0.6 + 1.7 * i as f32,
                [
                    (0., ca(rim, 0.48)),
                    (0.5, ca(accent, 0.05)),
                    (1., ca(color, 0.40)),
                ],
            )
            .fill(ca(color, 0.048));
        if moving {
            let delay = 0.32 * i as f64;
            let motion = if active {
                LoopSpec::scale(3.8, delay, 0.88, 1.)
            } else {
                LoopSpec::sequence(Sequence::new(PREVIEW).delay(delay).release()).follow_clock(true)
            };
            ring = ring.looping(motion.fps(24.));
        }
        body = body.child(ring);
    }
    body.child(
        el().size(111., 111.)
            .radius(55.5)
            .center()
            .fill(c(color))
            .linear_gradient(
                2.6,
                [
                    (0., ca(rim, 0.92)),
                    (0.38, ca(color, 0.10)),
                    (0.8, ca(0x070415, 0.26)),
                    (1., ca(accent, 0.62)),
                ],
            )
            .border_linear_gradient(
                1.8,
                2.7,
                [
                    (0., ca(0xffffff, 0.82)),
                    (0.46, ca(color, 0.12)),
                    (1., ca(rim, 0.60)),
                ],
            )
            .shadow(1., 24., ca(color, 0.64))
            .child(
                el().absolute(21., 11.)
                    .size(68., 35.)
                    .radius(22.)
                    .gradient(ca(0xffffff, 0.39), ca(color, 0.01)),
            ),
    )
}

pub fn pairing_title(p: Palette, small: bool) -> El {
    const NAMES: [&str; 4] = ["Peak Pro", "Proxy", "CARTA 2", "CARTA Sport"];
    let size = if small { 25. } else { 34. };
    let face = |name: &'static str, tint| {
        rune::text(name)
            .color(c(tint))
            .font(rune::TextStyle::new(size, 700.).family(rune::Family::Named("Space Grotesk")))
    };
    rune::col()
        .w_full()
        .min_w(0.)
        .gap(5.)
        .child(face("Connect your device", crate::TEXT))
        .child(crate::label(NAMES.join("  ·  "), 13., 600., p.primary).wrap())
}
