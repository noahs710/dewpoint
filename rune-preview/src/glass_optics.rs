use crate::glass_surface_candidate::Glass;
use rune::compose::{Compositor, DeviceKey, Frame};
use rune::render::EffectPhase;
use rune_fx::{Fx, FxFrame, FxLayer, FxOptions, FxRenderer, FxSlot, LensParams, Shape};

pub(crate) const PANEL_MARK: u32 = 0x4450_474c;

pub(crate) fn is_panel_mark(mark: Option<u32>) -> bool {
    mark == Some(PANEL_MARK)
}

pub(crate) fn panel_data(g: Glass) -> Option<[f32; 4]> {
    let sigma = g.sigma();
    if g.value(3)==0 && g.light()==0.0 {
        return None;
    }
    Some([sigma, g.light(), g.tint(), f32::from(g.value(3))/100.])
}

pub(crate) fn sample_bleed(data: [f32; 4]) -> f32 {
    // Lens has unit center magnification: refraction lives near the edge.
    // Bound the copy to that edge displacement and the selected frost halo.
    24.0 + 3.0 * data[0].clamp(0.0, 26.0)
}

fn lens_parameters(data: [f32; 4]) -> LensParams {
    let sigma = data[0].clamp(0.0, 26.0);
    let light = data[1].clamp(0.0, 1.0);
    let bend = data[3].clamp(0.0,1.0);
    LensParams {
        bevel: 10.0,
        depth: 14.0 * bend,
        dispersion: 0.04 * bend,
        magnification: 1.0,
        frost: if sigma > 0.0 { 1.0 } else { 0.0 },
        frost_sigma: sigma,
        shadow: 0.0,
        rim: 0.145 * light,
        light_angle: -2.09,
        // Lens refraction changes position, not the backdrop's body color.
        // Tint is authored separately by the material; never stack a second veil.
        tint_amount: 0.0,
        veil: 0.0,
        preserve_backdrop_alpha: true,
        ..LensParams::default()
    }
}

/// A per-window renderer, with device-generation check and normal UI fallback.
/// Slots are indexed per frame (rather than by the shared material tag), so
/// overlapping, nested and transitioning cards never share per-layer uniforms.
#[derive(Default)]
pub(crate) struct GlassCompositor {
    fx: Option<FxRenderer>,
    key: Option<DeviceKey>,
}

impl<S: 'static> Compositor<S> for GlassCompositor {
    fn release_gpu(&mut self) {
        self.fx = None;
        self.key = None;
    }

    fn render(&mut self, f: &mut Frame<'_, S>) {
        let key = f.device_key();
        if self.key != Some(key) {
            self.fx = None;
            self.key = Some(key);
            if f.adapter().is_some_and(|adapter| FxRenderer::supported(adapter, f.device).is_ok()) {
                self.fx = Some(FxRenderer::new(f.device, f.format, FxOptions::default()));
            }
        }
        let Some(fx) = self.fx.as_mut() else {
            // The original gradient, border and inset shadows remain legible.
            f.draw_ui();
            return;
        };

        let (device, queue, size) = (f.device, f.queue, f.size);
        let slots: Vec<_> = f.effect_slots()
            .filter(|s| is_panel_mark(Some(s.mark)) && s.backdrop
                && s.rect.iter().all(|q| q.is_finite())
                && s.data.iter().all(|q| q.is_finite())
                && s.scale.is_finite() && s.scale > 0.0
                && s.rect[2] >= 48.0 * s.scale && s.rect[3] >= 40.0 * s.scale)
            .map(|s| (s.index, *s.instance, s.data, s.opacity))
            .collect();
        if slots.is_empty() {
            f.draw_ui();
            return;
        }
        let layers: Vec<FxLayer> = slots.iter().map(|(_, i, data, opacity)| {
            let k = i.params[3];
            let [x, y, w, h] = i.rect.map(|v| v / k);
            let radius = i.radii.iter().fold(0.0_f32, |a, v| a.max(v.abs())) / k;
            Fx::lens(lens_parameters(*data))
                .on(Shape::rounded(x, y, w, h, radius))
                .at(1.0)
                // SDK slot paint opacity is independent of the node's authored
                // backing tint; it preserves window/root dim and transitions.
                .opacity(*opacity)
        }).collect();
        let placements: Vec<_> = slots.iter().map(|(_, i, _, _)| {
            FxSlot::default().scale(i.params[3]).clip(i.clip, i.fade)
        }).collect();
        fx.set_srgb_blend(f.srgb_blend());
        fx.add_format(device, f.ui.layer_format());
        fx.prepare_with_encoder(device, queue, f.encoder, &FxFrame {
            viewport: [size.0, size.1], scale: 1.0, layers: &layers, backdrop: None, sources: &[],
        }, &placements);

        let clear = f.rt.clear_color();
        f.prepare_ui();
        // Backdrop preparation only where the SDK supplies a valid copy. On a
        // non-copyable surface leave the gradient-only card instead of drawing
        // unsampled pixels. The index uniquely identifies the frame's layer.
        let mut bound = vec![false; slots.len()];
        f.ui.draw_with_backdrop(f.encoder, f.target, clear, &mut |phase, site| {
            let Ok(k) = slots.binary_search_by_key(&site.index, |(i, _, _, _)| *i) else {
                return;
            };
            match phase {
                EffectPhase::Backdrop(enc) => {
                    if let Some(backdrop) = site.backdrop {
                        // The helper binds the backdrop even for clear (zero
                        // frost) lenses, without executing the blur pyramid.
                        fx.blur_backdrop(device, queue, enc, backdrop, k);
                        bound[k] = true;
                    }
                }
                EffectPhase::Draw(pass) if bound[k] => {
                    fx.draw_layer_in(pass, site.format, site.origin, k);
                }
                EffectPhase::Draw(_) => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_control_backdrop_lens_and_sampling_budget() {
        let clear = panel_data(Glass::from_levels([0, 1, 2])).unwrap();
        let medium = panel_data(Glass::DEFAULT).unwrap();
        let clear_lens = lens_parameters(clear);
        let medium_lens = lens_parameters(medium);
        assert_eq!(clear_lens.frost_blur_pt(), 0.0);
        assert_eq!(medium_lens.frost_blur_pt(), 12.0);
        assert_eq!(clear_lens.magnification, 1.0);
        assert_eq!(medium_lens.shadow, 0.0);
        assert!(medium_lens.preserve_backdrop_alpha);
        assert_eq!((clear_lens.tint_amount,clear_lens.veil),(0.,0.));
        assert_eq!((medium_lens.tint_amount,medium_lens.veil),(0.,0.));
        assert!(sample_bleed(clear) >= clear_lens.depth + clear_lens.bevel);
        assert!(sample_bleed(medium) >= 3.0 * medium_lens.frost_blur_pt() + medium_lens.depth);
        assert_eq!(lens_parameters(panel_data(Glass::from_levels([2,1,2])).unwrap()).frost_blur_pt(),26.);
    }

    #[test]
    fn reflective_light_setting_changes_actual_lens_strength() {
        let low = lens_parameters(panel_data(Glass::from_levels([0, 1, 0])).unwrap());
        let high = lens_parameters(panel_data(Glass::from_levels([0, 1, 2])).unwrap());
        assert_eq!(high.depth,low.depth);
        assert!(high.rim > low.rim);
        let bent=lens_parameters(panel_data(Glass::DEFAULT.with_value(3,100)).unwrap());
        assert!(bent.dispersion>high.dispersion && bent.depth>high.depth);
        assert_eq!(bent.rim,high.rim);
        assert_eq!(high.magnification, low.magnification);
    }
}
