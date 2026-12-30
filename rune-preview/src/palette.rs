use crate::mix;

// Exact Dewpoint palette values copied from original theme.rs for isolated frontend parity.
#[derive(Clone, Copy)]
pub struct Palette {
    pub arrangement: usize,
    pub glass: crate::glass_surface_candidate::Glass,
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub primary: u32,
    pub secondary: u32,
    pub iris: u32,
    pub base: u32,
    pub bottom: u32,
    pub tint: u32,
    pub blooms: [u32; 3],
    pub atmosphere: u8,
    pub high_contrast: bool,
    pub ambient_wash: bool,
}
macro_rules! palette {
    ($id:literal, $name:literal, $detail:literal, $p:expr, $s:expr, $i:expr,
 $base:expr, $bottom:expr, $tint:expr, $b1:expr, $b2:expr, $b3:expr) => {
        Palette {
            arrangement: 0,
            glass: crate::glass_surface_candidate::Glass::DEFAULT,
            id: $id,
            name: $name,
            detail: $detail,
            primary: $p,
            secondary: $s,
            iris: $i,
            base: $base,
            bottom: $bottom,
            tint: $tint,
            blooms: [$b1, $b2, $b3],
            atmosphere: 100,
            high_contrast: false,
            ambient_wash: false,
        }
    };
}
impl Palette {
    /// A small theme-colored backing, not a gray plate. Limit luminance in
    /// linear light so a translucent card remains legible over the wallpaper.
    pub fn content_surface(&self) -> u32 {
        if self.glass.is_clear_tint() { return 0x020202; }
        limit_luminance(mix(self.base, self.blooms[0], 0.24), 0.012)
    }
    pub fn chrome_surface(&self) -> u32 {
        if self.glass.is_clear_tint() { return 0x020202; }
        limit_luminance(mix(self.base, self.blooms[0], 0.30), 0.017)
    }
    /// Maximum authored wallpaper luminance under ordinary glass. Below
    /// 100% atmosphere the wallpaper blends its dark base with colorful light;
    /// clear material must not impose a dark veil when that light is absent.
    fn glass_backdrop_bound(&self) -> f32 {
        if self.ambient_wash { return crate::background::MAX_WALLPAPER_LUMINANCE; }
        let full = crate::background::MAX_WALLPAPER_LUMINANCE;
        let base = luminance(self.base).max(luminance(self.bottom)).min(full);
        let t = (self.atmosphere as f32 / 100.).clamp(0.,1.);
        base*(1.-t)+full*t
    }
    fn interior_highlight_alpha(&self) -> f32 {
        if self.glass.is_clear_tint() { 0.004 } else { 0.012 }
    }
    pub fn material_alpha(&self, _chrome: bool) -> f32 {
        if self.high_contrast { 1. } else { self.glass.tint() }
    }
    fn surface_luminance(&self, chrome: bool) -> f32 {
        let backing = luminance(if chrome {self.chrome_surface()} else {self.content_surface()});
        let alpha = self.material_alpha(chrome);
        let backdrop = self.glass_backdrop_bound();
        let base = backing * alpha + backdrop * (1. - alpha);
        let highlight = self.interior_highlight_alpha();
        base * (1. - highlight) + highlight
    }
    /// Display-only adaptation for low-contrast custom accents. The source
    /// preference/hex and raw device-light colors are never rewritten.
    pub fn with_readable_accents(mut self) -> Self {
        let surface_l = self.surface_luminance(false).max(self.surface_luminance(true));
        let readable = |accent: u32| -> u32 {
            let qualifies = |color| (luminance(color) + 0.05) / (surface_l + 0.05) >= 4.5;
            if qualifies(accent) { return accent; }
            (1..=100).map(|n| mix(accent, 0xffffff, n as f32 / 100.))
                .find(|&color| qualifies(color)).unwrap_or(0xffffff)
        };
        self.primary = readable(self.primary);
        self.secondary = readable(self.secondary);
        self.iris = readable(self.iris);
        self
    }
    /// Shared pearl specular highlight for glass rims and top sheen.
    pub fn pearl(&self) -> u32 {
        if self.glass.is_clear_tint() { 0xffffff } else { mix(self.tint, 0xffffff, 0.82) }
    }
}
/// WCAG relative luminance calculated from sRGB, not from byte averages.
fn luminance(color: u32) -> f32 {
    let channel = |shift| {
        let v = ((color >> shift) & 255u32) as f32 / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}
pub(crate) fn limit_luminance(color: u32, limit: f32) -> u32 {
    let l = luminance(color);
    if l <= limit { return color; }
    let scale = limit / l;
    let channel = |shift| {
        let value = ((color >> shift) & 255u32) as f32 / 255.;
        (rune::color::srgb_encode(rune::color::srgb_decode(value) * scale) * 255.).floor() as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}
fn contrast(a: u32, b: u32) -> f32 {
    let (a,b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
/// Choose the legible label on a filled accent button, even for dark custom accents.
pub(crate) fn accent_foreground(accent: u32) -> u32 {
    if contrast(accent, 0x000000) >= contrast(accent, 0xffffff) { 0x000000 } else { 0xffffff }
}

pub const THEMES: [Palette; 26] = [
    palette!(
        "aurora",
        "Dewpoint Aurora",
        "Signature lime / cool ink",
        0xd3f57c,
        0x79e8e4,
        0xbca3ff,
        0x06060c,
        0x0b0a16,
        0xe0ebff,
        0x6270e8,
        0x48b0be,
        0xa978d5
    ),
    palette!(
        "nord",
        "Nordic Frost",
        "Nord-inspired glacial blue",
        0x88d8e2,
        0xb9dcea,
        0xaebdeb,
        0x0b1220,
        0x162334,
        0xd4e9f7,
        0x5687a8,
        0x598faa,
        0x7b89b1
    ),
    palette!(
        "tokyo-night",
        "Tokyo Night",
        "Indigo city after rain",
        0x9ebaff,
        0x84e4f5,
        0xd0adff,
        0x0b1020,
        0x171731,
        0xe2ddff,
        0x5369d7,
        0x468aa6,
        0x8857c7
    ),
    palette!(
        "mocha",
        "Mocha Dream",
        "Catppuccin-inspired pastels",
        0xf5c2e7,
        0x9ce6d4,
        0xcbb0ff,
        0x161222,
        0x231a33,
        0xf0dff7,
        0xb67bbf,
        0x63a7a0,
        0x8064b0
    ),
    palette!(
        "dracula",
        "Night Ritual",
        "Dracula-inspired violet and mint",
        0xc6a5ff,
        0x82edbf,
        0xff9edd,
        0x100b1e,
        0x1f1734,
        0xf0e1ff,
        0x744cb0,
        0x53a08c,
        0xae548e
    ),
    palette!(
        "solarized",
        "Solarized Deep",
        "Petrol glass and mellow amber",
        0xf6d28d,
        0x8cdad6,
        0xaab7ff,
        0x061b20,
        0x0c272f,
        0xd6eadf,
        0x35848a,
        0x426f8d,
        0xb18a4b
    ),
    palette!(
        "gruvbox",
        "Retro Ember",
        "Gruvbox-inspired vintage warmth",
        0xf9c377,
        0xa6dcab,
        0xe1a6d5,
        0x1a120d,
        0x2a1f15,
        0xf5e6cf,
        0xb47148,
        0x6e9b69,
        0xb48f48
    ),
    palette!(
        "oceanic",
        "Oceanic Glass",
        "Material-inspired midnight teal",
        0x8cf2dd,
        0x91cff8,
        0xb8baff,
        0x06141b,
        0x10272f,
        0xcee9eb,
        0x387ca1,
        0x40b39d,
        0x5968b1
    ),
    palette!(
        "graphite",
        "Graphite",
        "Monochrome architectural glass",
        0xe4e8ee,
        0xc9d8e7,
        0xc6c9d8,
        0x0c0d10,
        0x1a1c23,
        0xe4e9ed,
        0x606e86,
        0x657580,
        0x79808e
    ),
    palette!(
        "rose",
        "Rose Quartz",
        "Dusty rose and warm champagne",
        0xffb8d3,
        0xffdead,
        0xe6baff,
        0x190b17,
        0x281827,
        0xffe0ec,
        0xc26389,
        0xc88970,
        0x9764b3
    ),
    palette!(
        "forest",
        "Forest Mist",
        "Botanical green and soft sage",
        0xb5f1a1,
        0x84d8c6,
        0xe0dfa4,
        0x08150f,
        0x17281b,
        0xe2f3df,
        0x6aa85a,
        0x399782,
        0x869655
    ),
    palette!(
        "ember",
        "Ember Glass",
        "Burnished copper and honey",
        0xffbc7c,
        0xffdab0,
        0xffa4b9,
        0x190d0b,
        0x2c1817,
        0xffe8d8,
        0xbc613f,
        0xb68a48,
        0xb35569
    ),
    palette!(
        "vaporwave",
        "Vaporwave",
        "Neon magenta / digital cyan",
        0xffa5ea,
        0x7ff1f1,
        0xc3acff,
        0x130b24,
        0x25143b,
        0xf3dcff,
        0xbc48b6,
        0x4eabb7,
        0x7c56d1
    ),
    palette!(
        "lavender",
        "Lavender Haze",
        "Soft lilac and moonlight",
        0xe1c1ff,
        0xaedfdc,
        0xc2b5fb,
        0x121021,
        0x221c34,
        0xeddefa,
        0x875fc5,
        0x6aa9b2,
        0x9d7ab3
    ),
    palette!(
        "sapphire",
        "Sapphire",
        "Electric blue / icy cyan",
        0x9dc4ff,
        0x7fe6ff,
        0xa8b6ff,
        0x070e21,
        0x101d37,
        0xe0edff,
        0x3c6acb,
        0x398fac,
        0x5b70c5
    ),
    palette!(
        "jade",
        "Jade & Gold",
        "Polished jade and warm metal",
        0xa7f2cc,
        0xf2da8a,
        0xa9d9ec,
        0x081714,
        0x162b25,
        0xe0f0df,
        0x3a9d75,
        0xb59b4c,
        0x5194a1
    ),
    palette!("emberline", "Emberline", "Molten copper over ash", 0xff9a5c, 0xffc46b, 0xff6b81, 0x140a08, 0x1f0f0a, 0xffe3d3, 0xb34724, 0x8a5a2b, 0x66262e),
    palette!("verdant", "Verdant", "Moss and morning mist", 0x9fe8a8, 0x5ec8a0, 0xd8f3b0, 0x07130c, 0x0c1f12, 0xe2f7e4, 0x2e7d4f, 0x6db36a, 0x9db380),
    palette!("ultraviolet", "Ultraviolet", "Neon violet cyber glow", 0xc77dff, 0x00e5ff, 0xff4ecd, 0x0d0218, 0x160330, 0xf0d9ff, 0x7b2ff7, 0x00b8d9, 0xf72c9d),
    palette!("solar-flare", "Solar Flare", "Corona gold and plasma", 0xffd166, 0xff8c42, 0xfff3b0, 0x170d02, 0x241203, 0xfff1d6, 0xd97904, 0xf2a007, 0xbf5700),
    palette!("deep-sea", "Deep Sea", "Abyssal teal depths", 0x4dd0e1, 0x26a69a, 0xa7ffeb, 0x02141a, 0x04222e, 0xd8fbff, 0x07748c, 0x0b9d8a, 0x2a9d8f),
    palette!("sakura", "Sakura", "Cherry blossom dawn", 0xffb7c5, 0xff8fab, 0xffe5ec, 0x1c0d13, 0x2a121c, 0xfff0f3, 0xd96c85, 0xe5989b, 0xb5838d),
    palette!("carbon", "Carbon", "Graphite monochrome", 0xe8e8e8, 0x9e9e9e, 0xffffff, 0x0a0a0a, 0x141414, 0xf5f5f5, 0x3a3a3a, 0x555555, 0x2b2b2b),
    palette!("lagoon", "Lagoon", "Tropical shallows", 0x64ffda, 0xffab91, 0x84ffff, 0x04201c, 0x07332b, 0xe0fff8, 0x26a69a, 0xe08a6d, 0x1de9b6),
    palette!("monarch", "Monarch", "Royal purple and gold", 0xffd700, 0xc9bfff, 0xffe680, 0x150a24, 0x1f1033, 0xfff3c4, 0x6a1fb8, 0x9a7b2d, 0x4b2a85),
    palette!("obsidian-gold", "Obsidian Gold", "Black glass, gold vein", 0xf5c542, 0xd4af37, 0xfff2cc, 0x050505, 0x0d0c08, 0xffedb5, 0x8a6d1f, 0x33270a, 0x5c4a12),];

#[cfg(test)]
mod hig_contrast_tests {
    use super::*;
    #[test]
    fn all_stock_glass_layers_meet_normal_text_contrast() {
        for p in THEMES {
            for tone in 0..=2 {
                for ambient_wash in [false,true] {
                    let p = Palette { glass: crate::glass_surface_candidate::Glass::from_levels([1,tone,2]), ambient_wash, ..p };
                    let safe = p.with_readable_accents();
                    for chrome in [false,true] {
                        let surface_l = p.surface_luminance(chrome);
                        for color in [crate::TEXT, crate::MUTED, crate::DIM, safe.primary, safe.secondary] {
                            assert!((luminance(color)+0.05)/(surface_l+0.05) >= 4.5-0.0001, "{}: #{color:06x}", p.name);
                        }
                    }
                }
            }
            assert!(p.material_alpha(false) < 0.85 && p.material_alpha(true) < 0.9, "default glass must reveal wallpaper");
            let high = Palette { high_contrast: true, ..p };
            assert_eq!(high.material_alpha(false),1.);
            assert_eq!(high.material_alpha(true),1.);
        }
    }
    #[test]
    fn render_adapts_dark_custom_accent_without_mutating_the_source_palette() {
        let source = Palette { primary: 0x000021, ..THEMES[0] };
        let safe = source.with_readable_accents();
        assert_eq!(source.primary, 0x000021);
        assert_ne!(safe.primary, source.primary);
        assert!(contrast(safe.primary, source.content_surface()) >= 4.5);
        assert_eq!(safe.base, source.base);
        assert_eq!(safe.glass, source.glass);
        assert_eq!(safe.atmosphere, source.atmosphere);
    }
    #[test]
    fn clear_tint_has_neutral_backing_and_less_optical_veil() {
        for p in THEMES {
            let clear = Palette { glass: crate::glass_surface_candidate::Glass::from_levels([1,0,2]), ..p };
            let smoked = Palette { glass: crate::glass_surface_candidate::Glass::from_levels([1,1,2]), ..p };
            let dark = Palette { glass: crate::glass_surface_candidate::Glass::from_levels([1,2,2]), ..p };
            for chrome in [false,true] {
                let backing = if chrome { clear.chrome_surface() } else { clear.content_surface() };
                assert_eq!(backing,0x020202,"{} Clear must not color its backdrop",p.name);
                assert!(clear.material_alpha(chrome) + 0.10 < smoked.material_alpha(chrome));
                assert!(smoked.material_alpha(chrome) < dark.material_alpha(chrome));
                assert!((luminance(crate::DIM)+0.05)/(clear.surface_luminance(chrome)+0.05) >= 4.5-0.0001);
                let unlit = Palette { atmosphere: 0, ..clear };
                assert_eq!(unlit.material_alpha(chrome), 0.);
                assert_eq!(clear.material_alpha(chrome), 0.);
            }
        }
    }
    #[test]
    fn custom_action_accent_foreground_preserves_contrast() {
        for r in (0u32..=255).step_by(17) {
            for g in (0u32..=255).step_by(17) {
                for b in (0u32..=255).step_by(17) {
                    let accent = (r << 16) | (g << 8) | b;
                    assert!(contrast(accent, accent_foreground(accent)) >= 4.5);
                }
            }
        }
    }
}
