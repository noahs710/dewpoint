//! Shared native main-window options; used by the app and the inert alpha witness.
use rune::WindowOptions;

pub const MIN_SIZE: (f32, f32) = (720.0, 520.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAlpha {
    /// Per-pixel desktop composition, matching original Dewpoint's native alpha intent.
    /// R4's isolated Radeon DX12/DWM witness established the composition mechanism;
    /// GPU-unavailable configurations and full interactive behavior are separate gates.
    NativeAlpha,
    /// Explicit preview fallback; retains theme/glass inside the app, NOT desktop transparency.
    OpaquePreview,
}
pub fn main_options(alpha: WindowAlpha) -> WindowOptions {
    WindowOptions::default()
        .borderless(true)
        .transparent(alpha == WindowAlpha::NativeAlpha)
        .resizable(true)
        .always_on_top(false)
        .click_through(false)
        .visible(true)
        .min_size(MIN_SIZE)
        .windows(|win| {
            win.skip_taskbar(false)
                .undecorated_shadow(false)
                .hide_native_border(true)
        })
}
