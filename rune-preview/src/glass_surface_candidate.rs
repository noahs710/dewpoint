use crate::{ca, mix, palette::Palette};
use rune::{BackdropBlur, El, col};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glass(pub [u8; 3]);

impl Glass {
    pub const DEFAULT: Self = Self([1, 1, 2]);

    pub fn decode(json: &str) -> Option<Self> {
        let levels = serde_json::from_str::<[u8; 3]>(json).ok()?;
        levels.iter().all(|v| *v <= 2).then_some(Self(levels))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .as_deref()
            .and_then(Self::decode)
            .unwrap_or(Self::DEFAULT)
    }

    pub fn save(self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&self.0)?)?;
        std::fs::rename(tmp, path)
    }

    pub fn sigma(self) -> f32 {
        [0., 12., 26.][self.0[0] as usize]
    }

    pub fn tint(self) -> f32 {
        [0.04, 0.20, 0.51][self.0[1] as usize]
    }

    pub fn light(self) -> f32 {
        [0.12, 0.58, 1.][self.0[2] as usize]
    }
}

pub fn panel(p: Palette) -> El {
    let g = p.glass;
    let l = g.light();
    let pearl = mix(p.tint, 0xffffff, 0.80);
    let surface = col()
        .radius(24.)
        .fill(ca(mix(p.base, 0x060914, 0.70), g.tint()))
        .linear_gradient(
            2.45,
            [
                (0., ca(pearl, 0.07 + 0.17 * l)),
                (0.09, ca(p.tint, 0.05 + 0.072 * l)),
                (0.35, ca(p.tint, 0.035)),
                (0.68, ca(p.blooms[0], 0.028)),
                (0.94, ca(p.tint, 0.046 + 0.026 * l)),
                (1., ca(pearl, 0.05 + 0.12 * l)),
            ],
        )
        .border_linear_gradient(
            1.,
            2.2,
            [
                (0., ca(pearl, 0.10 + 0.29 * l)),
                (0.17, ca(pearl, 0.08 + 0.08 * l)),
                (0.38, ca(p.tint, 0.055)),
                (0.63, ca(p.secondary, 0.07)),
                (0.88, ca(pearl, 0.07 + 0.09 * l)),
                (1., ca(pearl, 0.08 + 0.22 * l)),
            ],
        )
        .box_shadow(rune::Shadow {
            inset: true,
            y: 1.5,
            blur: 5.,
            color: ca(pearl, 0.085 * l),
            ..Default::default()
        })
        .shadow(7., 24., ca(0x030512, 0.22));
    if g.sigma() > 0. {
        surface.backdrop_blur(BackdropBlur::new(g.sigma()).saturate(1.28))
    } else {
        surface
    }
}

pub fn lens(node: El, p: Palette) -> El {
    let l = p.glass.light();
    let pearl = mix(p.tint, 0xffffff, 0.82);
    let edge = |x, y, blur, color| rune::Shadow {
        x,
        y,
        blur,
        color,
        inset: true,
        ..Default::default()
    };
    let node = node
        .fill(ca(p.primary, 0.125))
        .linear_gradient(
            2.82,
            [
                (0., ca(pearl, 0.045 + 0.17 * l)),
                (0.27, ca(p.tint, 0.055 + 0.05 * l)),
                (0.63, ca(p.tint, 0.014)),
                (1., ca(p.primary, 0.13 * l)),
            ],
        )
        .border_linear_gradient(
            1.,
            2.10,
            [
                (0., ca(pearl, 0.15 + 0.42 * l)),
                (0.18, ca(pearl, 0.12 + 0.18 * l)),
                (0.43, ca(p.tint, 0.08)),
                (0.68, ca(p.primary, 0.12)),
                (0.93, ca(pearl, 0.09 + 0.30 * l)),
                (1., ca(pearl, 0.13 + 0.34 * l)),
            ],
        )
        .box_shadow(edge(1., 1.5, 4., ca(pearl, 0.16 * l)))
        .box_shadow(edge(-1., -1., 3., ca(p.primary, 0.14 * l)))
        .shadow(3., 9., ca(0x030615, 0.19));
    if p.glass.sigma() > 0. {
        node.backdrop_blur(BackdropBlur::new(p.glass.sigma() * 0.55).saturate(1.38))
    } else {
        node
    }
}

/// Independent, continuous HUD appearance. These are composited glass styles,
/// not a claim that the desktop behind the transparent window is blurred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudGlass {
    pub tint: u8,
    pub reflection: u8,
}
impl HudGlass {
    pub const CLEAR: Self = Self { tint: 14, reflection: 70 };
    pub const MICA: Self = Self { tint: 64, reflection: 20 };
    pub const ACRYLIC: Self = Self { tint: 36, reflection: 48 };
    pub const DEFAULT: Self = Self::CLEAR;
    pub const PRESETS: [(&str, Self); 3] = [
        ("Clear liquid", Self::CLEAR), ("Mica-like", Self::MICA),
        ("Acrylic-like", Self::ACRYLIC),
    ];

    pub fn decode(json: &str) -> Option<Self> {
        let [tint, reflection] = serde_json::from_str::<[u8; 2]>(json).ok()?;
        (tint <= 100 && reflection <= 100).then_some(Self { tint, reflection })
    }
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().as_deref().and_then(Self::decode)
            .unwrap_or(Self::DEFAULT)
    }
    pub fn save(self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&[self.tint, self.reflection])?)?;
        std::fs::rename(tmp, path)
    }
    pub fn alpha(self) -> f32 { f32::from(self.tint.min(100)) / 100. }
    pub fn light(self) -> f32 { f32::from(self.reflection.min(100)) / 100. }
    pub fn with_drag(self, tint: bool, x: f32, width: f32) -> Self {
        if !x.is_finite() || !width.is_finite() || width <= 0. { return self; }
        let value = (100. * (x / width).clamp(0., 1.)).round() as u8;
        if tint { Self { tint: value, ..self } } else { Self { reflection: value, ..self } }
    }
}
#[cfg(test)]
mod hud_glass_tests {
    use super::*;
    #[test]
    fn hud_glass_presets_are_distinct_and_clear_is_transparent() {
        assert!(HudGlass::CLEAR.alpha() < HudGlass::ACRYLIC.alpha());
        assert!(HudGlass::ACRYLIC.alpha() < HudGlass::MICA.alpha());
        assert_eq!(HudGlass::CLEAR.alpha(), 0.14);
        assert_eq!(HudGlass::MICA.light(), 0.2);
        assert_eq!(HudGlass::decode("[14,70]"), Some(HudGlass::CLEAR));
        assert_eq!(HudGlass::decode("[101,70]"), None);
        assert_eq!(HudGlass::decode("[14,256]"), None);
        assert_eq!(HudGlass::decode("[14,70,22]"), None);
    }
    #[test]
    fn hud_glass_slider_clamps_and_preserves_other_axis() {
        let g = HudGlass::CLEAR;
        assert_eq!(g.with_drag(true, 35., 100.), HudGlass { tint:35, reflection:70 });
        assert_eq!(g.with_drag(false, -1., 100.).reflection, 0);
        assert_eq!(g.with_drag(false, 200., 100.).reflection, 100);
        assert_eq!(g.with_drag(true, f32::NAN, 100.), g);
        assert_eq!(g.with_drag(false, 20., 0.), g);
    }
}
