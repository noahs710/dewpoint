use crate::palette::Palette;
use rune::{El, Pixels, SurfaceFit, el};
use std::cell::RefCell;
// Bound texture luminance, not saturation. Preserve themed blue/purple/teal
// wavelengths while limiting the lightest point under normal text glass.
pub(crate) const MAX_WALLPAPER_LUMINANCE: f32 = 0.12;
const WALLPAPER_ENCODE_LIMIT: f32 = 0.115;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CacheKey {
    base: u32,
    bottom: u32,
    blooms: [u32; 3],
}

impl From<Palette> for CacheKey {
    fn from(p: Palette) -> Self {
        Self { base: p.base, bottom: p.bottom, blooms: p.blooms }
    }
}

thread_local! {
    static CACHE: RefCell<Option<(CacheKey, [Pixels; 3])>> = const { RefCell::new(None) };
}

fn rgb(c: u32) -> [f32; 3] {
    [
        ((c >> 16) & 255) as f32,
        ((c >> 8) & 255) as f32,
        (c & 255) as f32,
    ]
}

fn wallpaper_bytes(p: Palette) -> [Vec<u8>; 3] {
    const W: usize = 384;
    const H: usize = 240;
    let mut frames = [vec![255; W * H * 4], vec![255; W * H * 4], vec![255; W * H * 4]];
    let top = rgb(p.base);
    let bottom = rgb(p.bottom);
    let colors = p.blooms.map(rgb);
    let intensities = [0.0, 1.0, 2.0];
    let mut srgb_lut = [0.0f32; 256];
    for (i, value) in srgb_lut.iter_mut().enumerate() {
        *value = rune::color::srgb_decode(i as f32 / 255.);
    }
    for i in 0..W {
        let x = i as f32 / (W - 1) as f32;
        let crest = 0.53 - 0.29 * (4.9 * x + 2.4).cos() - 0.19 * x;
        let wake = 0.82 - 0.31 * (5.5 * x - 0.5).sin();
        for j in 0..H {
            let y = j as f32 / (H - 1) as f32;
            let d = y - crest;
            let e = y - wake;
            let glow = |v: f32| 1. / (1. + v * v);
            let strengths = [
                (0.51 * glow((x - 0.16) * 3.3) * glow((y - 0.13) * 2.1)
                    + 0.20 * glow(d * 7.0)
                    + 0.14 * glow(d * 87.0))
                    * (1.0 - 0.46 * x),
                (0.42 * glow(e * 5.6) + 0.20 * glow(e * 76.0)) * (0.45 + x * 0.55),
                0.45 * glow((x - 0.88) * 4.0) * glow((y - 0.15) * 2.8)
                    + 0.21 * glow((d - 0.05) * 10.0) * x,
            ];
            let offset = (j * W + i) * 4;
            for (frame, intensity) in frames.iter_mut().zip(intensities) {
                for k in 0..3 {
                    let mut channel = top[k] + (bottom[k] - top[k]) * y;
                    for (color, weight) in colors.iter().zip(strengths) {
                        let weight = weight.clamp(0., 1.);
                        let weight = match intensity {
                            0. => 0.,
                            1. => weight,
                            _ => weight * (2. - weight),
                        };
                        // Rich colored light behind the glass, not colored panels.
                        channel += (color[k] - channel) * weight * 0.92;
                    }
                    frame[offset + k] = channel.round().clamp(0., 255.) as u8;
                }
                let linear = [srgb_lut[frame[offset] as usize],srgb_lut[frame[offset+1] as usize],srgb_lut[frame[offset+2] as usize]];
                let luminance = linear[0]*0.2126 + linear[1]*0.7152 + linear[2]*0.0722;
                if luminance > WALLPAPER_ENCODE_LIMIT {
                    let scale = WALLPAPER_ENCODE_LIMIT / luminance;
                    for k in 0..3 {
                        frame[offset+k] = (rune::color::srgb_encode(linear[k]*scale)*255.).floor() as u8;
                    }
                }
            }
        }
    }
    frames
}

fn wallpaper_frames(p: Palette) -> [Pixels; 3] {
    wallpaper_bytes(p).map(|bytes| Pixels::from_rgba(384, 240, bytes))
}

fn cached_frames(p: Palette) -> [Pixels; 3] {
    let key = CacheKey::from(p);
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((cached_key, frames)) = &*cache
            && *cached_key == key
        {
            return frames.clone();
        }
        let frames = wallpaper_frames(p);
        *cache = Some((key, frames.clone()));
        frames
    })
}

fn layer(px: &Pixels, opacity: f32) -> El {
    el().absolute(0., 0.)
        .w_full()
        .h_full()
        .pixels_fit(px, SurfaceFit::Stretch)
        .opacity(opacity)
}

pub fn wallpaper(p: Palette, intensity: u8) -> El {
    let frames = cached_frames(p);
    let intensity = intensity.min(200) as f32;
    let (from, to, opacity) = if intensity <= 100. {
        (&frames[0], &frames[1], intensity / 100.)
    } else {
        (&frames[1], &frames[2], (intensity - 100.) / 100.)
    };
    el().key("wallpaper")
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .child(layer(from, 1.))
        .child(layer(to, opacity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intensity_frames_keep_100_percent_and_scale_blooms() {
        let palette = crate::palette::THEMES[0];
        let [base, standard, strong] = wallpaper_bytes(palette);
        assert_ne!(base, standard);
        assert_ne!(standard, strong);
        assert_eq!(wallpaper_bytes(palette)[1], standard);
    }

    #[test]
    fn generated_light_is_colorful_but_bounded_under_text_glass() {
        let palette = crate::palette::THEMES[0];
        let [_,standard,strong] = wallpaper_bytes(palette);
        let mut saturated = 0;
        for frame in [&standard,&strong] {
            for px in frame.chunks_exact(4) {
                let channel = |k:usize| rune::color::srgb_decode(px[k] as f32 / 255.);
                let luminance = channel(0)*0.2126 + channel(1)*0.7152 + channel(2)*0.0722;
                assert!(luminance <= MAX_WALLPAPER_LUMINANCE);
                if px[..3].iter().max().unwrap() - px[..3].iter().min().unwrap() >= 28 {saturated += 1;}
            }
        }
        assert!(saturated > 30_000, "authored color must survive as visible wallpaper light");
    }

    #[test]
    fn cache_tracks_generated_colors_but_not_intensity() {
        let palette = crate::palette::THEMES[0];
        let _ = cached_frames(palette);
        let mut intensity_only = palette;
        intensity_only.atmosphere = 200;
        let _ = cached_frames(intensity_only);
        CACHE.with(|cache| assert_eq!(cache.borrow().as_ref().unwrap().0, CacheKey::from(palette)));

        let mut changed = palette;
        changed.blooms[0] ^= 0x010101;
        let _ = cached_frames(changed);
        CACHE.with(|cache| assert_eq!(cache.borrow().as_ref().unwrap().0, CacheKey::from(changed)));
    }
}
