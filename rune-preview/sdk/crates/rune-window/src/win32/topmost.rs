//! Topmost re-assertion for always-on-top windows that opt in with `with_reassert_topmost`.
//!
//! A 1 s timer plus z-order notifications raise the window back to the top of the topmost band
//! only when it stopped being topmost or another visible window covers it. Re-assertion never
//! moves, resizes or activates the window (`SWP_NOACTIVATE`).

use rune_win32::Win32::Foundation::HWND;
use rune_win32::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use rune_win32::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindow, HWND_TOPMOST, IsIconic, IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos, WS_EX_TOPMOST,
};

/// Win32 GW_HWNDPREV (3): the window immediately above in z-order. The trimmed rune-win32
/// bindings only export GW_CHILD, GW_HWNDNEXT and GW_OWNER.
const GW_HWNDPREV: u32 = 3;

/// `SetTimer` id for the periodic topmost check ("DPTM").
pub(crate) const TIMER_ID: usize = 0x4450_544D;
/// Timer period in milliseconds.
pub(crate) const INTERVAL_MS: u32 = 1_000;
/// Upper bound on the z-order walk above the window.
const MAX_Z_ORDER_STEPS: usize = 512;

/// Pure decision: raise only when the window is visible, not minimized, and either outside the
/// topmost band or covered by a visible window above it.
pub(crate) const fn should_reassert(
    ex_style: u32,
    visible: bool,
    minimized: bool,
    covered_above: bool,
) -> bool {
    visible && !minimized && ((ex_style & WS_EX_TOPMOST) == 0 || covered_above)
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: `cloaked` is a valid writable u32 for DWMWA_CLOAKED.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr >= 0 && cloaked != 0
}

/// Whether any visible, non-cloaked window sits above `hwnd` in z-order.
///
/// SAFETY: caller runs on the UI thread that owns `hwnd`; every call is a read-only query.
unsafe fn covered_above(hwnd: HWND) -> bool {
    // SAFETY: `hwnd` is a live window owned by this thread.
    let mut prev = unsafe { GetWindow(hwnd, GW_HWNDPREV) };
    let mut steps = 0;
    while !prev.is_null() && steps < MAX_Z_ORDER_STEPS {
        // SAFETY: `prev` is a live window handle returned by `GetWindow`.
        if unsafe { IsWindowVisible(prev) != 0 } && !is_cloaked(prev) {
            return true;
        }
        // SAFETY: `prev` is a live window handle returned by `GetWindow`.
        prev = unsafe { GetWindow(prev, GW_HWNDPREV) };
        steps += 1;
    }
    false
}

/// Raises `hwnd` to the top of the topmost band when needed. Returns whether `SetWindowPos` ran.
///
/// SAFETY: caller runs on the UI thread that owns `hwnd`.
pub(crate) unsafe fn reassert_if_needed(hwnd: HWND) -> bool {
    // SAFETY: `hwnd` is a live window owned by the calling UI thread.
    let (visible, minimized) = unsafe { (IsWindowVisible(hwnd) != 0, IsIconic(hwnd) != 0) };
    if !visible || minimized {
        return false;
    }
    // SAFETY: read-only extended style query on a live window.
    let ex_style = unsafe { crate::win32::get_window_long(hwnd, GWL_EXSTYLE) as u32 };
    let topmost = (ex_style & WS_EX_TOPMOST) != 0;
    let covered = topmost && unsafe { covered_above(hwnd) };
    if !should_reassert(ex_style, visible, minimized, covered) {
        return false;
    }
    // SAFETY: re-asserts HWND_TOPMOST without moving, resizing, reparenting or activating.
    unsafe {
        crate::win32::ignore(SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        ));
    }
    true
}