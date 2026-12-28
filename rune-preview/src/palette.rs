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
        }
    };
}
impl Palette {
    /// Whether the theme's base surface is light, so glass text can adapt if a light theme is added.
    pub fn is_light(&self) -> bool {
        fn channel(v: u32) -> f32 {
            let s = (v & 0xff) as f32 / 255.;
            if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        }
        0.2126 * channel(self.base >> 16)
            + 0.7152 * channel(self.base >> 8)
            + 0.0722 * channel(self.base)
            > 0.42
    }

    /// Primary readable ink over this palette's glass surfaces.
    pub fn ink(&self) -> u32 {
        if self.is_light() { 0x11151f } else { 0xf7f7fc }
    }

    /// Shared pearl specular highlight for glass rims and top sheen.
    pub fn pearl(&self) -> u32 {
        mix(self.tint, 0xffffff, 0.82)
    }
}
pub const THEMES: [Palette; 16] = [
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
];
