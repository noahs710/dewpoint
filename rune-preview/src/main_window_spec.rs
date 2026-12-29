//! Native main-window chrome primitives for the pinned Rune SDK.
//! This module has no startup side effects. The shell explicitly applies its options,
//! mounts controls and resize grips, and chooses whether real tray support is ready.
use rune::tok::Family;
use rune::{
    App, CloseResponse, Color, El, ResizeEdge, TextStyle, Tx, WindowOptions, col, el, row, text,
};

/// Primary native handle captured from the owned app's on_ready callback.
/// This does not retain a typed AppHandle<State> or create a State cycle.
#[derive(Default)]
pub(crate) struct PrimaryVoiceWindow {
    handle: Option<rune::WindowHandle>,
}
impl std::fmt::Debug for PrimaryVoiceWindow {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result {
        f.debug_struct("PrimaryVoiceWindow").field("bound",&self.handle.is_some()).finish()
    }
}
impl PrimaryVoiceWindow {
    pub(crate) fn bind(&mut self, handle:rune::WindowHandle) { self.handle=Some(handle); }
    pub(crate) fn visible(&self)->bool { self.handle.as_ref().is_some_and(voice_surface_is_visible) }
    pub(crate) fn focused(&self)->bool {
        self.handle.as_ref().is_some_and(|handle| {
            voice_surface_is_visible(handle) && dewpoint_rune_preview::native_focus_observed(handle)
        })
    }
    /// Explicit navigation only. Unlike Tx::focus_window, WindowHandle::open
    /// restores/recreates a tray-hidden or minimized primary and requests
    /// activation. This is a request, not proof that the OS granted focus.
    pub(crate) fn request_open(&self)->bool {
        let Some(handle)=self.handle.as_ref().filter(|h|!h.is_closed()) else {return false;};
        handle.open();
        true
    }
}
fn sdk_surface_ready(ready:bool, closed:bool, concealed:bool, minimized:Option<bool>)->bool {
    ready && !closed && !concealed && minimized==Some(false)
}
/// Occlusion by another application's window does not use focus as a proxy
/// for visibility. No actual native window or unverifiable state fails closed.
pub(crate) fn voice_surface_is_visible(handle:&rune::WindowHandle)->bool {
    sdk_surface_ready(handle.is_ready(),handle.is_closed(),handle.is_concealed(),handle.is_minimized())
        && dewpoint_rune_preview::native_visibility_observed(handle)
}

#[cfg(test)]
#[test]
fn voice_surface_requires_ready_unconcealed_shown_non_minimized_observation() {
    assert!(sdk_surface_ready(true,false,false,Some(false)));
    assert!(!sdk_surface_ready(false,false,false,Some(false)));
    assert!(!sdk_surface_ready(true,true,false,Some(false)));
    assert!(!sdk_surface_ready(true,false,true,Some(false)));
    assert!(!sdk_surface_ready(true,false,false,Some(true)));
    assert!(!sdk_surface_ready(true,false,false,None));
    let unknown=rune::WindowHandle::new("never-created-test");
    assert!(!voice_surface_is_visible(&unknown));
    let primary=PrimaryVoiceWindow::default();
    assert!(!primary.visible() && !primary.focused());
    assert!(!primary.request_open());
}
pub const TITLE: &str = "Dewpoint - Control Deck";
pub const DEFAULT_SIZE: (f32, f32) = (1280.0, 800.0);
pub const MIN_SIZE: (f32, f32) = (720.0, 520.0);
pub const CAPTION_SIZE: (f32, f32) = (32.0, 30.0);
pub const CAPTION_RADIUS: f32 = 9.0;
pub const CAPTION_ICON_SIZE: f32 = 13.0;
pub const GRIP_EDGE: f32 = 6.0;
pub const GRIP_CORNER: f32 = 14.0;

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

// Shell tracks these from actual state, never from a preference alone. A user can
// opt-out of the tray, and an invisible/unavailable icon cannot be the only way back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CloseInputs {
    pub minimize_to_tray: bool,
    pub tray_host_shown: bool,
    pub keep_running_configured: bool,
    pub quitting: bool,
    pub scripted_capture: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseRoute {
    HideToTray,
    Quit,
}
pub fn close_route(i: CloseInputs) -> CloseRoute {
    if i.minimize_to_tray
        && i.tray_host_shown
        && i.keep_running_configured
        && !i.quitting
        && !i.scripted_capture
    {
        CloseRoute::HideToTray
    } else {
        CloseRoute::Quit
    }
}
pub trait MainWindowOwner {
    fn close_inputs(&self) -> CloseInputs;
}
/// Hook is invoked for WM_CLOSE and the custom caption button through
/// Tx::request_user_close. Direct Tx::close_window would bypass it.
pub fn user_close_request<S: MainWindowOwner>(state: &mut S, tx: &mut Tx) -> CloseResponse {
    match close_route(state.close_inputs()) {
        // Rune .keep_running() makes ordinary Close retain/hide app rather than exit.
        // Existing HUD and device session state remain owned by the shell.
        CloseRoute::HideToTray => CloseResponse::Close,
        // Explicit quit wins even if the app configured keep_running for potential tray use.
        CloseRoute::Quit => {
            tx.quit();
            CloseResponse::Defer
        }
    }
}
/// Caller must independently register actual tray integration and update
/// keep_running_configured to the same value. Do not opt in to keep_running unless
/// a real tray reopen/quit pathway will be installed. Failure falls back to Quit.
pub fn configure_main<S: MainWindowOwner + 'static>(
    app: App<S>,
    alpha: WindowAlpha,
    permit_tray: bool,
) -> App<S> {
    let app = crate::rune_gpu_policy::configure_app(app)
        .compositor(crate::glass_optics::GlassCompositor::default())
        .window_options(main_options(alpha))
        .on_close_request(user_close_request::<S>);
    if permit_tray { app.keep_running() } else { app }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionAction {
    Minimize,
    ToggleMaximize,
    Close,
}
impl CaptionAction {
    fn key(self) -> &'static str {
        match self {
            Self::Minimize => "main-caption-minimize",
            Self::ToggleMaximize => "main-caption-maximize",
            Self::Close => "main-caption-close",
        }
    }
    fn glyph(self) -> &'static str {
        match self {
            Self::Minimize => "\u{E32A}",
            Self::ToggleMaximize => "\u{E45E}",
            Self::Close => "\u{E4F6}",
        }
    }
    fn label(self, maximized: bool) -> &'static str {
        match self {
            Self::Minimize => "Minimize",
            Self::ToggleMaximize if maximized => "Restore",
            Self::ToggleMaximize => "Maximize",
            Self::Close => "Close",
        }
    }
}
fn c(v: u32) -> Color {
    Color::srgba_u8((v >> 16) as u8, (v >> 8) as u8, v as u8, 255)
}
fn ca(v: u32, a: f32) -> Color {
    c(v).alpha(a)
}
const MUTED: u32 = 0xc4ccde;
const RED: u32 = 0xff6b7d;
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let f = |n| {
        ((((a >> n) & 255u32) as f32 * (1. - t) + ((b >> n) & 255u32) as f32 * t).round() as u32)
            << n
    };
    f(16) | f(8) | f(0)
}
pub fn invoke(action: CaptionAction, tx: &mut Tx) {
    match action {
        CaptionAction::Minimize => tx.minimize(),
        CaptionAction::ToggleMaximize => tx.toggle_maximized(),
        CaptionAction::Close => tx.request_user_close(),
    }
}
/// Real OS commands; no fake minimized/maximized/closed State booleans.
/// `maximized` must come from Cx::is_maximized(), not previous click intent.
pub fn caption_controls<S: 'static>(maximized: bool, full_screen: bool) -> El {
    let mut controls = row().gap(12.0).center_y().no_window_drag();
    if full_screen {
        return controls;
    }
    for action in [
        CaptionAction::Minimize,
        CaptionAction::ToggleMaximize,
        CaptionAction::Close,
    ] {
        let is_close = action == CaptionAction::Close;
        let color = if is_close {
            mix(MUTED, RED, 0.35)
        } else {
            MUTED
        };
        controls = controls.child(
            el().key(action.key())
                .role("button")
                .label(action.label(maximized))
                .focusable(true)
                .no_window_drag()
                .size(CAPTION_SIZE.0, CAPTION_SIZE.1)
                .radius(CAPTION_RADIUS)
                .center()
                .hover_fill(if is_close {
                    ca(RED, 0.85)
                } else {
                    ca(0xffffff, 0.10)
                })
                .press_fill(if is_close {
                    ca(RED, 0.95)
                } else {
                    ca(0xffffff, 0.16)
                })
                .child(
                    text(action.glyph())
                        .font(
                            TextStyle::new(CAPTION_ICON_SIZE, 400.0)
                                .family(Family::Named("Phosphor")),
                        )
                        .color(c(color)),
                )
                .on_press(move |_: &mut S, tx: &mut Tx| invoke(action, tx)),
        );
    }
    controls
}
/// Mark only the existing topbar band. Windows thresholded drag respects actual
/// system pointer slop; bare child areas drag, focusable or on_press children retain
/// their own action, double-click is native zoom/restore. Don't attach to entire root.
pub fn caption_band(content: El) -> El {
    content.window_drag_thresholded()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grip {
    pub edge: ResizeEdge,
    pub rect: [f32; 4],
}
/// Exact original edge/corner sizes, represented as disjoint rectangles to give
/// diagonal grips unambiguous precedence. `rect` is [left,top,right,bottom].
pub fn grips(width: f32, height: f32) -> Vec<Grip> {
    if !width.is_finite()
        || !height.is_finite()
        || width < 2. * GRIP_CORNER
        || height < 2. * GRIP_CORNER
    {
        return vec![];
    }
    let (w, h, t, c) = (width, height, GRIP_EDGE, GRIP_CORNER);
    [
        (ResizeEdge::North, [c, 0., w - c, t]),
        (ResizeEdge::South, [c, h - t, w - c, h]),
        (ResizeEdge::West, [0., c, t, h - c]),
        (ResizeEdge::East, [w - t, c, w, h - c]),
        (ResizeEdge::NorthWest, [0., 0., c, c]),
        (ResizeEdge::NorthEast, [w - c, 0., w, c]),
        (ResizeEdge::SouthWest, [0., h - c, c, h]),
        (ResizeEdge::SouthEast, [w - c, h - c, w, h]),
    ]
    .into_iter()
    .filter(|(_, r)| r[2] > r[0] && r[3] > r[1])
    .map(|(edge, rect)| Grip { edge, rect })
    .collect()
}
/// Overlay these at the end of the main content but before modal overlays, mounting
/// only when window is in normal state and no modal blocks input. Rune sends
/// native OS-driven resize commands. No synthetic pointer movement/native calls here.
pub fn resize_layer(
    size: (f32, f32),
    maximized: bool,
    full_screen: bool,
    modal_active: bool,
) -> El {
    // Pair with sibling overlay (rendered after content) rather than putting a
    // single fullscreen hit target over the app. The layer itself has no handler.
    let mut layer = col()
        .key("main-resize-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full();
    if maximized || full_screen || modal_active {
        return layer;
    }
    for (idx, grip) in grips(size.0, size.1).into_iter().enumerate() {
        let [x, y, r, b] = grip.rect;
        layer = layer.child(
            el().key(format!("main-resize-grip-{idx}"))
                .absolute(x, y)
                .size(r - x, b - y)
                .window_resize(grip.edge),
        );
    }
    layer
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_requires_visible_tray_and_keep_running() {
        let state = CloseInputs {
            minimize_to_tray: true,
            tray_host_shown: true,
            keep_running_configured: true,
            ..Default::default()
        };
        assert_eq!(close_route(state), CloseRoute::HideToTray);
        assert_eq!(
            close_route(CloseInputs {
                tray_host_shown: false,
                ..state
            }),
            CloseRoute::Quit
        );
        assert_eq!(
            close_route(CloseInputs {
                keep_running_configured: false,
                ..state
            }),
            CloseRoute::Quit
        );
        assert_eq!(
            close_route(CloseInputs {
                minimize_to_tray: false,
                ..state
            }),
            CloseRoute::Quit
        );
        assert_eq!(
            close_route(CloseInputs {
                quitting: true,
                ..state
            }),
            CloseRoute::Quit
        );
        assert_eq!(
            close_route(CloseInputs {
                scripted_capture: true,
                ..state
            }),
            CloseRoute::Quit
        );
    }
    #[test]
    fn grips_match_original_geometry_without_overlap() {
        let g = grips(1440., 900.);
        assert_eq!(g.len(), 8);
        assert_eq!(g[0].rect, [14., 0., 1426., 6.]);
        assert_eq!(g[7].rect, [1426., 886., 1440., 900.]);
        for (i, x) in g.iter().enumerate() {
            for y in &g[i + 1..] {
                assert!(
                    !(x.rect[0] < y.rect[2]
                        && x.rect[2] > y.rect[0]
                        && x.rect[1] < y.rect[3]
                        && x.rect[3] > y.rect[1])
                );
            }
        }
        assert!(grips(f32::NAN, 900.).is_empty());
        assert!(grips(20., 20.).is_empty());
    }
    #[test]
    fn native_options_have_exact_minimum_and_alpha_is_explicit() {
        let a = main_options(WindowAlpha::NativeAlpha);
        let o = main_options(WindowAlpha::OpaquePreview);
        assert!(a.transparent && a.borderless && a.resizable && !a.click_through);
        assert!(!o.transparent);
        assert!(
            a.extra
                .as_ref()
                .and_then(|e| e.windows.as_ref())
                .is_some_and(|w| w.hide_native_border)
                && o.extra
                    .as_ref()
                    .and_then(|e| e.windows.as_ref())
                    .is_some_and(|w| w.hide_native_border)
        );
        assert_eq!(a.min_size, Some(MIN_SIZE));
        assert_eq!(o.min_size, a.min_size);
    }
}

#[cfg(test)]
mod event_tests {
    use super::*;
    use rune::{Cx, Env, Runtime};
    fn sample(_: &u32, cx: &mut Cx<u32>) -> El {
        col()
            .w_full()
            .h_full()
            .child(caption_band(
                row()
                    .w_full()
                    .h(44.0)
                    .child(el().grow(1.0))
                    .child(caption_controls::<u32>(false, false)),
            ))
            .child(
                el().key("main-interior-action")
                    .size(100.0, 100.0)
                    .on_press(|s: &mut u32| *s += 1),
            )
            .child(resize_layer(cx.window_size(), false, false, false))
    }
    #[test]
    fn real_resize_intents_and_interior_hit_are_distinct() {
        let mut rt = Runtime::new(0u32, sample, (1440., 900.), Env::new(true, 1.0));
        rt.frame(0.);
        for (x, y, edge) in [
            (720., 2., ResizeEdge::North),
            (720., 897., ResizeEdge::South),
            (2., 450., ResizeEdge::West),
            (1437., 450., ResizeEdge::East),
            (2., 2., ResizeEdge::NorthWest),
            (1437., 2., ResizeEdge::NorthEast),
            (2., 897., ResizeEdge::SouthWest),
            (1437., 897., ResizeEdge::SouthEast),
        ] {
            rt.pointer_down(x, y);
            assert_eq!(rt.take_resize_action(), Some(edge));
            rt.pointer_up(x, y);
        }
        let (x, y) = rt
            .find("main-interior-action")
            .expect("inner action should exist");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        assert_eq!(rt.state, 1);
        assert_eq!(rt.take_resize_action(), None);
    }
    #[test]
    fn caption_buttons_emit_native_request_instead_of_drag() {
        let mut rt = Runtime::new(0u32, sample, (1440., 900.), Env::new(true, 1.0));
        rt.frame(0.);
        let (x, y) = rt
            .find("main-caption-maximize")
            .expect("maximize should exist");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        assert!(rt.take_toggle_maximized());
        assert_eq!(rt.take_titlebar_action(), None);
        let (x, y) = rt.find("main-caption-close").expect("close should exist");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.2);
        assert!(rt.take_user_close_request());
        assert!(
            rt.take_shell_request().is_none(),
            "close should reach close hook, not bypass it"
        );
    }
}
