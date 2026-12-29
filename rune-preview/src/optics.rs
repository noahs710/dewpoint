use crate::{Palette, c, ca, icon, mix};
use rune::{El, LoopSpec, Shape, el};

pub fn signal(p: Palette, size: f32, busy: bool, ambient: bool) -> El {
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
        if busy || ambient {
            orbit = orbit.looping(
                LoopSpec::rotation(if busy {
                    3.5 + i as f64
                } else {
                    22. + 5. * i as f64
                })
                .fps(30.),
            );
        }
        field = field.child(orbit);
    }
    let lens = el()
        .size(r * 0.81, r * 0.81)
        .radius(r * 0.405)
        .center()
        .fill(ca(p.base, 0.8))
        .linear_gradient(
            2.55,
            [
                (0., ca(p.pearl(), 0.50)),
                (0.28, ca(p.secondary, 0.16)),
                (0.72, ca(p.base, 0.13)),
                (1., ca(p.primary, 0.28)),
            ],
        )
        .border_linear_gradient(
            2.,
            2.45,
            [
                (0., ca(p.pearl(), 0.94)),
                (0.48, ca(p.secondary, 0.20)),
                (1., ca(p.primary, 0.6)),
            ],
        )
        .shadow(0., 17., ca(p.secondary, 0.26))
        .child(icon("\u{E0DA}", r * 0.49, p.primary, false));
    field.child(lens)
}

pub fn lamp(color: u32, accent: u32, moving: bool) -> El {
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
            ring = ring.looping(LoopSpec::scale(3.8, 0.32 * i as f64, 0.88, 1.).fps(24.));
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

pub fn pairing_title(p: Palette, small: bool, still: bool) -> El {
    const NAMES: [&str; 4] = ["Peak Pro", "Proxy", "CARTA 2", "CARTA Sport"];
    const STOPS: &[[f32; 2]] = &[
        [0., 0.],
        [0.214, 0.],
        [0.221, 0.018],
        [0.232, 0.125],
        [0.243, 0.232],
        [0.25, 0.25],
        [0.464, 0.25],
        [0.471, 0.268],
        [0.482, 0.375],
        [0.493, 0.482],
        [0.50, 0.50],
        [0.714, 0.50],
        [0.721, 0.518],
        [0.732, 0.625],
        [0.743, 0.732],
        [0.75, 0.75],
        [0.964, 0.75],
        [0.971, 0.768],
        [0.982, 0.875],
        [0.993, 0.982],
        [1., 1.],
    ];
    let size = if small { 25. } else { 34. };
    let h = if small { 36. } else { 48. };
    let face = |name: &'static str, tint| {
        rune::text(name)
            .color(c(tint))
            .font(rune::TextStyle::new(size, 700.).family(rune::Family::Named("Space Grotesk")))
    };
    if still {
        return rune::col()
            .gap(5.)
            .child(face("Connect your device", crate::TEXT))
            .child(crate::label(NAMES.join("  ·  "), 13., 600., p.primary).wrap());
    }
    let mut reel = rune::col()
        .absolute(0., 0.)
        .w_full()
        .h(5. * h)
        .a11y_hidden()
        .looping(
            LoopSpec::slide(10., [0., 0.], [0., -4. / 5.]).easing(rune::Easing::Piecewise(STOPS)),
        );
    for (i, name) in NAMES.into_iter().chain([NAMES[0]]).enumerate() {
        reel = reel.child(
            rune::row()
                .h(h)
                .w_full()
                .center_y()
                .child(face(name, p.primary).key(format!("model-name-{i}"))),
        );
    }
    rune::row()
        .w_full()
        .min_w(0.)
        .h(h)
        .gap(if small { 6. } else { 9. })
        .center_y()
        .role("heading")
        .label(format!(
            "Connect your device. Supported models include {}",
            NAMES.join(", ")
        ))
        .child(face("Connect your", crate::TEXT).a11y_hidden())
        .child(
            el().key("model-window")
                .grow(1.)
                .min_w(0.)
                .h(h)
                .clip_rounded(1.)
                .mask_fade_y(0.115, 0.115)
                .child(reel),
        )
}
