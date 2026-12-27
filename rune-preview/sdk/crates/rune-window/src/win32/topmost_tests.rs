use super::*;
use rune_win32::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE;

#[test]
fn topmost_windows_reassert_when_covered_only() {
    let topmost = WS_EX_TOPMOST;
    assert!(!should_reassert(topmost, true, false, false), "already on top: no call");
    assert!(should_reassert(topmost, true, false, true), "covered topmost window is raised");
    assert!(!should_reassert(topmost, false, false, true), "hidden HUD stays hidden");
    assert!(!should_reassert(topmost, true, true, true), "minimized HUD is not raised");
}

#[test]
fn non_topmost_windows_reassert_when_visible() {
    let plain = WS_EX_NOACTIVATE;
    assert!(should_reassert(plain, true, false, false), "lost topmost band: raise");
    assert!(should_reassert(plain, true, false, true));
    assert!(!should_reassert(plain, false, false, false));
    assert!(!should_reassert(plain, true, true, false));
    assert!(!should_reassert(0, false, true, true));
}

#[test]
fn timer_runs_once_per_second() {
    assert_eq!(INTERVAL_MS, 1_000);
    assert!(INTERVAL_MS >= 750 && INTERVAL_MS <= 2_000);
    assert_ne!(TIMER_ID, 0);
}