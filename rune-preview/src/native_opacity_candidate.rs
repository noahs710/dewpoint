//! Native-alpha intent for original Dewpoint glass parity, source-only candidate.
//! No native operations, environment writes, Store opens, BLE or driver changes.
//!
//! Legacy main UI uses egui paint opacity, not SetLayeredWindowAttributes;
//! legacy HUD opacity is glass-card paint only, never glyph/control opacity.
//! Rune's whole-window opacity API deliberately remains unused here: it changes
//! Win32 WS_EX_LAYERED/LWA_ALPHA on the composed HWND and is not source-equivalent.
use rune::El;
#[cfg(test)]
use rune::{Color, WindowOptions, col};
pub const MIN_OPACITY: f32 = 0.35;
#[cfg(test)]
pub const MAIN_MIN_SIZE: (f32, f32) = (1180.0, 760.0);
#[cfg(test)]
pub const HUD_MIN_SIZE: (f32, f32) = (300.0, 72.0);
#[cfg(test)]
pub const HUD_MAX_SIZE: (f32, f32) = (1600.0, 1000.0);

/// A request, never proof of actual native DWM composition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
pub enum CompositionIntent {
    NativePerPixelRequested,
    OpaquePreview,
}

#[cfg(test)]
impl CompositionIntent {
    pub fn requests_transparency(self) -> bool {
        self == Self::NativePerPixelRequested
    }
}

/// Source-compatible shell geometry. Choose the native-alpha request only
/// when testing owned native preview; opaque fallback is explicitly distinct.
#[cfg(test)]
pub fn main_options(intent: CompositionIntent) -> WindowOptions {
    WindowOptions::default()
        .borderless(true)
        .transparent(intent.requests_transparency())
        .resizable(true)
        .always_on_top(false)
        .click_through(false)
        .visible(true)
        .min_size(MAIN_MIN_SIZE)
        .windows(|w| w.skip_taskbar(false))
}

#[cfg(test)]
pub fn hud_options(intent: CompositionIntent) -> WindowOptions {
    WindowOptions::default()
        .borderless(true)
        .transparent(intent.requests_transparency())
        .resizable(true)
        .always_on_top(true)
        .click_through(false)
        .visible(true)
        .min_size(HUD_MIN_SIZE)
        .max_size(HUD_MAX_SIZE)
        .windows(|w| w.skip_taskbar(true).undecorated_shadow(false))
        .linux(|l| l.skip_taskbar(true))
}

/// Core settings admit finite values clamped to [0.35,1]. Non-finite display
/// fixture inputs fail to 1.0, never create an invisible/unrecoverable window.
/// Scale already-mounted paint leaves without changing hit testing or whole-HWND alpha.
pub fn apply_main_paint(root: El, opacity: f32) -> El {
    root.dim(display_opacity(opacity))
}

pub fn display_opacity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_OPACITY, 1.0)
    } else {
        1.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(test)]
pub struct OpacityIntent {
    pub composition: CompositionIntent,
    pub main_paint: f32,
    pub hud_glass: f32,
}
#[cfg(test)]
impl OpacityIntent {
    pub fn new(composition: CompositionIntent, main: f32, hud: f32) -> Self {
        Self {
            composition,
            main_paint: display_opacity(main),
            hud_glass: display_opacity(hud),
        }
    }

    /// The source does not request independent whole-HWND opacity at all.
    /// Returning 1 here documents the policy; no runtime call is necessary.
    pub const fn native_whole_window_alpha(self) -> f32 {
        1.0
    }

    /// Compose the wall and main content on a clear root. Exactly one opaque
    /// wallpaper paint leaf should supply the base, not a duplicate gradient
    /// root behind it. Append every desired main UI paint child before dimming.
    pub fn main_root(self, wallpaper: El, contents: Vec<El>) -> El {
        let mut root = col()
            .w_full()
            .h_full()
            .fill(Color::TRANSPARENT)
            .child(wallpaper);
        for content in contents {
            root = root.child(content);
        }
        self.apply_main_paint(root)
    }

    /// SDK El::dim independently scales every built paint leaf, including
    /// child glyphs, while preserving hit opacity and avoiding offscreen group
    /// fades. Call only once *after* mounting main contents and overlays.
    ///
    /// Not bitwise egui equivalence (renderer interpolation/overlay scoping differ).
    /// Native alpha mode additionally needs DWM; an opaque preview cannot prove it.
    pub fn apply_main_paint(self, root: El) -> El {
        apply_main_paint(root, self.main_paint)
    }

    /// Apply opacity only to card/effect paint. Leave HUD text, temperature,
    /// buttons and hit testing untouched. Do not dim the whole HUD root.
    pub fn hud_glass_alphas(self) -> HudGlassAlphas {
        HudGlassAlphas::from_opacity(self.hud_glass)
    }
}

/// Original hud.rs paint_card alpha coefficients. Colors, geometry and per-light
/// blending remain the existing HUD renderer's job.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg(test)]
pub struct HudGlassAlphas {
    pub fill: f32,
    pub border: f32,
    pub outer_shadow_u8: u8,
    pub inner_shadow_u8: u8,
    pub accent_wash: f32,
    pub accent_border: f32,
    pub inner_gloss: f32,
    pub highlight_white: f32,
    pub highlight_accent: f32,
    pub resize_grip_hint: f32,
    /// Source parity: content is not multiplied by the glass setting.
    pub content_multiplier: f32,
    opacity: f32,
}
#[cfg(test)]
impl HudGlassAlphas {
    pub fn from_opacity(value: f32) -> Self {
        let op = display_opacity(value);
        Self {
            fill: 0.59 * op,
            border: 0.19 * op,
            outer_shadow_u8: (10.0 * op).round() as u8,
            inner_shadow_u8: (18.0 * op).round() as u8,
            accent_wash: 0.05 * op,
            accent_border: 0.50 * op,
            inner_gloss: 0.045 * op,
            highlight_white: 0.10 * op,
            highlight_accent: 0.55 * op,
            resize_grip_hint: 0.18 * op.max(0.55),
            content_multiplier: 1.0,
            opacity: op,
        }
    }
    /// Alpha of the i-th of five original LED halo rings.
    pub fn halo_ring_alpha(self, i: u8) -> Option<f32> {
        if i >= 5 {
            return None;
        }
        let t = f32::from(i) / 4.0;
        Some(0.07 * (1.0 - t) * (1.0 - t) * self.opacity)
    }
}

/// This is deliberately separate from opacity preferences. A backend may
/// accept the native window option yet fail pixel-alpha desktop compositing.
/// Only observed DWM composition over controlled nonblack desktop content can
/// satisfy the parity gate; a GPU or CPU headless render is insufficient.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
pub enum NativeAlphaEvidence {
    NotTested,
    NativeAlphaUnavailable,
    NativeDesktopCompositeObserved,
}
#[cfg(test)]
pub fn may_claim_native_alpha(intent: CompositionIntent, evidence: NativeAlphaEvidence) -> bool {
    intent.requests_transparency()
        && evidence == NativeAlphaEvidence::NativeDesktopCompositeObserved
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Cx, Env, Runtime, el};

    #[test]
    fn main_leaf_dimming_preserves_hit_and_group_opacity() {
        let i = OpacityIntent::new(CompositionIntent::NativePerPixelRequested, 0.35, 0.8);
        let root = i.main_root(
            el().fill(Color::WHITE),
            vec![el().fill(Color::WHITE).child(el().fill(Color::WHITE))],
        );
        assert_eq!(root.vis.fill, Color::TRANSPARENT);
        fn assert_leaf(e: &El) {
            assert_eq!(e.vis.cold.paint_alpha, 0.35);
            assert_eq!(e.vis.opacity, 1.0);
            assert_eq!(e.vis.cold.layer_opacity, 1.0);
            for child in &e.children {
                assert_leaf(child);
            }
        }
        assert_leaf(&root);
        assert_eq!(i.native_whole_window_alpha(), 1.0);
    }

    #[test]
    fn transparent_runtime_has_clear_alpha_and_independent_paint_receipt() {
        fn view(_: &(), _: &mut Cx<()>) -> El {
            OpacityIntent::new(CompositionIntent::NativePerPixelRequested, 0.5, 1.0)
                .main_root(el().size(32.0, 16.0).fill(Color::WHITE), Vec::new())
        }
        let mut rt = Runtime::new((), view, (32.0, 16.0), Env::new(true, 1.0));
        rt.set_transparent(true);
        rt.frame(0.0);
        assert_eq!(rt.clear_color(), [0.0; 4]);
        assert!(rt.instances.iter().any(|i| (i.fill[3] - 0.5).abs() < 1e-6));
        // This observes Rune's transparent render inputs, not actual DWM/native compositing.
    }

    #[test]
    fn hud_glass_alpha_keeps_content_opaque_and_original_source_factors() {
        let a = OpacityIntent::new(CompositionIntent::NativePerPixelRequested, 1.0, 0.35).hud_glass_alphas();
        assert!((a.fill - 0.59 * 0.35).abs() < 1e-6);
        assert!((a.border - 0.19 * 0.35).abs() < 1e-6);
        assert_eq!(a.outer_shadow_u8, 4);
        assert_eq!(a.inner_shadow_u8, 6);
        assert!((a.resize_grip_hint - 0.18 * 0.55).abs() < 1e-6);
        assert_eq!(a.content_multiplier, 1.0);
        assert_eq!(a.halo_ring_alpha(4), Some(0.0));
        assert_eq!(a.halo_ring_alpha(5), None);
        let b = HudGlassAlphas::from_opacity(1.0);
        assert_eq!(b.content_multiplier, 1.0);
        assert!(b.fill > a.fill);
        assert_eq!(HudGlassAlphas::from_opacity(f32::NAN), b);
        assert_eq!(display_opacity(-4.0), MIN_OPACITY);
    }

    #[test]
    fn native_alpha_is_opt_in_intent_not_inferred_from_headless() {
        let n = CompositionIntent::NativePerPixelRequested;
        let o = CompositionIntent::OpaquePreview;
        assert!(main_options(n).transparent);
        assert!(hud_options(n).transparent);
        assert!(!main_options(o).transparent);
        assert!(!hud_options(o).transparent);
        assert!(hud_options(n).always_on_top);
        assert!(!hud_options(n).click_through);
        assert!(!may_claim_native_alpha(n, NativeAlphaEvidence::NotTested));
        assert!(!may_claim_native_alpha(n, NativeAlphaEvidence::NativeAlphaUnavailable));
        assert!(!may_claim_native_alpha(
            o,
            NativeAlphaEvidence::NativeDesktopCompositeObserved
        ));
        assert!(may_claim_native_alpha(
            n,
            NativeAlphaEvidence::NativeDesktopCompositeObserved
        ));
    }
}
