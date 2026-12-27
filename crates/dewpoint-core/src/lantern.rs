use crate::codec::{Rgb, ANIM_BREATHING, ANIM_CIRCLING, ANIM_CIRCLING_SLOW, ANIM_RISING, ANIM_STEADY};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanternKind {
    Static,
    Breathing,
    Flicker,
    Campfire,
    NightLight,
    Rainbow,
    Waterfall,
    Disco,
    Aurora,
    Pulse,
    Strobe,
    Fireworks,
    Meteor,
    Tide,
    Glitter,
}

impl LanternKind {
    pub const ALL: [LanternKind; 15] = [
        LanternKind::Static,
        LanternKind::Breathing,
        LanternKind::Flicker,
        LanternKind::Campfire,
        LanternKind::NightLight,
        LanternKind::Rainbow,
        LanternKind::Waterfall,
        LanternKind::Disco,
        LanternKind::Aurora,
        LanternKind::Pulse,
        LanternKind::Strobe,
        LanternKind::Fireworks,
        LanternKind::Meteor,
        LanternKind::Tide,
        LanternKind::Glitter,
    ];

    pub fn id(self) -> &'static str {
        match self {
            LanternKind::Static => "static",
            LanternKind::Breathing => "breathing",
            LanternKind::Flicker => "flicker",
            LanternKind::Campfire => "campfire",
            LanternKind::NightLight => "night_light",
            LanternKind::Rainbow => "rainbow",
            LanternKind::Waterfall => "waterfall",
            LanternKind::Disco => "disco",
            LanternKind::Aurora => "aurora",
            LanternKind::Pulse => "pulse",
            LanternKind::Strobe => "strobe",
            LanternKind::Fireworks => "fireworks",
            LanternKind::Meteor => "meteor",
            LanternKind::Tide => "tide",
            LanternKind::Glitter => "glitter",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            LanternKind::Static => "Static",
            LanternKind::Breathing => "Breathing",
            LanternKind::Flicker => "Candle Flicker",
            LanternKind::Campfire => "Campfire",
            LanternKind::NightLight => "Night Light",
            LanternKind::Rainbow => "Rainbow Flow",
            LanternKind::Waterfall => "Waterfall",
            LanternKind::Disco => "Disco",
            LanternKind::Aurora => "Aurora",
            LanternKind::Pulse => "Pulse",
            LanternKind::Strobe => "Strobe",
            LanternKind::Fireworks => "Fireworks",
            LanternKind::Meteor => "Meteor",
            LanternKind::Tide => "Tide",
            LanternKind::Glitter => "Glitter",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            LanternKind::Static => "One solid color, steady and calm.",
            LanternKind::Breathing => "Slow swell in and out on the device's native breathing curve.",
            LanternKind::Flicker => "Candle-like jitter with warm amber shifts.",
            LanternKind::Campfire => "Slow swelling orange and red, like embers breathing.",
            LanternKind::NightLight => "Dim breathing warmth that stays easy on the eyes.",
            LanternKind::Rainbow => "Hue wheel stepping smoothly around the spectrum.",
            LanternKind::Waterfall => "A cyan wave that rises and falls like flowing water.",
            LanternKind::Disco => "Party Mode spectrum or a spiraling palette.",
            LanternKind::Aurora => "Emerald, cyan and violet drifting on a slow loop.",
            LanternKind::Pulse => "Smooth sine pulse between the base and accent color.",
            LanternKind::Strobe => "Sharp on and off flashes for high-energy moments.",
            LanternKind::Fireworks => "Bursts of bright color with fading sparks and dark pauses.",
            LanternKind::Meteor => "A traveling glow with a fading tail that loops around.",
            LanternKind::Tide => "A slow sinusoidal teal wave rolling in and out.",
            LanternKind::Glitter => "Random sparkles twinkling around the base color.",
        }
    }

    pub fn from_id(id: &str) -> Option<LanternKind> {
        LanternKind::ALL.into_iter().find(|k| k.id() == id)
    }
}

/// Tunable parameters for LED effects (speed multiplier, intensity, brightness scale, palette).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedParams {
    pub speed: f32,
    pub intensity: f32,
    pub brightness: f32,
    pub palette: Option<String>,
    pub secondary: Option<Rgb>,
}

impl Default for LedParams {
    fn default() -> Self {
        Self { speed: 1.0, intensity: 1.0, brightness: 1.0, palette: None, secondary: None }
    }
}

impl LedParams {
    /// Clamp every field into its supported range. Non-finite numbers fall back to 1.0.
    /// Unknown palette ids (not present in PALETTES) become None. Secondary is kept as given.
    pub fn normalized(&self) -> Self {
        fn finite_or_one(v: f32) -> f32 {
            if v.is_finite() { v } else { 1.0 }
        }
        let speed = finite_or_one(self.speed).clamp(0.25, 3.0);
        let intensity = finite_or_one(self.intensity).clamp(0.0, 1.0);
        let brightness = finite_or_one(self.brightness).clamp(0.2, 1.0);
        let palette = self.palette.as_deref().and_then(|id| palette(id).map(|p| p.id.to_string()));
        Self { speed, intensity, brightness, palette, secondary: self.secondary }
    }
}

/// Named colour palette used by LED effects.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub colors: &'static [(u8, u8, u8)],
}

const AURORA_PALETTE: [(u8, u8, u8); 4] = [(0, 255, 136), (0, 230, 255), (130, 60, 255), (20, 240, 180)];

pub const PALETTES: &[Palette] = &[
    Palette { id: "aurora", name: "Aurora", colors: &AURORA_PALETTE },
    Palette {
        id: "sunset",
        name: "Sunset",
        colors: &[(255, 94, 77), (255, 154, 60), (255, 209, 102), (194, 59, 132)],
    },
    Palette {
        id: "ocean",
        name: "Ocean",
        colors: &[(4, 52, 96), (0, 128, 180), (0, 200, 220), (120, 240, 230)],
    },
    Palette {
        id: "forest",
        name: "Forest",
        colors: &[(22, 74, 42), (46, 139, 74), (128, 190, 80), (220, 230, 120)],
    },
    Palette {
        id: "neon",
        name: "Neon",
        colors: &[(255, 0, 170), (0, 255, 240), (150, 0, 255), (255, 240, 0)],
    },
    Palette {
        id: "ember",
        name: "Ember",
        colors: &[(140, 24, 8), (255, 84, 16), (255, 160, 32), (255, 224, 120)],
    },
    Palette {
        id: "ice",
        name: "Ice",
        colors: &[(190, 230, 255), (110, 190, 250), (200, 245, 255), (60, 120, 220)],
    },
    Palette {
        id: "candy",
        name: "Candy",
        colors: &[(255, 105, 180), (255, 190, 220), (120, 220, 255), (255, 240, 150), (190, 130, 255)],
    },
    Palette {
        id: "lavender",
        name: "Lavender",
        colors: &[(74, 58, 140), (140, 110, 220), (190, 160, 255), (235, 220, 255)],
    },
    Palette {
        id: "mono",
        name: "Mono",
        colors: &[(60, 60, 60), (140, 140, 140), (255, 255, 255)],
    },
    Palette {
        id: "tropical",
        name: "Tropical",
        colors: &[(255, 70, 120), (255, 170, 60), (50, 220, 150), (0, 170, 230)],
    },
    Palette {
        id: "galaxy",
        name: "Galaxy",
        colors: &[(24, 16, 70), (90, 40, 180), (200, 70, 220), (60, 180, 255), (240, 230, 255)],
    },
];

pub fn palette(id: &str) -> Option<Palette> {
    PALETTES.iter().copied().find(|p| p.id == id)
}

pub fn palette_hexes(p: &Palette) -> Vec<String> {
    p.colors.iter().map(|c| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)).collect()
}

/// One frame to push to the device's lantern color field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LanternFrame {
    pub rgb: Rgb,
    /// Reserved for compact RGB frames.
    pub raw: Option<[u8; 8]>,
    /// How long to hold this frame before computing the next.
    pub hold_ms: u64,
    /// Optional brightness divisor (0..=255) for effects that dim the LEDs.
    pub brightness: Option<u8>,
}

fn hash64(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ceb9fe1a85ec53);
    x ^= x >> 33;
    x
}

fn hash_f(x: u64) -> f64 {
    (hash64(x) >> 11) as f64 / (1u64 << 53) as f64
}

pub fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn scale(c: (f64, f64, f64), k: f64) -> (u8, u8, u8) {
    (
        (c.0 * k).round().clamp(0.0, 255.0) as u8,
        (c.1 * k).round().clamp(0.0, 255.0) as u8,
        (c.2 * k).round().clamp(0.0, 255.0) as u8,
    )
}

fn rgb_of(c: (u8, u8, u8), anim: u8) -> Rgb {
    Rgb { r: c.0, g: c.1, b: c.2, anim }
}

/// Cyclic floating-point sample of a palette at fractional index pos (wraps around).
fn pal_at_f(colors: &[(u8, u8, u8)], pos: f64) -> (f64, f64, f64) {
    let n = colors.len();
    if n == 0 {
        return (0.0, 0.0, 0.0);
    }
    let p = pos.rem_euclid(n as f64);
    let floor = p.floor();
    let i = (floor as usize) % n;
    let u = p - floor;
    let a = colors[i];
    let b = colors[(i + 1) % n];
    (
        a.0 as f64 + (b.0 as f64 - a.0 as f64) * u,
        a.1 as f64 + (b.1 as f64 - a.1 as f64) * u,
        a.2 as f64 + (b.2 as f64 - a.2 as f64) * u,
    )
}

/// Rounded u8 version of pal_at_f.
fn pal_at(colors: &[(u8, u8, u8)], pos: f64) -> (u8, u8, u8) {
    let (r, g, b) = pal_at_f(colors, pos);
    (
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
    )
}

/// Blend two colors by k (0.0 = a, 1.0 = b, endpoints are exact).
fn lerp_rgb(a: (u8, u8, u8), b: (u8, u8, u8), k: f64) -> (u8, u8, u8) {
    let k = k.clamp(0.0, 1.0);
    if k <= 0.0 {
        return a;
    }
    if k >= 1.0 {
        return b;
    }
    (
        (a.0 as f64 * (1.0 - k) + b.0 as f64 * k).round().clamp(0.0, 255.0) as u8,
        (a.1 as f64 * (1.0 - k) + b.1 as f64 * k).round().clamp(0.0, 255.0) as u8,
        (a.2 as f64 * (1.0 - k) + b.2 as f64 * k).round().clamp(0.0, 255.0) as u8,
    )
}

/// Scale an 8-bit color by a factor; 1.0 returns the color untouched.
fn dim(c: (u8, u8, u8), k: f64) -> (u8, u8, u8) {
    if k >= 1.0 {
        return c;
    }
    scale((c.0 as f64, c.1 as f64, c.2 as f64), k.clamp(0.0, 1.0))
}

/// Convert a base hold time to wire hold time: speed compresses timing, clamped to 60..=1500 ms.
fn hold_for(hold_base: f64, speed: f64) -> u64 {
    (hold_base / speed).round().clamp(60.0, 1500.0) as u64
}

/// Combine steady/effect colors with intensity, brightness and device brightness into a frame.
fn finish(
    steady: (u8, u8, u8),
    effect: (u8, u8, u8),
    anim: u8,
    hold_base: f64,
    speed: f64,
    intensity: f64,
    brightness: f64,
    device_brightness: Option<u8>,
) -> LanternFrame {
    let (c, anim) = if intensity <= 0.0 {
        (steady, ANIM_STEADY)
    } else if intensity >= 1.0 {
        (effect, anim)
    } else {
        (lerp_rgb(steady, effect, intensity), anim)
    };
    LanternFrame {
        rgb: rgb_of(dim(c, brightness), anim),
        raw: None,
        hold_ms: hold_for(hold_base, speed),
        brightness: device_brightness,
    }
}

const PARTY: [(u8, u8, u8); 32] = [
    (255, 0, 0), (255, 48, 0), (255, 96, 0), (255, 144, 0),
    (255, 192, 0), (255, 240, 0), (224, 255, 0), (176, 255, 0),
    (128, 255, 0), (80, 255, 0), (32, 255, 0), (0, 255, 16),
    (0, 255, 64), (0, 255, 112), (0, 255, 160), (0, 255, 208),
    (0, 255, 255), (0, 208, 255), (0, 160, 255), (0, 112, 255),
    (0, 64, 255), (0, 16, 255), (32, 0, 255), (80, 0, 255),
    (128, 0, 255), (176, 0, 255), (224, 0, 255), (255, 0, 240),
    (255, 0, 192), (255, 0, 144), (255, 0, 96), (255, 0, 48),
];

pub(crate) struct Mood {
    pub speed: u8,
    pub anim: u8,
    pub phase: (u8, u8),
    pub offsets: [u32; 20],
    pub colors: [u8; 96],
    pub len: u8,
}

fn mood_sample(stops: &[(u8, u8, u8)], index: usize, hold: f32) -> (u8, u8, u8) {
    use ::palette::{FromColor, Hsluv, Luv, Mix, Srgb};

    let a = stops[index / 5];
    let b = stops[(index / 5 + 1) % stops.len()];
    if index % 5 == 0 || a == b { return a }
    let t = ((index % 5) as f32 / 5.0 - hold * 0.5) / (1.0 - hold);
    let luv = |(r, g, b)| Luv::from_color(Srgb::new(r, g, b).into_format::<f32>());
    let mixed = luv(a).mix(luv(b), t * t * (3.0 - 2.0 * t));
    Srgb::from_color(Hsluv::from_color(mixed)).into_format::<u8>().into_components()
}

pub(crate) fn mood(kind: LanternKind, base: Rgb, p: &LedParams) -> Option<Mood> {
    use LanternKind::*;
    if p.intensity == 0.0 { return None }
    let palette = p.palette.as_deref().and_then(palette).map(|v| v.colors);
    let cycle = match kind {
        Flicker => 1800,
        Campfire => 3800,
        Pulse => 2000,
        Tide => 3200,
        _ => 0,
    };
    if cycle != 0 {
        let mut table = Mood {
            speed: (128000.0 * p.speed / cycle as f32).round().clamp(1.0, 255.0) as u8,
            anim: ANIM_STEADY, phase: (0, 0), offsets: [0; 20], colors: [0; 96], len: 30,
        };
        let sample = LedParams { speed: 1.0, ..p.clone() };
        for (i, out) in table.colors[..90].chunks_exact_mut(3).enumerate() {
            let rgb = frame_with(kind, base, i as u64 * cycle / 30, 0x5EED_DAB1, &sample).rgb;
            out.copy_from_slice(&[rgb.r, rgb.g, rgb.b]);
        }
        return Some(table);
    }
    let party = kind == Disco && palette.is_none();
    let rgb = (base.r, base.g, base.b);
    let single = [rgb];
    let stops: &[_] = match kind {
        Disco => palette.unwrap_or(&PARTY),
        Rainbow => palette.unwrap_or(&[(255, 0, 0), (255, 255, 0), (0, 255, 0), (0, 255, 255), (0, 0, 255), (255, 0, 255)]),
        Aurora => palette.unwrap_or(&AURORA_PALETTE),
        Waterfall => palette.unwrap_or(&[(0, 100, 155), (0, 200, 255)]),
        Static | Breathing | NightLight => {
            let c = frame_with(kind, base, 0, 0, p).rgb;
            let mut m = Mood {
                speed: (40.0 * p.speed).round() as u8,
                anim: c.anim,
                phase: (0, 0),
                offsets: [0; 20],
                colors: [0; 96],
                len: 5,
            };
            if kind == Static {
                m.speed = 64;
                m.phase = (0, 1);
                m.offsets[16..19].fill(65536);
                m.len = 32;
                m.colors[..3].copy_from_slice(&[c.r, c.g, c.b]);
            } else {
                for out in m.colors[..15].chunks_exact_mut(3) {
                    out.copy_from_slice(&[c.r, c.g, c.b]);
                }
            }
            return Some(m);
        }
        Meteor if p.secondary.is_none() => palette.unwrap_or(&single),
        _ => return None,
    };
    let n = stops.len() as u8;
    let mut m = Mood {
        speed: (p.speed * if party { 32.0 } else if kind == Meteor { 64.0 } else { 40.0 }).round() as u8,
        anim: ANIM_STEADY, phase: (0, 0), offsets: [0; 20],
        colors: [0; 96], len: if party { 0 } else { 5 * n },
    };
    match kind {
        Disco if party => m.offsets = [98304, 120149, 10923, 32768, 54613, 76459, 98304, 65536, 65536, 32768, 18204, 7282, 123790, 112868, 123790, 112868, 0, 0, 0, 0],
        Disco => m.offsets = [15360, 18773, 1707, 5120, 8533, 11947, 15360, 10240, 10240, 5120, 2844, 1138, 853, 19627, 19342, 17636, 0, 0, 0, 0].map(|v| v * u32::from(n)),
        Waterfall => m.offsets = [20480, 20480, 20480, 20480, 20480, 20480, 15930, 9100, 11835, 15930, 0, 0, 6825, 6825, 0, 0, 20480, 20480, 20480, 20480],
        Meteor => {
            m.anim = ANIM_CIRCLING;
            m.phase = (1, n);
        }
        _ => {}
    }
    let rest = palette.map_or(rgb, |v| v[0]);
    for (i, out) in m.colors.chunks_exact_mut(3).take(if party { 32 } else { m.len as usize }).enumerate() {
        let c = if party { PARTY[i] } else {
            let hold = if matches!(kind, Meteor | Rainbow | Aurora) { 0.3 } else { 0.0 };
            mood_sample(stops, i, hold)
        };
        let (r, g, b) = dim(lerp_rgb(rest, c, p.intensity as f64), p.brightness as f64);
        out.copy_from_slice(&[r, g, b]);
    }
    Some(m)
}

/// Compute the lantern frame for the given effect at time t (ms since effect start).
/// Deterministic: same inputs always yield the same frame.
/// Equivalent to frame_with with default LedParams.
pub fn frame(kind: LanternKind, base: Rgb, t_ms: u64, seed: u64) -> LanternFrame {
    frame_with(kind, base, t_ms, seed, &LedParams::default())
}

/// Compute a lantern frame with tunable parameters. Deterministic for identical inputs.
///
/// Semantics (after LedParams::normalized):
/// - speed (0.25..=3.0): effective time is t_ms * speed and base hold times are divided by
///   speed. Frames always hold between 60 and 1500 ms.
/// - brightness (0.2..=1.0): scales all RGB channels. Night Light additionally keeps the
///   device's dim brightness byte at 40 * brightness (8..=40); other effects leave
///   LanternFrame.brightness as None.
/// - intensity (0..=1): blends between the steady resting color and the full effect color.
///   At 0.0 every effect returns the steady resting color (the base color, or the
///   first palette color when the effect uses a palette) with ANIM_STEADY, independent of
///   time and seed. At 1.0 the effect runs at full amplitude.
/// - palette: selects colors for Static, Breathing, Disco, Rainbow, Aurora, Waterfall, Campfire,
///   Fireworks, Meteor, Tide and Glitter. Aurora defaults to the aurora palette when none is
///   given. Flicker, Night Light, Pulse and Strobe ignore palettes.
/// - secondary: accent blended in by Pulse (oscillates base <-> secondary), Strobe
///   (alternates base <-> secondary), Tide (waves secondary <-> crest) and Meteor (tail color).
pub fn frame_with(kind: LanternKind, base: Rgb, t_ms: u64, seed: u64, params: &LedParams) -> LanternFrame {
    let p = params.normalized();
    let base_c = (base.r, base.g, base.b);
    let pal_colors: Option<&'static [(u8, u8, u8)]> = p.palette.as_deref().and_then(palette).map(|pal| pal.colors);
    // Steady resting color: first palette color when a palette is supplied, else base.
    let pal_first = pal_colors.map(|c| c[0]).unwrap_or(base_c);
    let intensity = p.intensity as f64;
    let brightness = p.brightness as f64;
    let speed = p.speed as f64;
    let te = t_ms as f64 * speed;
    let sec = p.secondary.map(|s| (s.r, s.g, s.b));

    match kind {
        LanternKind::Static => {
            finish(pal_first, pal_first, ANIM_STEADY, 1000.0, speed, intensity, brightness, None)
        }
        LanternKind::Breathing => {
            finish(pal_first, pal_first, ANIM_BREATHING, 1000.0, speed, intensity, brightness, None)
        }
        LanternKind::NightLight => {
            let device_brightness = (40.0 * brightness).round().clamp(1.0, 255.0) as u8;
            finish(base_c, (255, 150, 70), ANIM_BREATHING, 1200.0, speed, intensity, brightness, Some(device_brightness))
        }
        LanternKind::Flicker => {
            let x = te / 300.0;
            let i = x.floor() as u64;
            let f = x.fract();
            let candle = |k: u64| {
                let stamp = k % 6;
                let warmth = hash_f(seed.wrapping_add(stamp * 7919));
                let bright = 0.55 + 0.45 * hash_f(seed ^ (stamp * 104729));
                scale((255.0, 152.0 + 78.0 * warmth, 54.5 + 45.5 * warmth), bright)
            };
            let e = lerp_rgb(candle(i), candle(i + 1), f * f * (3.0 - 2.0 * f));
            finish(base_c, e, ANIM_STEADY, 60.0, speed, intensity, brightness, None)
        }
        LanternKind::Campfire => {
            let phase = (te / 1000.0) * TAU / 1.9;
            let k = (0.62 + 0.3 * ((phase * 1.5).sin() * 0.6 + (phase * 0.5 + 1.1).sin() * 0.4)).clamp(0.0, 1.0);
            let e = match pal_colors {
                Some(cols) => {
                    let c = pal_at_f(cols, (phase / TAU) * cols.len() as f64);
                    scale(c, 0.55 + 0.45 * k)
                }
                None => {
                    let r = 255.0 * k;
                    let g = (112.0 + 38.0 * phase.sin()) * k;
                    let b = 26.0 * k;
                    (r as u8, g as u8, b as u8)
                }
            };
            let te_u = te.floor() as u64;
            let hold_base = 250 + (hash64(seed ^ te_u.rotate_left(7)) % 350);
            finish(pal_first, e, ANIM_RISING, hold_base as f64, speed, intensity, brightness, None)
        }
        LanternKind::Rainbow => {
            let e = match pal_colors {
                Some(cols) => pal_at(cols, (te / 7000.0) * cols.len() as f64),
                None => {
                    let step = te / 350.0;
                    let h = (step * 18.0) % 360.0;
                    hsv_to_rgb(h, 0.92, 0.95)
                }
            };
            finish(pal_first, e, ANIM_CIRCLING, 350.0, speed, intensity, brightness, None)
        }
        LanternKind::Waterfall => {
            let phase = (te / 1000.0) * TAU / 2.4;
            let k = 0.55 + 0.45 * (0.5 + 0.5 * phase.sin());
            let e = match pal_colors {
                Some(cols) => scale(pal_at_f(cols, (phase / TAU) * cols.len() as f64), k),
                None => {
                    let c = (0.0, 200.0 * k, 255.0 * k);
                    (c.0 as u8, c.1 as u8, c.2 as u8)
                }
            };
            finish(pal_first, e, ANIM_RISING, 380.0, speed, intensity, brightness, None)
        }
        LanternKind::Disco => {
            let colors = pal_colors.unwrap_or(&PARTY);
            let c = pal_at(colors, te * colors.len() as f64 / 4000.0);
            finish(pal_first, c, ANIM_STEADY, 180.0, speed, intensity, brightness, None)
        }
        LanternKind::Aurora => {
            let cols: &'static [(u8, u8, u8)] = pal_colors.unwrap_or(&AURORA_PALETTE);
            let phase = (te / 1000.0) * TAU / 8.0;
            let pos = (phase / TAU).rem_euclid(1.0) * cols.len() as f64;
            let c = pal_at_f(cols, pos);
            let pulse = 0.82 + 0.18 * (phase * 3.0).sin();
            let e = scale(c, pulse);
            finish(pal_first, e, ANIM_CIRCLING_SLOW, 600.0, speed, intensity, brightness, None)
        }
        LanternKind::Pulse => {
            let phase = (te / 1000.0) * TAU / 2.0;
            let s = 0.5 + 0.5 * phase.sin();
            let e = match sec {
                Some(accent) => lerp_rgb(base_c, accent, s),
                None => dim(base_c, 0.3 + 0.7 * s),
            };
            finish(base_c, e, ANIM_BREATHING, 80.0, speed, intensity, brightness, None)
        }
        LanternKind::Strobe => {
            let slot = (te / 250.0).floor() as u64;
            let e = if slot % 2 == 0 {
                base_c
            } else {
                match sec {
                    Some(accent) => accent,
                    None => dim(base_c, 0.12),
                }
            };
            finish(base_c, e, ANIM_STEADY, 250.0, speed, intensity, brightness, None)
        }
        LanternKind::Fireworks => {
            const PERIOD: f64 = 1200.0;
            const RISE: f64 = 120.0;
            const LIFE: f64 = 900.0;
            let burst = (te / PERIOD).floor() as u64;
            let local = te.rem_euclid(PERIOD);
            let env = if local < RISE {
                local / RISE
            } else if local < LIFE {
                let f = 1.0 - (local - RISE) / (LIFE - RISE);
                f * f
            } else {
                0.0
            };
            let e = if env <= 0.0 {
                (0, 0, 0)
            } else {
                let hb = hash_f(seed ^ burst.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5);
                let col = match pal_colors {
                    Some(cols) => {
                        let i = (hb * cols.len() as f64) as usize % cols.len();
                        let j = (i + 1) % cols.len();
                        let mix = hash_f(seed ^ burst.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ 0x5A5A);
                        lerp_rgb(cols[i], cols[j], 0.3 + 0.7 * mix)
                    }
                    None => hsv_to_rgb(hb * 360.0, 0.9, 1.0),
                };
                let slot = (te / 70.0).floor() as u64;
                let spark = 0.6 + 0.4 * hash_f(seed ^ burst.wrapping_mul(0x94D0_49BB_1331_11EB) ^ slot);
                scale((col.0 as f64, col.1 as f64, col.2 as f64), (env * spark).clamp(0.0, 1.0))
            };
            finish(pal_first, e, ANIM_RISING, 70.0, speed, intensity, brightness, None)
        }
        LanternKind::Meteor => {
            const CYCLE: f64 = 1600.0;
            let local = te.rem_euclid(CYCLE) / CYCLE;
            let head = match pal_colors {
                Some(cols) => pal_at(cols, (te / 6400.0) * cols.len() as f64),
                None => hsv_to_rgb(te / 1000.0 * 72.0, 0.9, 1.0),
            };
            let tail = sec.unwrap_or(base_c);
            let e = dim(lerp_rgb(tail, head, local), 0.2 + 0.8 * local);
            finish(pal_first, e, ANIM_CIRCLING, 90.0, speed, intensity, brightness, None)
        }
        LanternKind::Tide => {
            let phase = (te / 1000.0) * TAU / 3.2;
            let s = 0.5 + 0.5 * phase.sin();
            let trough = sec.unwrap_or((4, 70, 92));
            let crest = match pal_colors {
                Some(cols) => pal_at(cols, (phase / TAU) * cols.len() as f64),
                None => (72, 232, 214),
            };
            let e = lerp_rgb(trough, crest, s);
            finish(pal_first, e, ANIM_RISING, 100.0, speed, intensity, brightness, None)
        }
        LanternKind::Glitter => {
            let slot = (te / 70.0).floor() as u64;
            let h = hash_f(seed ^ slot.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let e = if h < 0.42 {
                let h2 = hash_f(seed ^ slot.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ 0x7777);
                let spark_c = match pal_colors {
                    Some(cols) => cols[((h2 * cols.len() as f64) as usize) % cols.len()],
                    None => hsv_to_rgb(h2 * 360.0, 0.8, 1.0),
                };
                let k = 0.45 + 0.55 * hash_f(seed ^ slot.wrapping_mul(0x94D0_49BB_1331_11EB) ^ 0x1111);
                lerp_rgb(dim(pal_first, 0.62), spark_c, k)
            } else {
                dim(pal_first, 0.55 + 0.17 * hash_f(seed ^ slot.wrapping_mul(0xD6E8_FEB8_6659_FD93)))
            };
            finish(pal_first, e, ANIM_STEADY, 70.0, speed, intensity, brightness, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use LanternKind::*;

    fn base() -> Rgb {
        Rgb::default()
    }

    fn rgb3(f: &LanternFrame) -> (u8, u8, u8) {
        (f.rgb.r, f.rgb.g, f.rgb.b)
    }

    fn params(
        speed: f32,
        intensity: f32,
        brightness: f32,
        palette: Option<&str>,
        secondary: Option<(u8, u8, u8)>,
    ) -> LedParams {
        LedParams {
            speed,
            intensity,
            brightness,
            palette: palette.map(|s| s.to_string()),
            secondary: secondary.map(|(r, g, b)| Rgb { r, g, b, anim: ANIM_STEADY }),
        }
    }

    fn palette_aware(k: LanternKind) -> bool {
        matches!(k, Static | Breathing | Disco | Rainbow | Aurora | Waterfall | Campfire | Fireworks | Meteor | Tide | Glitter)
    }

    #[test]
    fn disco_cycles_without_a_yellow_override() {
        let a = frame(Disco, base(), 0, 1);
        let b = frame(Disco, base(), 1200, 1);
        assert_eq!(a.raw, None);
        assert_ne!(a.rgb, b.rgb);
    }

    #[test]
    fn smooth_cycles_upload_thirty_samples_and_wrap() {
        let p = LedParams::default();
        for (k, ms) in [(Flicker, 1800), (Campfire, 3800), (Pulse, 2000), (Tide, 3200)] {
            let m = mood(k, base(), &p).unwrap();
            assert_eq!(m.len, 30);
            assert!(m.colors[..90].chunks_exact(3).collect::<std::collections::HashSet<_>>().len() >= 12);
            let sample = |t| frame_with(k, base(), t, 0x5EED_DAB1, &p).rgb;
            let a = sample(0);
            let b = sample(ms);
            assert!(a.r.abs_diff(b.r).max(a.g.abs_diff(b.g)).max(a.b.abs_diff(b.b)) <= 1);
        }
    }

    #[test]
    fn projector_tables_follow_preset_layouts() {
        let p = LedParams::default();
        let steady = mood(Static, base(), &p).unwrap();
        assert_eq!((steady.phase, steady.len, steady.speed), ((0, 1), 32, 64));
        assert_eq!(&steady.offsets[16..], &[65536, 65536, 65536, 0]);
        assert_eq!(&steady.colors[3..], &[0; 93]);
        let classic = mood(Disco, base(), &p).unwrap();
        assert_eq!((classic.speed, classic.anim, classic.len), (32, 1, 0));
        assert_eq!(classic.offsets[13], 112868);
        assert_eq!(&classic.colors[48..51], &[0, 255, 255]);
        let custom = LedParams { palette: Some("ocean".into()), ..p.clone() };
        let disco = mood(Disco, base(), &custom).unwrap();
        assert_eq!((disco.len, disco.offsets[1]), (20, 75092));
        assert_eq!(&disco.colors[15..18], &[0, 128, 180]);
        assert_eq!(&disco.colors[60..], &[0; 36]);
        let spin = mood(Meteor, base(), &custom).unwrap();
        assert_eq!((spin.phase, spin.speed, spin.anim), ((1, 4), 64, 7));
        assert!(spin.colors[4] < disco.colors[4]);
        assert_eq!(&spin.colors[15..18], &disco.colors[15..18]);
        assert_eq!(mood(Waterfall, base(), &p).unwrap().offsets[6], 15930);
        assert_eq!(mood(Aurora, base(), &p).unwrap().offsets, [0; 20]);
        assert!(mood(Disco, base(), &LedParams { intensity: 0.0, ..p }).is_none());
        assert!(mood(Glitter, base(), &custom).is_none());
    }

    #[test]
    fn every_kind_produces_frames() {
        let base = Rgb::default();
        for k in LanternKind::ALL {
            let f = frame(k, base, 1234, 99);
            assert!(f.hold_ms > 0, "{:?}", k);
            assert!(f.raw.is_none());
            assert_ne!(f.rgb.anim, 0);
        }
        assert_eq!(LanternKind::from_id("campfire"), Some(LanternKind::Campfire));
        assert_eq!(LanternKind::from_id("nope"), None);
    }

    #[test]
    fn rainbow_cycles_and_aurora_interpolates() {
        let base = Rgb::default();
        let a = frame(LanternKind::Rainbow, base, 0, 1);
        let b = frame(LanternKind::Rainbow, base, 350, 1);
        assert_ne!((a.rgb.r, a.rgb.g, a.rgb.b), (b.rgb.r, b.rgb.g, b.rgb.b));
        let w = frame(LanternKind::Aurora, base, 0, 1);
        assert_eq!((w.rgb.r, w.rgb.g, w.rgb.b), (0, 209, 112));
        let w2 = frame(LanternKind::Aurora, base, 1500, 1);
        assert_ne!((w2.rgb.r, w2.rgb.g, w2.rgb.b), (0, 209, 112));
        assert_eq!(frame(LanternKind::NightLight, base, 0, 1).brightness, Some(40));
        assert_eq!(hsv_to_rgb(0.0, 1.0, 1.0), (255, 0, 0));
        assert_eq!(hsv_to_rgb(120.0, 1.0, 1.0), (0, 255, 0));
    }

    #[test]
    fn flicker_is_deterministic() {
        let base = Rgb::default();
        let a = frame(LanternKind::Flicker, base, 500, 7);
        let b = frame(LanternKind::Flicker, base, 500, 7);
        assert_eq!(a, b);
        let c = frame(LanternKind::Flicker, base, 2000, 7);
        assert_ne!(a.rgb, c.rgb);
    }

    #[test]
    fn kinds_cover_fifteen_unique_effects() {
        assert_eq!(LanternKind::ALL.len(), 15);
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for k in LanternKind::ALL {
            assert!(ids.insert(k.id()), "duplicate id {}", k.id());
            assert!(names.insert(k.name()), "duplicate name {}", k.name());
            assert!(!k.description().is_empty(), "{:?} needs a description", k);
            assert_eq!(LanternKind::from_id(k.id()), Some(k));
        }
        for (kind, id) in [
            (Pulse, "pulse"),
            (Strobe, "strobe"),
            (Fireworks, "fireworks"),
            (Meteor, "meteor"),
            (Tide, "tide"),
            (Glitter, "glitter"),
        ] {
            assert_eq!(kind.id(), id);
            assert_eq!(LanternKind::from_id(id), Some(kind));
            assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{id}\""));
        }
        assert_eq!(serde_json::from_str::<LanternKind>("\"night_light\"").unwrap(), NightLight);
    }

    #[test]
    fn params_normalize_clamps_and_serde_defaults() {
        let d = LedParams::default();
        assert_eq!(d.normalized(), d);

        let n = params(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, Some("nope"), Some((1, 2, 3))).normalized();
        assert_eq!((n.speed, n.intensity, n.brightness), (1.0, 1.0, 1.0));
        assert_eq!(n.palette, None);
        assert_eq!(n.secondary, Some(Rgb { r: 1, g: 2, b: 3, anim: ANIM_STEADY }));

        let lo = params(-5.0, -2.0, 0.0, Some("neon"), None).normalized();
        assert_eq!((lo.speed, lo.intensity, lo.brightness), (0.25, 0.0, 0.2));
        assert_eq!(lo.palette.as_deref(), Some("neon"));

        let hi = params(99.0, 7.0, 4.0, Some(""), None).normalized();
        assert_eq!((hi.speed, hi.intensity, hi.brightness), (3.0, 1.0, 1.0));
        assert_eq!(hi.palette, None);

        let empty: LedParams = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, LedParams::default());
        let partial: LedParams = serde_json::from_str(
            r#"{"speed":2.0,"palette":"mono","secondary":{"r":9,"g":8,"b":7,"anim":1}}"#,
        )
        .unwrap();
        assert_eq!(partial.speed, 2.0);
        assert_eq!(partial.intensity, 1.0);
        assert_eq!(partial.brightness, 1.0);
        assert_eq!(partial.palette.as_deref(), Some("mono"));
        assert_eq!(partial.secondary.unwrap().r, 9);
        let round: LedParams = serde_json::from_str(&serde_json::to_string(&partial).unwrap()).unwrap();
        assert_eq!(round, partial);
        // The engine normalizes on its own, so raw un-normalized params still behave within bounds.
        let wild = params(100.0, 9.0, -4.0, Some("unknown"), None);
        let a = frame_with(Aurora, base(), 500, 2, &wild);
        let b = frame_with(Aurora, base(), 500, 2, &params(3.0, 1.0, 0.2, None, None));
        assert_eq!(a, b);
    }

    #[test]
    fn palettes_are_curated_and_complete() {
        assert!(PALETTES.len() >= 10);
        let mut ids = BTreeSet::new();
        for p in PALETTES {
            assert!(ids.insert(p.id), "duplicate palette {}", p.id);
            assert!(!p.name.is_empty(), "{} needs a name", p.id);
            assert!((3..=6).contains(&p.colors.len()), "{} has {} colors", p.id, p.colors.len());
            let hex = palette_hexes(p);
            assert_eq!(hex.len(), p.colors.len());
            for (h, c) in hex.iter().zip(p.colors) {
                assert_eq!(h, &format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2));
            }
            assert_eq!(palette(p.id).map(|x| x.id), Some(p.id));
        }
        for id in ["aurora", "sunset", "ocean", "forest", "neon", "ember", "ice", "candy", "lavender", "mono"] {
            assert!(palette(id).is_some(), "missing palette {id}");
        }
        assert!(palette("nope").is_none());
        assert_eq!(palette_hexes(&palette("aurora").unwrap())[0], "#00ff88");
        assert_eq!(palette("aurora").unwrap().colors, &AURORA_PALETTE[..]);
    }

    #[test]
    fn deterministic_across_kinds_times_and_params() {
        let ps = [
            LedParams::default(),
            params(2.3, 0.7, 0.8, Some("sunset"), Some((12, 34, 56))),
            params(0.25, 0.0, 0.2, Some("ice"), None),
            params(3.0, 1.0, 1.0, None, Some((200, 10, 90))),
        ];
        for k in LanternKind::ALL {
            for p in &ps {
                for &(t, seed) in &[(0u64, 0u64), (1234, 99), (987_654, 0xDEAD_BEEF)] {
                    let a = frame_with(k, base(), t, seed, p);
                    let b = frame_with(k, base(), t, seed, p);
                    assert_eq!(a, b, "{:?} t={t}", k);
                }
            }
        }
        for k in LanternKind::ALL {
            for &(t, seed) in &[(0u64, 3u64), (500, 7), (4321, 99)] {
                assert_eq!(
                    frame(k, base(), t, seed),
                    frame_with(k, base(), t, seed, &LedParams::default()),
                    "{:?}",
                    k
                );
            }
        }
    }

    #[test]
    fn every_kind_palette_and_extreme_params_stay_in_bounds() {
        let mut pal_opts: Vec<Option<&str>> = vec![None];
        pal_opts.extend(PALETTES.iter().map(|p| Some(p.id)));
        let param_sets = [
            LedParams::default(),
            params(3.0, 1.0, 0.2, None, Some((10, 200, 30))),
            params(0.25, 0.5, 0.6, None, None),
            params(0.25, 0.0, 1.0, None, Some((255, 255, 255))),
            params(3.0, 0.001, 0.2, None, None),
            params(1.0, 1.0, 1.0, None, Some((0, 0, 0))),
        ];
        let times = [0u64, 1, 61, 777, 86_400_000, u64::MAX];
        let seeds = [0u64, 1, 0xDEAD_BEEF_CAFE_BABE];
        for k in LanternKind::ALL {
            for pal in &pal_opts {
                for base_p in &param_sets {
                    let mut p = base_p.clone();
                    p.palette = pal.map(|s| s.to_string());
                    for &t in &times {
                        for &seed in &seeds {
                            let f = frame_with(k, base(), t, seed, &p);
                            assert!(f.raw.is_none(), "{:?}", k);
                            assert_ne!(f.rgb.anim, 0, "{:?}", k);
                            assert!((60..=1500).contains(&f.hold_ms), "{:?} hold {}", k, f.hold_ms);
                            if k == NightLight {
                                let b = f.brightness.expect("night light device brightness");
                                assert!((8..=40).contains(&b), "night light brightness {b}");
                            } else {
                                assert_eq!(f.brightness, None, "{:?}", k);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn speed_scales_effect_time() {
        let timed = [Disco, Flicker, Campfire, Rainbow, Waterfall, Aurora, Pulse, Strobe, Fireworks, Meteor, Tide, Glitter];
        for k in timed {
            let fast = frame_with(k, base(), 500, 42, &params(2.0, 1.0, 1.0, Some("neon"), Some((9, 8, 7))));
            let normal = frame_with(k, base(), 1000, 42, &params(1.0, 1.0, 1.0, Some("neon"), Some((9, 8, 7))));
            assert_eq!((fast.rgb, fast.brightness), (normal.rgb, normal.brightness), "{:?}", k);
            let slow = frame_with(k, base(), 4000, 42, &params(0.25, 1.0, 1.0, Some("neon"), Some((9, 8, 7))));
            assert_eq!((slow.rgb, slow.brightness), (normal.rgb, normal.brightness), "{:?}", k);
        }
        assert_eq!(frame_with(Rainbow, base(), 0, 1, &params(1.0, 1.0, 1.0, None, None)).hold_ms, 350);
        assert_eq!(frame_with(Rainbow, base(), 0, 1, &params(2.0, 1.0, 1.0, None, None)).hold_ms, 175);
        assert_eq!(frame_with(Rainbow, base(), 0, 1, &params(0.25, 1.0, 1.0, None, None)).hold_ms, 1400);
        assert_eq!(frame_with(Rainbow, base(), 0, 1, &params(3.0, 1.0, 1.0, None, None)).hold_ms, 117);
        for t in [0u64, 120, 333, 1000, 2500] {
            for speed in [0.25f32, 0.5, 1.0, 2.0, 3.0] {
                let f = frame_with(Flicker, base(), t, 5, &params(speed, 1.0, 1.0, None, None));
                assert!((60..=1500).contains(&f.hold_ms), "flicker hold {} at speed {speed}", f.hold_ms);
                let c = frame_with(Campfire, base(), t, 5, &params(speed, 1.0, 1.0, None, None));
                assert!((60..=1500).contains(&c.hold_ms), "campfire hold {} at speed {speed}", c.hold_ms);
                let s = frame_with(Static, base(), t, 5, &params(speed, 1.0, 1.0, None, None));
                assert!((60..=1500).contains(&s.hold_ms), "static hold {} at speed {speed}", s.hold_ms);
            }
        }
    }

    #[test]
    fn brightness_scales_rgb_and_night_light_device_brightness() {
        let b = Rgb::steady(200, 100, 40);
        let full = frame_with(Static, b, 0, 1, &params(1.0, 1.0, 1.0, None, None));
        assert_eq!(rgb3(&full), (200, 100, 40));
        assert_eq!(full.brightness, None);
        let half = frame_with(Static, b, 0, 1, &params(1.0, 1.0, 0.5, None, None));
        assert_eq!(rgb3(&half), (100, 50, 20));
        assert_eq!(half.brightness, None);
        let low = frame_with(Static, b, 0, 1, &params(1.0, 1.0, 0.2, None, None));
        assert_eq!(rgb3(&low), (40, 20, 8));

        let r_full = frame_with(Rainbow, base(), 400, 2, &params(1.0, 1.0, 1.0, None, None));
        let r_half = frame_with(Rainbow, base(), 400, 2, &params(1.0, 1.0, 0.5, None, None));
        for (f, h) in [r_full.rgb.r, r_full.rgb.g, r_full.rgb.b].into_iter().zip([r_half.rgb.r, r_half.rgb.g, r_half.rgb.b]) {
            assert!((f as i32 - 2 * h as i32).abs() <= 1, "full {f} half {h}");
        }

        let n_full = frame_with(NightLight, base(), 0, 1, &params(1.0, 1.0, 1.0, None, None));
        let n_half = frame_with(NightLight, base(), 0, 1, &params(1.0, 1.0, 0.5, None, None));
        let n_low = frame_with(NightLight, base(), 0, 1, &params(1.0, 1.0, 0.2, None, None));
        assert_eq!(n_full.brightness, Some(40));
        assert_eq!(n_half.brightness, Some(20));
        assert_eq!(n_low.brightness, Some(8));
        assert_eq!(rgb3(&n_full), (255, 150, 70));
        assert_eq!(rgb3(&n_half), (128, 75, 35));
        assert_eq!(rgb3(&n_low), (51, 30, 14));
    }

    #[test]
    fn intensity_zero_is_steady_base_or_palette_first_color() {
        let b = Rgb::steady(196, 130, 255);
        let zero = params(1.0, 0.0, 1.0, None, Some((10, 20, 30)));
        let sunset = palette("sunset").unwrap();
        for k in LanternKind::ALL {
            for &(t, seed) in &[(0u64, 1u64), (250, 2), (9999, 77)] {
                let f = frame_with(k, b, t, seed, &zero);
                assert_eq!(rgb3(&f), (196, 130, 255), "{:?}", k);
                assert_eq!(f.rgb.anim, ANIM_STEADY, "{:?}", k);
                let mut zp = zero.clone();
                zp.palette = Some("sunset".into());
                let fp = frame_with(k, b, t, seed, &zp);
                let expect = if palette_aware(k) { sunset.colors[0] } else { (196, 130, 255) };
                assert_eq!(rgb3(&fp), expect, "{:?}", k);
                assert_eq!(fp.rgb.anim, ANIM_STEADY, "{:?}", k);
            }
        }
    }

    #[test]
    fn palettes_drive_palette_aware_effects() {
        let b = Rgb::steady(196, 130, 255);
        let p = |id: &str| params(1.0, 1.0, 1.0, Some(id), None);
        let neon = palette("neon").unwrap();
        for k in [Static, Breathing] {
            let f = frame_with(k, b, 100, 1, &p("neon"));
            assert_eq!(rgb3(&f), neon.colors[0], "{:?}", k);
            let plain = frame_with(k, b, 100, 1, &LedParams::default());
            assert_eq!(rgb3(&plain), (196, 130, 255));
        }
        assert_eq!(frame_with(Breathing, b, 0, 1, &p("neon")).rgb.anim, ANIM_BREATHING);
        assert_eq!(frame_with(Static, b, 0, 1, &p("neon")).rgb.anim, ANIM_STEADY);

        let times = [0u64, 100, 350, 800, 1400, 2500];
        for k in [Rainbow, Aurora, Waterfall, Campfire, Fireworks, Meteor, Tide, Glitter] {
            let differs = |a: &str, c: &str| {
                times.iter().any(|&t| {
                    rgb3(&frame_with(k, b, t, 9, &p(a))) != rgb3(&frame_with(k, b, t, 9, &p(c)))
                })
            };
            let none_vs = |a: &str| {
                times.iter().any(|&t| {
                    rgb3(&frame_with(k, b, t, 9, &p(a)))
                        != rgb3(&frame_with(k, b, t, 9, &LedParams::default()))
                })
            };
            assert!(differs("neon", "mono"), "{:?} neon vs mono", k);
            assert!(differs("sunset", "ice"), "{:?} sunset vs ice", k);
            assert!(none_vs("neon"), "{:?} neon vs none", k);
        }
        assert_eq!(
            frame_with(Aurora, b, 1234, 5, &LedParams::default()),
            frame_with(Aurora, b, 1234, 5, &p("aurora"))
        );
        for k in [Flicker, NightLight, Pulse, Strobe] {
            for &t in &[0u64, 333, 900, 1500] {
                let plain = frame_with(k, b, t, 3, &LedParams::default());
                let neon_f = frame_with(k, b, t, 3, &p("neon"));
                assert_eq!(
                    (plain.rgb, plain.brightness, plain.hold_ms),
                    (neon_f.rgb, neon_f.brightness, neon_f.hold_ms),
                    "{:?} should ignore palettes",
                    k
                );
            }
        }
    }

    #[test]
    fn palette_interpolation_is_smooth_and_wraps() {
        let cols = palette("sunset").unwrap().colors;
        let c0 = (cols[0].0 as f64, cols[0].1 as f64, cols[0].2 as f64);
        assert_eq!(pal_at_f(cols, 0.0), c0);
        assert_eq!(pal_at(cols, 0.0), cols[0]);
        assert_eq!(pal_at(cols, 1.0), cols[1]);
        let mid = pal_at(cols, 0.5);
        let expect_mid = (
            ((cols[0].0 as f64 + cols[1].0 as f64) / 2.0).round() as u8,
            ((cols[0].1 as f64 + cols[1].1 as f64) / 2.0).round() as u8,
            ((cols[0].2 as f64 + cols[1].2 as f64) / 2.0).round() as u8,
        );
        assert_eq!(mid, expect_mid);
        let n = cols.len() as f64;
        assert_eq!(pal_at(cols, n), cols[0]);
        let last = cols[cols.len() - 1];
        let wrap_mid = pal_at(cols, n - 0.5);
        assert_eq!(
            wrap_mid,
            (
                ((last.0 as f64 + cols[0].0 as f64) / 2.0).round() as u8,
                ((last.1 as f64 + cols[0].1 as f64) / 2.0).round() as u8,
                ((last.2 as f64 + cols[0].2 as f64) / 2.0).round() as u8,
            )
        );
        assert_eq!(pal_at(cols, -0.5), wrap_mid);
        assert_eq!(pal_at(&[(10, 20, 30)], 0.37), (10, 20, 30));
        assert_eq!(pal_at(&[], 0.5), (0, 0, 0));

        // Aurora with a palette starts at 82% of colors[0], passes the midpoint at 1 s, reaches colors[1] at 2 s.
        let p = params(1.0, 1.0, 1.0, Some("sunset"), None);
        let f0 = frame_with(Aurora, base(), 0, 1, &p);
        let expected0 = scale(c0, 0.82);
        assert_eq!(rgb3(&f0), expected0);
        assert_eq!(expected0, (209, 77, 63));
        let f1 = frame_with(Aurora, base(), 1000, 1, &p);
        let pulse = 0.82 + 0.18 * (3.0 * TAU / 8.0).sin();
        assert_eq!(rgb3(&f1), scale(pal_at_f(cols, 0.5), pulse));
        let f2 = frame_with(Aurora, base(), 2000, 1, &p);
        let pulse2 = 0.82 + 0.18 * (3.0 * TAU / 4.0).sin();
        assert_eq!(rgb3(&f2), scale((cols[1].0 as f64, cols[1].1 as f64, cols[1].2 as f64), pulse2));
        assert_ne!(rgb3(&f0), rgb3(&f1));
        assert_ne!(rgb3(&f1), rgb3(&f2));
    }

    #[test]
    fn pulse_and_strobe_follow_their_waveforms() {
        let b = Rgb::steady(200, 100, 50);
        let sec = (20, 40, 220);
        let pulse_ps = params(1.0, 1.0, 1.0, None, Some(sec));
        // Pulse period is 2 s: base at the 1500 ms trough, blending to secondary at the 500 ms crest.
        assert_eq!(rgb3(&frame_with(Pulse, b, 1500, 1, &pulse_ps)), (200, 100, 50));
        assert_eq!(rgb3(&frame_with(Pulse, b, 500, 1, &pulse_ps)), sec);
        let mid = frame_with(Pulse, b, 0, 1, &pulse_ps);
        assert_eq!(rgb3(&mid), (110, 70, 135));
        assert_eq!(mid.rgb.anim, ANIM_BREATHING);
        // Without secondary, Pulse scales base brightness between 30% and 100%.
        let pulse_plain = LedParams::default();
        assert_eq!(rgb3(&frame_with(Pulse, b, 1500, 1, &pulse_plain)), (60, 30, 15));
        assert_eq!(rgb3(&frame_with(Pulse, b, 500, 1, &pulse_plain)), (200, 100, 50));
        assert_eq!(frame_with(Pulse, b, 1300, 3, &pulse_ps), frame_with(Pulse, b, 3300, 3, &pulse_ps));

        let strobe_ps = params(1.0, 1.0, 1.0, None, Some(sec));
        assert_eq!(rgb3(&frame_with(Strobe, b, 0, 1, &strobe_ps)), (200, 100, 50));
        assert_eq!(rgb3(&frame_with(Strobe, b, 249, 1, &strobe_ps)), (200, 100, 50));
        assert_eq!(rgb3(&frame_with(Strobe, b, 250, 1, &strobe_ps)), sec);
        assert_eq!(rgb3(&frame_with(Strobe, b, 500, 1, &strobe_ps)), (200, 100, 50));
        let off = frame_with(Strobe, b, 250, 1, &LedParams::default());
        assert_eq!(rgb3(&off), dim((200, 100, 50), 0.12));
        assert_eq!(frame_with(Strobe, b, 0, 1, &LedParams::default()).hold_ms, 250);
        let fast = frame_with(Strobe, b, 150, 1, &params(2.0, 1.0, 1.0, None, Some(sec)));
        assert_eq!(rgb3(&fast), sec);
        assert_eq!(fast.hold_ms, 125);
    }

    #[test]
    fn fireworks_meteor_tide_and_glitter_behave() {
        let b = Rgb::steady(196, 130, 255);
        let neon = palette("neon").unwrap();

        // Fireworks: bright burst right after each 1.2 s boundary, dark rest gap before the next one.
        let fw = params(1.0, 1.0, 1.0, Some("neon"), None);
        let peak = frame_with(Fireworks, b, 60, 5, &fw);
        assert!(peak.rgb.r as u32 + peak.rgb.g as u32 + peak.rgb.b as u32 > 0);
        assert_eq!(rgb3(&frame_with(Fireworks, b, 1100, 5, &fw)), (0, 0, 0));
        assert_eq!(rgb3(&frame_with(Fireworks, b, 2300, 5, &fw)), (0, 0, 0));
        let next_peak = frame_with(Fireworks, b, 1260, 5, &fw);
        assert_ne!(rgb3(&peak), rgb3(&next_peak));
        for &(t, seed) in &[(60u64, 1u64), (200, 2), (500, 3), (1260, 4), (3700, 5), (9000, 6)] {
            let g = frame_with(Fireworks, b, t, seed, &params(1.0, 1.0, 1.0, Some("mono"), None));
            assert!(
                g.rgb.r == g.rgb.g && g.rgb.g == g.rgb.b,
                "mono fireworks should be grey at t={t}, seed={seed}: {:?}",
                rgb3(&g)
            );
        }

        // Meteor: tail starts at secondary, brightens as the head passes, and wraps after 1.6 s.
        let mt = params(1.0, 1.0, 1.0, None, Some((20, 40, 220)));
        let tail = frame_with(Meteor, b, 0, 1, &mt);
        assert_eq!(rgb3(&tail), dim((20, 40, 220), 0.2));
        let mid = frame_with(Meteor, b, 800, 1, &mt);
        assert_ne!(rgb3(&mid), rgb3(&tail));
        // At the halfway point the frame is a blend of the tail color and the head.
        let half_mix = lerp_rgb((20, 40, 220), hsv_to_rgb(800.0 / 1000.0 * 72.0, 0.9, 1.0), 0.5);
        assert_eq!(rgb3(&mid), dim(half_mix, 0.6));
        assert_eq!(rgb3(&frame_with(Meteor, b, 1600, 1, &mt)), rgb3(&tail));
        // Without secondary the tail falls back to the base color.
        assert_eq!(
            rgb3(&frame_with(Meteor, b, 0, 1, &LedParams::default())),
            dim((196, 130, 255), 0.2)
        );
        assert_ne!(
            rgb3(&frame_with(Meteor, b, 800, 1, &LedParams::default())),
            rgb3(&mid)
        );

        // Tide: crest at 800 ms is bright teal, trough at 2400 ms is deep teal or secondary.
        let plain = LedParams::default();
        let crest = frame_with(Tide, b, 800, 1, &plain);
        assert_eq!(rgb3(&crest), (72, 232, 214));
        assert_eq!(crest.rgb.anim, ANIM_RISING);
        assert_eq!(rgb3(&frame_with(Tide, b, 2400, 1, &plain)), (4, 70, 92));
        let mt_tide = params(1.0, 1.0, 1.0, None, Some((20, 40, 220)));
        assert_eq!(rgb3(&frame_with(Tide, b, 2400, 1, &mt_tide)), (20, 40, 220));
        assert_eq!(rgb3(&frame_with(Tide, b, 800, 1, &mt_tide)), (72, 232, 214));
        assert_eq!(
            rgb3(&frame_with(Tide, b, 800, 1, &params(1.0, 1.0, 1.0, Some("neon"), None))),
            (0, 255, 240)
        );

        // Glitter: deterministic sparkles and quieter slots over 32 slots.
        let gl = params(1.0, 1.0, 1.0, Some("neon"), None);
        let mut sparkles = 0;
        let mut quiet_slots = 0;
        for i in 0..32u64 {
            let f = frame_with(Glitter, b, i * 70, 12345, &gl);
            assert_eq!(f, frame_with(Glitter, b, i * 70, 12345, &gl));
            let quiet = dim(neon.colors[0], 0.55 + 0.17 * hash_f(12345 ^ i.wrapping_mul(0xD6E8_FEB8_6659_FD93)));
            if rgb3(&f) == quiet {
                quiet_slots += 1;
            } else {
                sparkles += 1;
            }
        }
        assert!(sparkles >= 3, "sparkles {sparkles}");
        assert!(quiet_slots >= 5, "quiet {quiet_slots}");
        for i in 0..16u64 {
            let f = frame_with(Glitter, b, i * 70, 7, &params(1.0, 1.0, 1.0, Some("mono"), None));
            assert!(f.rgb.r == f.rgb.g && f.rgb.g == f.rgb.b, "glitter mono {i}: {:?}", rgb3(&f));
        }
        // Without a palette Glitter still flickers around the base color instead of sitting still.
        let mut moved = 0;
        for i in 0..16u64 {
            let f = frame_with(Glitter, b, i * 70, 7, &plain);
            if rgb3(&f) != dim((196, 130, 255), 0.62) {
                moved += 1;
            }
        }
        assert!(moved >= 4, "moved {moved}");
    }

    #[test]
    fn intensity_blends_between_steady_and_effect() {
        let b = Rgb::steady(0, 100, 200);
        let full = params(1.0, 1.0, 1.0, None, None);
        let zero = params(1.0, 0.0, 1.0, None, None);
        let half = params(1.0, 0.5, 1.0, None, None);
        for k in LanternKind::ALL {
            for &t in &[0u64, 500, 800, 1700] {
                let f0 = frame_with(k, b, t, 3, &zero);
                let f1 = frame_with(k, b, t, 3, &full);
                let fh = frame_with(k, b, t, 3, &half);
                for (a, c, h) in [
                    (f0.rgb.r, f1.rgb.r, fh.rgb.r),
                    (f0.rgb.g, f1.rgb.g, fh.rgb.g),
                    (f0.rgb.b, f1.rgb.b, fh.rgb.b),
                ] {
                    let expect = (a as f64 * 0.5 + c as f64 * 0.5).round() as u8;
                    assert_eq!(h, expect, "{:?} t={t}", k);
                    let (lo, hi) = if a <= c { (a, c) } else { (c, a) };
                    assert!(h >= lo && h <= hi, "{:?} t={t}: {h} not between {a} and {c}", k);
                }
            }
        }
    }
}