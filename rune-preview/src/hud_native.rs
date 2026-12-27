//! Native HUD/window compatibility for the pinned Rune SDK.
//! This module creates no native windows, tray icons, shortcuts, BLE sessions
//! or background tasks by itself. App owners explicitly invoke UI-thread operations.
//! R4's independent Windows DX12/DWM witness verified transparent, translucent and
//! opaque composed pixels on RX 9060 XT using these HUD options. Full interactive
//! HUD, other adapter and input/chrome behavior are separate runtime acceptance.
use rune::{
    CloseResponse, Cx, El, Key, KeyEvent, ResizeEdge, SharedWindowSpec, Tx, WindowHandle,
    WindowOptions,
};

#[cfg(feature = "native-tray")]
use rune::{TrayEvent, TrayIcon, TrayItem, TraySpec};

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const HUD_KEY: &str = "dewpoint_hud";
pub const HUD_TITLE: &str = "Dewpoint HUD";
pub const MIN_SIZE: (f32, f32) = (300.0, 72.0);
pub const DEFAULT_SIZE: (f32, f32) = (470.0, 88.0);
pub const MAX_RESIZE_SIZE: (f32, f32) = (1600.0, 1000.0);
pub const CARD_MARGIN: f32 = 6.0;
pub const CARD_RADIUS: f32 = 22.0;
const EDGE: f32 = CARD_MARGIN + 8.0;
const CORNER: f32 = CARD_MARGIN + 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudTier {
    Full,
    Compact,
    Tiny,
    Micro,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudLayout {
    pub tier: HudTier,
    pub show_quick_chips: bool,
    pub compact_battery: bool,
    pub score_bars: bool,
    pub tiny_sublabel: bool,
}

impl HudLayout {
    /// Exact current geometry from hud.rs constants (not stale module comments).
    pub fn from_size(width: f32, height: f32) -> Self {
        let tier = if !width.is_finite()
            || !height.is_finite()
            || width < MIN_SIZE.0
            || height < MIN_SIZE.1
        {
            HudTier::Micro
        } else if width >= 480.0 && height >= 142.0 {
            HudTier::Full
        } else if width >= 390.0 && height >= 84.0 {
            HudTier::Compact
        } else {
            HudTier::Tiny
        };
        Self {
            tier,
            show_quick_chips: tier == HudTier::Full && width >= 620.0,
            compact_battery: tier == HudTier::Compact && width >= 430.0,
            score_bars: tier == HudTier::Full && height >= 200.0,
            tiny_sublabel: tier == HudTier::Tiny && height >= 106.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResizeGrip {
    pub edge: ResizeEdge,
    pub bounds: [f32; 4], // [left,top,right,bottom], logical content coordinates
}

/// Source-sized resize affordances, independent of the native event loop.
/// Rune El::window_resize exists, but it initiates an OS resize drag rather than
/// proving parity with Dewpoint's original nonblocking pointer-delta resize.
pub fn resize_grips(width: f32, height: f32) -> Vec<ResizeGrip> {
    if !width.is_finite() || !height.is_finite() || width < 60.0 || height < 40.0 {
        return Vec::new();
    }
    let (r, b, c, e) = (
        width,
        height,
        CORNER.min(width / 2.0).min(height / 2.0),
        EDGE,
    );
    [
        (ResizeEdge::NorthWest, [0.0, 0.0, c, c]),
        (ResizeEdge::NorthEast, [r - c, 0.0, r, c]),
        (ResizeEdge::SouthWest, [0.0, b - c, c, b]),
        (ResizeEdge::SouthEast, [r - c, b - c, r, b]),
        (ResizeEdge::North, [c, 0.0, r - c, e]),
        (ResizeEdge::South, [c, b - e, r - c, b]),
        (ResizeEdge::West, [0.0, c, e, b - c]),
        (ResizeEdge::East, [r - e, c, r, b - c]),
    ]
    .into_iter()
    .filter(|(_, rect)| rect[2] > rect[0] && rect[3] > rect[1])
    .map(|(edge, bounds)| ResizeGrip { edge, bounds })
    .collect()
}

/// Work-area anchors for voice/UI placement based on the existing Hudson
/// window-region algorithm. All arguments/results are physical desktop pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

/// Pure work-area placement with the rounded *card* inset, not outer frame,
/// as the aligned rectangle. The target must be the selected monitor's actual
/// work area, not its full pixel display rect. Never queries or moves a window.
pub fn placement_for(
    work: [i32; 4],
    card_in_outer: [i32; 4],
    anchor: HudAnchor,
) -> Option<(i32, i32)> {
    let [wl, wt, wr, wb] = work.map(i64::from);
    let [cl, ct, cr, cb] = card_in_outer.map(i64::from);
    if wr <= wl || wb <= wt || cr <= cl || cb <= ct {
        return None;
    }
    let dx = ((wr - wl) - (cr - cl)).max(0);
    let dy = ((wb - wt) - (cb - ct)).max(0);
    let (px, py) = match anchor {
        HudAnchor::TopLeft => (0, 0),
        HudAnchor::TopRight => (dx, 0),
        HudAnchor::BottomLeft => (0, dy),
        HudAnchor::BottomRight => (dx, dy),
        HudAnchor::Center => (dx / 2, dy / 2),
    };
    Some((
        i32::try_from(wl + px - cl).ok()?,
        i32::try_from(wt + py - ct).ok()?,
    ))
}

/// Anchor preset of the HUD inside the monitor work area. Persisted by id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HudPlacementAnchor {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

impl HudPlacementAnchor {
    pub const ALL: [HudPlacementAnchor; 5] = [
        HudPlacementAnchor::TopLeft,
        HudPlacementAnchor::TopRight,
        HudPlacementAnchor::BottomLeft,
        HudPlacementAnchor::BottomRight,
        HudPlacementAnchor::Center,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::TopLeft => "top_left",
            Self::TopRight => "top_right",
            Self::BottomLeft => "bottom_left",
            Self::BottomRight => "bottom_right",
            Self::Center => "center",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
            Self::Center => "Center",
        }
    }
    pub fn anchor(self) -> HudAnchor {
        match self {
            Self::TopLeft => HudAnchor::TopLeft,
            Self::TopRight => HudAnchor::TopRight,
            Self::BottomLeft => HudAnchor::BottomLeft,
            Self::BottomRight => HudAnchor::BottomRight,
            Self::Center => HudAnchor::Center,
        }
    }
    pub fn from_voice(pos: dewpoint_voice::HudPosition) -> Self {
        use dewpoint_voice::HudPosition as P;
        match pos {
            P::TopLeft => Self::TopLeft,
            P::TopRight => Self::TopRight,
            P::BottomLeft => Self::BottomLeft,
            P::BottomRight => Self::BottomRight,
            P::Center => Self::Center,
        }
    }
}

/// HUD anchor plus accumulated pixel offset (physical pixels, right/down positive).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudPlacement {
    pub anchor: HudPlacementAnchor,
    pub offset: [i32; 2],
}

impl HudPlacement {
    pub fn from_prefs(prefs: &dewpoint_voice::VoicePrefs) -> Self {
        Self {
            anchor: HudPlacementAnchor::from_id(&prefs.hud_anchor).unwrap_or_default(),
            offset: prefs.hud_offset,
        }
    }
    pub fn write_prefs(self, prefs: &mut dewpoint_voice::VoicePrefs) {
        prefs.hud_anchor = self.anchor.id().to_string();
        prefs.hud_offset = self.offset;
    }
    pub fn at_anchor(anchor: HudPlacementAnchor) -> Self {
        Self { anchor, offset: [0, 0] }
    }
}

/// Clamps a HUD frame top-left so the whole window stays inside the monitor work area.
/// All values are physical desktop pixels. Degenerate work areas leave the position unchanged.
pub fn clamp_hud_position(work: [i32; 4], window: [i32; 2], pos: (i32, i32)) -> (i32, i32) {
    let [wl, wt, wr, wb] = work.map(i64::from);
    let [w, h] = window.map(|v| i64::from(v.max(0)));
    if wr <= wl || wb <= wt {
        return pos;
    }
    let max_x = (wr - w).max(wl);
    let max_y = (wb - h).max(wt);
    let x = i64::from(pos.0).clamp(wl, max_x).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let y = i64::from(pos.1).clamp(wt, max_y).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    (x, y)
}

/// Frame top-left for an anchor preset plus pixel offset, clamped to the work area.
/// The rounded card inset is aligned to the work-area edge, matching [`placement_for`].
pub fn anchored_hud_position(
    work: [i32; 4],
    window: [i32; 2],
    scale: f64,
    placement: HudPlacement,
) -> (i32, i32) {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let inset = (f64::from(CARD_MARGIN) * scale).round() as i32;
    let [w, h] = window;
    let base = placement_for(work, [inset, inset, w - inset, h - inset], placement.anchor.anchor())
        .unwrap_or((work[0], work[1]));
    let base = clamp_hud_position(work, window, base);
    clamp_hud_position(
        work,
        window,
        (
            base.0.saturating_add(placement.offset[0]),
            base.1.saturating_add(placement.offset[1]),
        ),
    )
}

/// Relative pixel move clamped to the work area. Returns the new frame position and the delta
/// actually applied (which is smaller when the window hits the work-area edge).
pub fn nudge_hud_position(
    work: [i32; 4],
    window: [i32; 2],
    current: (i32, i32),
    dx: i32,
    dy: i32,
) -> ((i32, i32), (i32, i32)) {
    let wanted = (current.0.saturating_add(dx), current.1.saturating_add(dy));
    let clamped = clamp_hud_position(work, window, wanted);
    (clamped, (clamped.0 - current.0, clamped.1 - current.1))
}

fn work_area_of(p: &rune::WindowPlacement) -> Option<[i32; 4]> {
    let ((x, y), (w, h)) = p.work_area.or(p.display)?;
    let (w, h) = (i32::try_from(w).unwrap_or(i32::MAX), i32::try_from(h).unwrap_or(i32::MAX));
    Some([x, y, x.saturating_add(w), y.saturating_add(h)])
}

fn window_extent(p: &rune::WindowPlacement) -> [i32; 2] {
    [
        i32::try_from(p.content_size.0).unwrap_or(i32::MAX),
        i32::try_from(p.content_size.1).unwrap_or(i32::MAX),
    ]
}

pub fn hud_window_options() -> WindowOptions {
    hud_window_options_with_alpha(true)
}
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HudPhase {
    #[default]
    Closed,
    Opening,
    Ready,
    Closing,
    Failed,
}

/// Saved visual geometry only (no voice text, device or session data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HudGeometry {
    pos: (i32, i32),
    logical_size: (u32, u32),
}
impl HudGeometry {
    fn decode(text: &str) -> Option<Self> {
        let [x, y, w, h] = serde_json::from_str::<[i32; 4]>(text).ok()?;
        Self::validated((x,y),w,h)
    }
    fn validated(pos:(i32,i32),w:i32,h:i32) -> Option<Self> {
        ((MIN_SIZE.0 as i32..=MAX_RESIZE_SIZE.0 as i32).contains(&w)
            && (MIN_SIZE.1 as i32..=MAX_RESIZE_SIZE.1 as i32).contains(&h))
            .then_some(Self { pos, logical_size:(w as u32,h as u32) })
    }
    fn from_placement(p: &rune::WindowPlacement) -> Option<Self> {
        if !p.scale.is_finite() || p.scale <= 0. || p.minimized || p.maximized { return None; }
        let work=work_area_of(p)?;
        if work[2]<=work[0] || work[3]<=work[1] { return None; }
        let w=(f64::from(p.content_size.0)/p.scale).round() as i32;
        let h=(f64::from(p.content_size.1)/p.scale).round() as i32;
        Self::validated(clamp_hud_position(work,window_extent(p),p.position),w,h)
    }
    fn size(self) -> (f32,f32) { (self.logical_size.0 as f32,self.logical_size.1 as f32) }
    fn save(self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir)=path.parent() { std::fs::create_dir_all(dir)?; }
        let tmp=path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&[i64::from(self.pos.0),i64::from(self.pos.1),
            i64::from(self.logical_size.0),i64::from(self.logical_size.1)])?)?;
        std::fs::rename(tmp,path)
    }
}

/// Space reserved below the original telemetry; conservative width-based wrapping.
pub fn subtitle_space(width: f32, subtitle: &HudSubtitle) -> f32 {
    if !width.is_finite() || width < MIN_SIZE.0 { return 0.; }
    let chars = subtitle.text.chars().count() + if subtitle.partial {3} else {0};
    let per_line = ((width - 44.) / 12.).floor().max(1.) as usize;
    let lines = chars.div_ceil(per_line).clamp(1, 6);
    24. + lines as f32 * 17.
}

#[derive(Debug, Clone, Copy)]
struct HudExpansion {
    base: HudGeometry,
    reserved: f32,
}

/// Shared-window owner state, separate from the core Engine. Dynamic instances
/// are ephemeral, never keep the app running alone, and use the same key.
pub struct HudLifecycle {
    phase: HudPhase,
    handle: Option<WindowHandle>,
    failure: Option<String>,
    native_alpha: bool,
    placement: HudPlacement,
    geometry_file: Option<PathBuf>,
    geometry: Option<HudGeometry>,
    geometry_settle_until: Option<Instant>,
    geometry_save_at: Option<Instant>,
    expansion: Option<HudExpansion>,
    shown_subtitle: Option<HudSubtitle>,
}

impl Default for HudLifecycle {
    fn default() -> Self {
        Self {
            phase: HudPhase::Closed,
            handle: None,
            failure: None,
            native_alpha: true,
            placement: HudPlacement::default(),
            geometry_file: None,
            geometry: None,
            geometry_settle_until: None,
            geometry_save_at: None,
            expansion: None,
            shown_subtitle: None,
        }
    }
}

impl std::fmt::Debug for HudLifecycle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HudLifecycle")
            .field("phase", &self.phase)
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

impl HudLifecycle {
    pub fn request_native_alpha(&mut self, requested: bool) {
        self.native_alpha = requested;
    }
    pub fn phase(&self) -> HudPhase {
        self.phase
    }
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }
    pub fn wants_open(&self) -> bool {
        matches!(self.phase, HudPhase::Opening | HudPhase::Ready)
    }
    pub fn handle(&self) -> Option<&WindowHandle> {
        self.handle.as_ref()
    }

    /// UI-thread poll only. Is-ready is an SDK first-frame-ready signal, not a
    /// promise that pixels are visible or that native composition passed QA.
    pub fn reconcile(&mut self) {
        let Some(handle) = self.handle.as_ref() else {
            return;
        };
        if handle.is_closed() {
            // Failure/close hooks are authoritative; polling observes a dropped
            // handle too if a native creation fails before the callback arrives.
            if let Some(reason) = handle.failure() {
                self.failure = Some(reason);
                self.phase = HudPhase::Failed;
            } else if self.phase != HudPhase::Failed {
                self.phase = HudPhase::Closed;
            }
            self.handle = None;
            self.expansion = None;
        } else if self.phase == HudPhase::Opening && handle.is_ready() {
            self.phase = HudPhase::Ready;
            self.geometry_settle_until = Some(Instant::now() + Duration::from_millis(500));
            // Use the last observed native position, or the explicit anchor on first launch.
            if let Some(saved) = self.geometry {
                if let Some(p) = handle.placement() {
                    if let Some(work) = work_area_of(&p) {
                        handle.set_position(clamp_hud_position(work, window_extent(&p), saved.pos));
                    }
                }
            } else {
                let _ = self.apply_placement(self.placement);
            }
        }
    }
    /// Stores the anchor and offset used the next time the HUD becomes ready.
    pub fn set_placement(&mut self, placement: HudPlacement) {
        self.placement = placement;
    }

    pub fn configure_geometry_file(&mut self, path: PathBuf) {
        self.geometry = std::fs::read_to_string(&path).ok().as_deref().and_then(HudGeometry::decode);
        self.geometry_file = Some(path);
    }

    /// An explicit anchor is newer than any observed drag or old saved coordinates.
    pub fn forget_geometry(&mut self) {
        self.geometry = None;
        self.geometry_settle_until = Some(Instant::now() + Duration::from_millis(500));
        if let Some(path) = self.geometry_file.as_ref() {
            let _ = std::fs::remove_file(path);
        }
    }

    fn remember_geometry(&mut self, now: Instant, force: bool) {
        if self.phase != HudPhase::Ready || self.expansion.is_some() ||
            self.geometry_settle_until.is_some_and(|deadline| now < deadline) { return; }
        if !force && self.geometry_save_at.is_some_and(|t| now < t) { return; }
        let Some(geometry) = self.handle.as_ref().and_then(WindowHandle::placement)
            .as_ref().and_then(HudGeometry::from_placement) else { return; };
        if Some(geometry) != self.geometry {
            self.geometry = Some(geometry);
            if let Some(path)=self.geometry_file.as_ref() { let _=geometry.save(path); }
        }
        self.geometry_save_at=Some(now+Duration::from_secs(2));
    }

    pub fn subtitle_reserve(&self) -> Option<(f32,f32)> {
        self.expansion.map(|e| (e.base.size().1,e.reserved))
    }

    /// Run only on the UI thread. Expanding preserves the original layout and
    /// chooses a vertical resize anchor from actual free monitor space.
    pub fn poll_subtitle(&mut self, now: Instant, subtitle: Option<HudSubtitle>) -> bool {
        let changed = self.shown_subtitle != subtitle;
        self.shown_subtitle = subtitle;
        self.remember_geometry(now, false);
        if self.phase != HudPhase::Ready { return changed; }
        let Some(handle) = self.handle.as_ref() else { return changed; };
        if let Some(subtitle) = self.shown_subtitle.as_ref() {
            let Some(p) = handle.placement() else { return changed; };
            if self.expansion.is_none() && self.geometry_settle_until.is_some_and(|until| now < until) {
                return changed;
            }
            let Some(base) = self.expansion.map(|e| e.base).or_else(||HudGeometry::from_placement(&p)) else {
                return changed;
            };
            let (w,h)=base.size();
            let reserve = subtitle_space(w,subtitle).min(MAX_RESIZE_SIZE.1-h);
            if reserve < 40. { return changed; }
            if self.expansion.is_none() {
                if let Some(work)=work_area_of(&p) {
                    let below=i64::from(work[3])-i64::from(p.position.1)-i64::from(p.content_size.1);
                    let above=i64::from(p.position.1)-i64::from(work[1]);
                    handle.set_resize_anchor(if below < (f64::from(reserve)*p.scale).round() as i64 && above > below {
                        rune::ResizeAnchor::BottomLeft
                    } else { rune::ResizeAnchor::TopLeft });
                }
                self.geometry=Some(base);
                if let Some(path)=self.geometry_file.as_ref() { let _=base.save(path); }
            }
            if self.expansion.is_none_or(|e| e.reserved != reserve) {
                self.expansion=Some(HudExpansion { base, reserved:reserve });
                handle.resize_instant((w,h+reserve));
                return true;
            }
        } else if let Some(expansion)=self.expansion.take() {
            handle.resize_instant(expansion.base.size());
            self.geometry_settle_until=Some(now+Duration::from_millis(500));
            return true;
        }
        changed
    }

    pub fn placement(&self) -> HudPlacement {
        self.placement
    }

    /// Moves the live HUD to its anchor plus offset. UI thread only; no-op when closed or
    /// before the native placement is available.
    pub fn apply_placement(&self, placement: HudPlacement) -> bool {
        let Some(handle) = self.handle.as_ref() else {
            return false;
        };
        let Some(p) = handle.placement() else {
            return false;
        };
        let Some(work) = work_area_of(&p) else {
            return false;
        };
        handle.set_position(anchored_hud_position(work, window_extent(&p), p.scale, placement));
        true
    }

    /// Relative pixel move of the open HUD, clamped to the monitor work area.
    /// Returns the delta actually applied, or None when the HUD is not open.
    pub fn nudge_visible(&self, dx: i32, dy: i32) -> Option<(i32, i32)> {
        let handle = self.handle.as_ref()?;
        let p = handle.placement()?;
        let Some(work) = work_area_of(&p) else {
            return Some((0, 0));
        };
        let (pos, actual) = nudge_hud_position(work, window_extent(&p), p.position, dx, dy);
        if actual != (0, 0) {
            handle.set_position(pos);
        }
        Some(actual)
    }

    /// Open exactly one secondary window after an explicit click/keyboard/tray
    /// request. Repeated open requests while opening/closing are coalesced;
    /// no native API is called until Rune commits the Tx.
    pub fn open<S: HudOwner + 'static>(
        &mut self,
        tx: &mut Tx,
        view: fn(&S, &mut Cx<S>) -> El,
    ) -> bool {
        // Wait for old close callback/handle retirement before reusing the key.
        self.reconcile();
        if self.handle.is_some()
            || matches!(
                self.phase,
                HudPhase::Opening | HudPhase::Ready | HudPhase::Closing
            )
        {
            return false;
        }
        self.failure = None;
        self.phase = HudPhase::Opening;
        self.handle =
            Some(tx.open_shared_window(shared_hud_spec_with_geometry(view, self.native_alpha, self.geometry)));
        true
    }

    /// WindowHandle::close queues a secondary-only close. A user can still
    /// use the application's normal tray or main-window logic independently.
    pub fn close(&mut self) -> bool {
        self.reconcile();
        self.remember_geometry(Instant::now(), true);
        let Some(handle) = self.handle.as_ref() else {
            return false;
        };
        if self.phase == HudPhase::Closing {
            return false;
        }
        self.phase = HudPhase::Closing;
        handle.close();
        true
    }

    pub fn toggle<S: HudOwner + 'static>(
        &mut self,
        tx: &mut Tx,
        view: fn(&S, &mut Cx<S>) -> El,
    ) -> bool {
        self.reconcile();
        if self.wants_open() {
            self.close()
        } else {
            self.open(tx, view)
        }
    }

    fn note_open_failed(&mut self, reason: &str) {
        self.phase = HudPhase::Failed;
        self.failure = Some(reason.into());
    }

    fn note_close(&mut self) {
        self.handle = None;
        self.expansion = None;
        if self.failure.is_none() {
            self.phase = HudPhase::Closed;
        } else {
            self.phase = HudPhase::Failed;
        }
    }
}

/// How long a heard phrase or AI reply stays visible in the HUD subtitle.
pub const HUD_SUBTITLE_HOLD: Duration = Duration::from_secs(4);
const MAX_SUBTITLE_CHARS: usize = 120;

/// Where a HUD subtitle line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudSubtitleKind {
    /// Speech recognized by voice control (final phrase or live partial words).
    Heard,
    /// Short response from the optional local-AI module.
    AiReply,
}

/// One subtitle line shown inside the HUD card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudSubtitle {
    pub kind: HudSubtitleKind,
    pub text: String,
    /// True while the recognizer is still refining the words (live partial caption).
    pub partial: bool,
}

#[derive(Debug, Clone)]
struct TimedLine {
    text: String,
    at: Instant,
}

fn bounded_line(text: &str) -> String {
    let collapsed: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.chars().count() <= MAX_SUBTITLE_CHARS {
        return collapsed;
    }
    let mut short: String = collapsed.chars().take(MAX_SUBTITLE_CHARS - 1).collect();
    short.push('…');
    short
}

/// Tracks what the HUD should show as its subtitle: what voice control last heard, or a short
/// reply from the optional local-AI module (which takes precedence while fresh).
#[derive(Debug, Default)]
pub struct HudSubtitleState {
    seen_phrase_seq: u64,
    heard: Option<TimedLine>,
    partial: Option<TimedLine>,
    ai: Option<TimedLine>,
}

impl HudSubtitleState {
    /// Feeds the latest voice status snapshot. Unaddressed speech, wake-only phrases and
    /// commands all count as heard activity; nothing is shown when voice control is off or muted.
    pub fn observe_voice(&mut self, status: Option<&dewpoint_voice::VoiceStatus>, now: Instant) {
        let Some(st) = status else {
            self.partial = None;
            return;
        };
        if st.state != dewpoint_voice::VoiceState::Listening {
            self.partial = None;
        }
        if st.state == dewpoint_voice::VoiceState::Listening {
            if st.last_phrase_seq < self.seen_phrase_seq {
                // Recognizer restarted: never replay the previous session's phrase.
                self.seen_phrase_seq = st.last_phrase_seq;
                self.partial = None;
            } else if st.last_phrase_seq > self.seen_phrase_seq {
                self.seen_phrase_seq = st.last_phrase_seq;
                self.partial = None;
                if let Some(text) = st.last_phrase.as_deref().map(bounded_line).filter(|t| !t.is_empty()) {
                    self.heard = Some(TimedLine { text, at: now });
                }
            } else if let Some(text) = st.partial_phrase.as_deref().map(bounded_line).filter(|t| !t.is_empty()) {
                let started = self.partial.as_ref().is_none_or(|p| p.text != text);
                let at = if started { now } else { self.partial.as_ref().map_or(now, |p| p.at) };
                self.partial = Some(TimedLine { text, at });
            } else {
                self.partial = None;
            }
        }
    }

    /// Hook for the optional local-AI module: show a short reply in the HUD instead of the heard
    /// subtitle. An empty reply clears it; replies always contain user-safe plain text only.
    pub fn set_ai_reply(&mut self, text: impl AsRef<str>, now: Instant) {
        let text = bounded_line(text.as_ref());
        self.ai = if text.is_empty() { None } else { Some(TimedLine { text, at: now }) };
    }

    /// Removes any AI reply immediately (the heard subtitle shows again if still fresh).
    pub fn clear_ai_reply(&mut self) {
        self.ai = None;
    }

    /// Current subtitle line, or None when nothing is fresh.
    pub fn current(&self, now: Instant) -> Option<HudSubtitle> {
        let fresh = |line: &TimedLine| now.saturating_duration_since(line.at) < HUD_SUBTITLE_HOLD;
        if let Some(ai) = self.ai.as_ref().filter(|l| fresh(l)) {
            return Some(HudSubtitle { kind: HudSubtitleKind::AiReply, text: ai.text.clone(), partial: false });
        }
        if let Some(partial) = self.partial.as_ref().filter(|l| fresh(l)) {
            return Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: partial.text.clone(), partial: true });
        }
        let heard = self.heard.as_ref().filter(|l| fresh(l))?;
        Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: heard.text.clone(), partial: false })
    }
}

/// Implement on an existing shell's shared state. No extra engine or snapshot
/// ownership is introduced by a second window.
pub trait HudOwner {
    fn hud_lifecycle(&self) -> &HudLifecycle;
    fn hud_lifecycle_mut(&mut self) -> &mut HudLifecycle;
}

fn hud_open_failed<S: HudOwner>(shell: &mut S, reason: &str, _: &mut Tx) {
    shell.hud_lifecycle_mut().note_open_failed(reason);
}
fn hud_closed<S: HudOwner>(shell: &mut S, _: &mut Tx) {
    shell.hud_lifecycle_mut().note_close();
}
fn hud_close_request<S: HudOwner>(shell: &mut S, _: &mut Tx) -> CloseResponse {
    shell.hud_lifecycle_mut().remember_geometry(Instant::now(), true);
    if shell.hud_lifecycle().phase != HudPhase::Failed {
        shell.hud_lifecycle_mut().phase = HudPhase::Closing;
    }
    CloseResponse::Close
}

pub fn shared_hud_spec<S: HudOwner + 'static>(
    view: fn(&S, &mut Cx<S>) -> El,
) -> SharedWindowSpec<S> {
    shared_hud_spec_with_alpha(view, true)
}
pub fn shared_hud_spec_with_alpha<S: HudOwner + 'static>(
    view: fn(&S, &mut Cx<S>) -> El,
    native_alpha: bool,
) -> SharedWindowSpec<S> {
    shared_hud_spec_with_geometry(view, native_alpha, None)
}
fn shared_hud_spec_with_geometry<S: HudOwner + 'static>(
    view: fn(&S, &mut Cx<S>) -> El, native_alpha: bool, geometry:Option<HudGeometry>,
) -> SharedWindowSpec<S> {
    let mut options=hud_window_options_with_alpha(native_alpha);
    if let Some(saved)=geometry {
        // Seed the saved monitor first; reconcile then clamps to the actual
        // work area (including when the saved monitor is disconnected).
        options=options.position(saved.pos);
    }
    SharedWindowSpec::new(HUD_KEY, HUD_TITLE, geometry.map_or(DEFAULT_SIZE,HudGeometry::size), view)
        .options(options)
        .on_open_failed(hud_open_failed::<S>)
        .on_close(hud_closed::<S>)
        .on_close_request(hud_close_request::<S>)
        .on_key(hud_local_key::<S>)
    // Deliberately no keep_running on the secondary window, so close destroys only it.
    // Primary app keep_running/hide-to-tray is a separate policy.
}

fn hud_local_key<S: HudOwner>(_shell: &mut S, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.key == Key::Escape && event.mods == rune::Mods::NONE && !tx.key_repeat() {
        tx.close_window();
        true
    } else {
        false
    }
}

/// The app may use App::keep_running plus an explicit primary-window CloseResponse
/// policy. Never hide the only accessible window when native tray startup failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimaryClosePolicy {
    RetainAndHide,
    GracefulQuit,
}
pub fn primary_close_policy(
    minimize_to_tray: bool,
    tray_host_shown: Option<bool>,
    quitting: bool,
) -> PrimaryClosePolicy {
    if minimize_to_tray && tray_host_shown == Some(true) && !quitting {
        PrimaryClosePolicy::RetainAndHide
    } else {
        PrimaryClosePolicy::GracefulQuit
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayIntent {
    OpenPrimary { activation_token: Option<String> },
    ToggleHud,
    GracefulQuit,
    HostVisibility(bool),
}

/// Pure construction only. Caller must separately create and own the actual
/// Tray. For this preview, use a distinct id so it cannot collide with Dewpoint.
#[cfg(feature = "native-tray")]
pub fn tray_spec(icon: TrayIcon) -> TraySpec {
    TraySpec::new("dewpoint-rune-preview", "Dewpoint Rune Preview", icon)
        .tooltip("Dewpoint Rune Preview")
        .menu(vec![
            TrayItem::action("open", "Open Dewpoint"),
            TrayItem::action("hud", "Toggle HUD"),
            TrayItem::Separator,
            TrayItem::action("quit", "Quit Dewpoint"),
        ])
        .menu_on_primary_click(false)
}
#[cfg(feature = "native-tray")]
pub fn tray_event_intent(event: TrayEvent) -> Option<TrayIntent> {
    match event {
        TrayEvent::Activate { token } => Some(TrayIntent::OpenPrimary {
            activation_token: token,
        }),
        TrayEvent::Menu(id) if id == "open" => Some(TrayIntent::OpenPrimary {
            activation_token: None,
        }),
        TrayEvent::Menu(id) if id == "hud" => Some(TrayIntent::ToggleHud),
        TrayEvent::Menu(id) if id == "quit" => Some(TrayIntent::GracefulQuit),
        TrayEvent::HostChanged(shown) => Some(TrayIntent::HostVisibility(shown)),
        _ => None,
    }
}

/// Focused app shortcuts only. No global shortcut registration or system-wide
/// event hooks. A modal/editor can choose not to call this app-level reducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellIntent {
    ToggleHud,
    TogglePalette,
    Navigate(usize),
    ToggleHelp,
    DismissOverlay,
    PaletteUp,
    PaletteDown,
    PaletteSelect,
}

pub fn focused_shell_intent(
    event: &KeyEvent,
    repeat: bool,
    text_focus: bool,
    palette_open: bool,
    modal_open: bool,
) -> Option<ShellIntent> {
    let mods = event.mods;
    let no_mods = mods == rune::Mods::NONE;
    if no_mods && event.key == Key::Escape && !repeat && (palette_open || modal_open) {
        return Some(ShellIntent::DismissOverlay);
    }
    if no_mods && palette_open {
        return match event.key {
            Key::Up => Some(ShellIntent::PaletteUp),
            Key::Down => Some(ShellIntent::PaletteDown),
            Key::Enter if !repeat => Some(ShellIntent::PaletteSelect),
            _ => None,
        };
    }
    if repeat {
        return None;
    }
    if modal_open && !palette_open {
        return None;
    }
    if mods.cmd && mods.alt && !mods.shift && matches!(event.key, Key::Command('h')) {
        return Some(ShellIntent::ToggleHud);
    }
    if mods.cmd && !mods.alt && !mods.shift {
        if event.is_command('k') {
            return Some(ShellIntent::TogglePalette);
        }
        if !palette_open {
            for (index, digit) in ('1'..='8').enumerate() {
                if event.is_command(digit) {
                    return Some(ShellIntent::Navigate(index));
                }
            }
        }
    }
    // Do not reinterpret AltGr text as a global shortcut.
    if !text_focus
        && !palette_open
        && !mods.cmd
        && !mods.ctrl
        && !mods.alt
        && !mods.logo
        && matches!(&event.key, Key::Text(s) if s == "?" || (mods.shift && s == "/"))
    {
        Some(ShellIntent::ToggleHelp)
    } else {
        None
    }
}

/// Inert source/compile harness: generic spec can render this geometry label
/// if a future integration explicitly chooses to launch it. No controls or
/// placeholder data pretend to represent real hardware.
#[derive(Default, Debug)]
pub struct PreviewHudOwner {
    pub hud: HudLifecycle,
}
impl HudOwner for PreviewHudOwner {
    fn hud_lifecycle(&self) -> &HudLifecycle {
        &self.hud
    }
    fn hud_lifecycle_mut(&mut self) -> &mut HudLifecycle {
        &mut self.hud
    }
}
pub fn preview_hud_view(_: &PreviewHudOwner, cx: &mut Cx<PreviewHudOwner>) -> El {
    let (w, h) = cx.window_size();
    let layout = HudLayout::from_size(w, h);
    rune::text(format!("HUD preview · {:?} · offline", layout.tier))
}
pub fn preview_hud_spec() -> SharedWindowSpec<PreviewHudOwner> {
    shared_hud_spec(preview_hud_view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_matches_source_boundaries() {
        let layout = |w, h| HudLayout::from_size(w, h);
        assert_eq!(layout(470.0, 88.0).tier, HudTier::Compact);
        assert_eq!(layout(299.9, 72.0).tier, HudTier::Micro);
        assert_eq!(layout(300.0, 72.0).tier, HudTier::Tiny);
        assert_eq!(layout(390.0, 84.0).tier, HudTier::Compact);
        assert_eq!(layout(480.0, 142.0).tier, HudTier::Full);
        assert!(!layout(619.9, 142.0).show_quick_chips);
        assert!(layout(620.0, 142.0).show_quick_chips);
        assert!(!layout(429.9, 88.0).compact_battery);
        assert!(layout(430.0, 88.0).compact_battery);
        assert!(layout(480.0, 200.0).score_bars);
        assert!(layout(350.0, 106.0).tiny_sublabel);
        assert_eq!(layout(f32::NAN, 88.0).tier, HudTier::Micro);
        let grips = resize_grips(470.0, 88.0);
        assert_eq!(grips.len(), 8);
        assert_eq!(grips[3].bounds, [448.0, 66.0, 470.0, 88.0]);
    }
    #[test]
    fn workarea_anchor_handles_negative_monitor_coordinates_and_oversize() {
        let work = [-1920, 40, 0, 1080];
        let card = [6, 6, 464, 82];
        assert_eq!(
            placement_for(work, card, HudAnchor::TopLeft),
            Some((-1926, 34))
        );
        assert_eq!(
            placement_for(work, card, HudAnchor::BottomRight),
            Some((-464, 998))
        );
        assert_eq!(
            placement_for([0, 0, 20, 20], card, HudAnchor::Center),
            Some((-6, -6))
        );
        assert_eq!(placement_for([0, 0, 0, 0], card, HudAnchor::Center), None);
    }
    #[test]
    fn options_and_default_lifecycle_do_not_require_window_creation() {
        let spec = preview_hud_spec();
        let opts = hud_window_options();
        assert_eq!(spec.key(), HUD_KEY);
        assert_eq!(opts.min_size, Some(MIN_SIZE));
        assert_eq!(opts.max_size, Some(MAX_RESIZE_SIZE));
        assert!(opts.transparent && opts.borderless && opts.always_on_top && opts.resizable);
        assert!(!opts.click_through);
        assert!(!hud_window_options_with_alpha(false).transparent);
        assert!(
            opts.extra
                .as_ref()
                .and_then(|e| e.windows.as_ref())
                .is_some_and(|w| w.hide_native_border && w.reassert_topmost)
        );
        assert!(spec.options.transparent);
        let mut lifecycle = HudLifecycle::default();
        assert_eq!(lifecycle.phase(), HudPhase::Closed);
        assert!(
            lifecycle.native_alpha,
            "ordinary HUD starts with per-pixel alpha"
        );
        lifecycle.note_open_failed("fixture");
        lifecycle.note_close();
        assert_eq!(lifecycle.phase(), HudPhase::Failed);
        assert_eq!(lifecycle.failure(), Some("fixture"));
        assert_eq!(
            primary_close_policy(true, Some(false), false),
            PrimaryClosePolicy::GracefulQuit
        );
        assert_eq!(
            primary_close_policy(true, Some(true), false),
            PrimaryClosePolicy::RetainAndHide
        );
        assert_eq!(
            primary_close_policy(true, Some(true), true),
            PrimaryClosePolicy::GracefulQuit
        );
    }
    #[test]
    #[cfg(feature = "native-tray")]
    fn tray_intents_do_not_register_global_hooks() {
        assert_eq!(
            tray_event_intent(TrayEvent::Menu("hud".into())),
            Some(TrayIntent::ToggleHud)
        );
        assert_eq!(tray_event_intent(TrayEvent::Menu("unknown".into())), None);
    }
    #[test]
    fn focused_key_intents_do_not_register_global_hooks() {
        let ctrl = rune::Mods::CMD.union(rune::Mods::CTRL);
        let e = KeyEvent {
            key: Key::Command('8'),
            mods: ctrl,
        };
        assert_eq!(
            focused_shell_intent(&e, false, false, false, false),
            Some(ShellIntent::Navigate(7))
        );
        assert_eq!(focused_shell_intent(&e, true, false, false, false), None);
        let altgr = KeyEvent {
            key: Key::Text("h".into()),
            mods: ctrl.union(rune::Mods::ALT),
        };
        assert_eq!(
            focused_shell_intent(&altgr, false, true, false, false),
            None
        );
        let qmark = KeyEvent {
            key: Key::Text("?".into()),
            mods: rune::Mods::SHIFT,
        };
        assert_eq!(
            focused_shell_intent(&qmark, false, false, false, false),
            Some(ShellIntent::ToggleHelp)
        );
        assert_eq!(
            focused_shell_intent(&qmark, false, true, false, false),
            None
        );
    }

    fn voice_status(state: dewpoint_voice::VoiceState, phrase: Option<&str>, seq: u64, partial: Option<&str>) -> dewpoint_voice::VoiceStatus {
        dewpoint_voice::VoiceStatus {
            state,
            detail: "test".into(),
            last_phrase: phrase.map(str::to_string),
            last_phrase_seq: seq,
            last_command: None,
            last_command_at: None,
            input_level: 0.0,
            engine: "test".into(),
            partial_phrase: partial.map(str::to_string),
            wake_enabled: true,
            wake_word: "dewpoint".into(),
            phrase_window_ms: 4_000,
            wake_armed: false,
            wake_armed_remaining_ms: 0,
        }
    }

    #[test]
    fn subtitle_shows_heard_partial_and_ai_reply_then_expires() {
        use dewpoint_voice::VoiceState;
        let t0 = Instant::now();
        let mut sub = HudSubtitleState::default();
        assert_eq!(sub.current(t0), None, "nothing heard yet");
        sub.observe_voice(Some(&voice_status(VoiceState::Listening, None, 0, None)), t0);
        assert_eq!(sub.current(t0), None);

        // Live partial words appear while the user is still speaking.
        sub.observe_voice(Some(&voice_status(VoiceState::Listening, None, 0, Some("dewpoint move the hud"))), t0);
        assert_eq!(
            sub.current(t0 + Duration::from_millis(200)),
            Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: "dewpoint move the hud".into(), partial: true })
        );
        // The finalized phrase replaces the partial, even when the words are identical.
        sub.observe_voice(Some(&voice_status(VoiceState::Listening, Some("Dewpoint, move the HUD 2 pixels to the left"), 1, None)), t0 + Duration::from_millis(500));
        assert_eq!(
            sub.current(t0 + Duration::from_millis(600)),
            Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: "Dewpoint, move the HUD 2 pixels to the left".into(), partial: false })
        );
        // A repeated phrase is noticed through the phrase sequence number and restarts the timer.
        sub.observe_voice(Some(&voice_status(VoiceState::Listening, Some("Dewpoint, move the HUD 2 pixels to the left"), 2, None)), t0 + Duration::from_secs(2));
        assert_eq!(sub.current(t0 + Duration::from_secs(5)).map(|s| s.text), Some("Dewpoint, move the HUD 2 pixels to the left".into()));

        // Heard subtitle clears about four seconds after the last voice activity.
        assert_eq!(sub.current(t0 + Duration::from_secs(2) + HUD_SUBTITLE_HOLD), None);

        // An AI reply replaces the heard subtitle while it is fresh.
        sub.observe_voice(Some(&voice_status(VoiceState::Listening, Some("Dewpoint move hud left 2"), 3, None)), t0 + Duration::from_secs(6));
        sub.set_ai_reply("Moved the HUD left 2 px.", t0 + Duration::from_secs(6));
        assert_eq!(
            sub.current(t0 + Duration::from_secs(7)),
            Some(HudSubtitle { kind: HudSubtitleKind::AiReply, text: "Moved the HUD left 2 px.".into(), partial: false })
        );
        assert_eq!(sub.current(t0 + Duration::from_secs(6) + HUD_SUBTITLE_HOLD), None, "AI reply and older heard line both expire");
    }

    #[test]
    fn subtitle_ignores_muted_or_stopped_voice_and_bounds_text() {
        use dewpoint_voice::VoiceState;
        let t0 = Instant::now();
        let mut sub = HudSubtitleState::default();
        sub.observe_voice(Some(&voice_status(VoiceState::Listening, Some("Dewpoint boost"), 4, None)), t0);
        assert!(sub.current(t0).is_some());
        // Muting clears live partial words but keeps an already heard phrase until it expires.
        sub.observe_voice(Some(&voice_status(VoiceState::Listening, None, 4, Some("stop"))), t0 + Duration::from_millis(100));
        assert!(sub.current(t0 + Duration::from_millis(150)).is_some_and(|s| s.partial));
        sub.observe_voice(Some(&voice_status(VoiceState::Muted, None, 4, None)), t0 + Duration::from_millis(200));
        assert_eq!(sub.current(t0 + Duration::from_millis(250)).map(|s| (s.text, s.partial)), Some(("Dewpoint boost".into(), false)));
        // A restarted recognizer (sequence reset) never replays the previous phrase.
        let mut restarted = HudSubtitleState::default();
        restarted.observe_voice(Some(&voice_status(VoiceState::Listening, Some("old phrase"), 9, None)), t0);
        restarted.observe_voice(Some(&voice_status(VoiceState::Listening, None, 0, None)), t0 + Duration::from_millis(100));
        assert!(restarted.current(t0 + Duration::from_secs(5)).is_none());
        // Long or whitespace-heavy replies are collapsed and bounded.
        sub.set_ai_reply(format!("  {}\n\tsecond line  ", "word ".repeat(60)), t0);
        let line = sub.current(t0).unwrap();
        assert_eq!(line.kind, HudSubtitleKind::AiReply);
        assert!(line.text.chars().count() <= MAX_SUBTITLE_CHARS);
        assert!(!line.text.contains('\n') && line.text.ends_with('…'));
        sub.set_ai_reply("   ", t0);
        assert_eq!(sub.current(t0).map(|s| s.kind), Some(HudSubtitleKind::Heard), "empty AI reply falls back to the heard line");
        sub.clear_ai_reply();
        assert_eq!(sub.current(t0).map(|s| s.kind), Some(HudSubtitleKind::Heard));
    }

    #[test]
    fn hud_placement_anchors_nudges_and_clamps_to_work_area() {
        let work = [0, 0, 1920, 1040];
        let window = [470, 88];
        // Default anchor is top-right with the rounded card inset aligned to the work edge.
        let base = anchored_hud_position(work, window, 1.0, HudPlacement::default());
        assert_eq!(base, (1920 - 470, 0));
        assert_eq!(clamp_hud_position(work, window, base), (1920 - 470, 0), "frame stays inside the work area");
        // Negative offset: "move the hud 2 pixels to the left".
        let moved = anchored_hud_position(work, window, 1.0, HudPlacement { anchor: HudPlacementAnchor::TopRight, offset: [-2, 0] });
        assert_eq!(moved, (1920 - 470 - 2, 0));
        let bottom = anchored_hud_position(work, window, 1.0, HudPlacement { anchor: HudPlacementAnchor::BottomLeft, offset: [10, -4] });
        assert_eq!(bottom, (10, 1040 - 88 - 4));
        let bottom_right = anchored_hud_position(work, window, 1.0, HudPlacement { anchor: HudPlacementAnchor::BottomRight, offset: [0, 0] });
        assert_eq!(bottom_right, (1920 - 470, 1040 - 88));
        // Nudging clamps at the work-area edges and reports only the delta actually applied.
        let ((x, y), actual) = nudge_hud_position(work, window, (100, 100), -200, -30);
        assert_eq!((x, y), (0, 70));
        assert_eq!(actual, (-100, -30));
        let ((x, y), actual) = nudge_hud_position(work, window, (1440, 100), 10, 0);
        assert_eq!((x, y), (1450, 100));
        assert_eq!(actual, (10, 0));
        assert_eq!(nudge_hud_position(work, window, (100, 100), -2, 5).1, (-2, 5));
        // Scale factor converts the card inset to physical pixels.
        let hi = anchored_hud_position([0, 0, 2880, 1560], [940, 176], 2.0, HudPlacement { anchor: HudPlacementAnchor::TopLeft, offset: [0, 0] });
        assert_eq!(hi, (0, 0));
        // Placement round-trips through persisted voice preferences.
        let mut prefs = dewpoint_voice::VoicePrefs::default();
        let placement = HudPlacement { anchor: HudPlacementAnchor::BottomLeft, offset: [-12, 34] };
        placement.write_prefs(&mut prefs);
        assert_eq!(prefs.hud_anchor, "bottom_left");
        assert_eq!(prefs.hud_offset, [-12, 34]);
        assert_eq!(HudPlacement::from_prefs(&prefs), placement);
        assert_eq!(HudPlacement::from_prefs(&dewpoint_voice::VoicePrefs { hud_anchor: "bogus".into(), ..Default::default() }), HudPlacement::default());
        assert_eq!(HudPlacementAnchor::from_voice(dewpoint_voice::HudPosition::Center), HudPlacementAnchor::Center);
    }
    #[test]
    fn hud_position_persists_across_reopen() {
        let mut prefs = dewpoint_voice::VoicePrefs::default();
        let placement = HudPlacement {
            anchor: HudPlacementAnchor::BottomLeft,
            offset: [12, -8],
        };
        placement.write_prefs(&mut prefs);
        assert_eq!(HudPlacement::from_prefs(&prefs), placement);
        // Reopening at a non-top-right persisted placement keeps the saved anchor.
        assert_ne!(placement.anchor, HudPlacementAnchor::TopRight);
    }
}

#[cfg(test)]
mod hud_geometry_tests {
    use super::*;
    #[test]
    fn hud_geometry_validates_and_preserves_negative_monitor_coordinates() {
        let g=HudGeometry::decode("[-1100,80,470,88]").unwrap();
        assert_eq!(g.pos,(-1100,80));
        assert_eq!(g.size(),DEFAULT_SIZE);
        assert_eq!(clamp_hud_position([-1920,0,0,1080],[470,88],g.pos),g.pos);
        assert_eq!(clamp_hud_position([0,0,1920,1080],[470,88],g.pos),(0,80));
        assert!(HudGeometry::decode("[0,0,0,88]").is_none());
        assert!(HudGeometry::decode("[0,0,470,1001]").is_none());
        assert!(HudGeometry::decode("[0,0,470,88,5]").is_none());
    }
    #[test]
    fn subtitle_space_reserves_more_height_for_longer_lines_and_narrower_hud() {
        let l=|text:&str| HudSubtitle { kind:HudSubtitleKind::Heard,text:text.into(),partial:false };
        let brief=l("A short phrase");
        let long=l(&"W".repeat(120));
        assert!(subtitle_space(470., &long)>subtitle_space(470.,&brief));
        assert!(subtitle_space(300.,&long)>subtitle_space(620.,&long));
        assert_eq!(subtitle_space(f32::NAN,&brief),0.);
    }
}

#[cfg(test)]
mod hud_caption_expiry_tests {
    use super::*;
    #[test]
    fn poll_reports_expiry_not_only_new_phrase() {
        let now=Instant::now();
        let mut life=HudLifecycle::default();
        let subtitle=HudSubtitle { kind:HudSubtitleKind::AiReply,text:"Fixture".into(),partial:false };
        assert!(life.poll_subtitle(now,Some(subtitle.clone())));
        assert!(!life.poll_subtitle(now,Some(subtitle)));
        assert!(life.poll_subtitle(now+HUD_SUBTITLE_HOLD,None));
        assert!(!life.poll_subtitle(now+HUD_SUBTITLE_HOLD,None));
    }
}
