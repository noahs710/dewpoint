use crate::palette::Palette;
use rune::{El, Pixels, SurfaceFit, el};
use std::cell::RefCell;

thread_local! {
    static CACHE: RefCell<Option<(&'static str, Pixels)>> = const { RefCell::new(None) };
}

fn rgb(c: u32) -> [f32; 3] {
    [
        ((c >> 16) & 255) as f32,
        ((c >> 8) & 255) as f32,
        (c & 255) as f32,
    ]
}

fn wallpaper_pixels(p: Palette) -> Pixels {
    const W: usize = 384;
    const H: usize = 240;
    let mut bytes = vec![255; W * H * 4];
    let top = rgb(p.base);
    let bottom = rgb(p.bottom);
    let colors = p.blooms.map(rgb);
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
            for k in 0..3 {
                let mut channel = top[k] + (bottom[k] - top[k]) * y;
                for (color, weight) in colors.iter().zip(strengths) {
                    channel += (color[k] - channel) * weight;
                }
                bytes[offset + k] = channel.round() as u8;
            }
        }
    }
    Pixels::from_rgba(W as u32, H as u32, bytes)
}

pub fn wallpaper(p: Palette) -> El {
    let px = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((id, px)) = &*cache
            && *id == p.id
        {
            return px.clone();
        }
        let px = wallpaper_pixels(p);
        *cache = Some((p.id, px.clone()));
        px
    });
    el().key("wallpaper")
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .pixels_fit(&px, SurfaceFit::Stretch)
}
