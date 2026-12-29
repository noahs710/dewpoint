//! Shared native HUD window options; used by the app and the inert alpha witness.
use rune::WindowOptions;

pub const MIN_SIZE: (f32, f32) = (300.0, 72.0);
pub const MAX_RESIZE_SIZE: (f32, f32) = (1600.0, 1000.0);

pub fn hud_window_options_with_alpha(transparent: bool) -> WindowOptions {
    WindowOptions::default()
        .transparent(transparent)
        .borderless(true)
        .always_on_top(true)
        .click_through(false) // Whole-window click-through would disable controls.
        .resizable(true)
        .visible(true) // Only constructed on an explicit open request.
        .min_size(MIN_SIZE)
        .max_size(MAX_RESIZE_SIZE)
        .windows(|win| {
            win.skip_taskbar(true)
                .undecorated_shadow(false)
                .hide_native_border(true)
                .reassert_topmost(true)
        })
        .linux(|linux| linux.skip_taskbar(true))
}
