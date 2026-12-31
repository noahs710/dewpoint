//! Native HUD/window compatibility for the pinned Rune SDK.
//! This module creates no native windows, tray icons, shortcuts, BLE sessions
//! or background tasks by itself. App owners explicitly invoke UI-thread operations.
//! R4's independent Windows DX12/DWM witness verified transparent, translucent and
//! opaque composed pixels on RX 9060 XT using these HUD options. Full interactive
//! HUD, other adapter and input/chrome behavior are separate runtime acceptance.
use rune::{
    CloseResponse, Cx, El, Key, KeyEvent, ResizeEdge, SharedWindowSpec, Tx, WindowHandle,
};

#[cfg(feature = "native-tray")]
use rune::{TrayEvent, TrayIcon, TrayItem, TraySpec};

use std::path::PathBuf;
use std::time::{Duration, Instant};

#[path = "hud_window_options.rs"]
mod hud_window_options;
pub use hud_window_options::{hud_window_options_with_alpha, MIN_SIZE, MAX_RESIZE_SIZE};

pub const HUD_KEY: &str = "dewpoint_hud";
pub const HUD_TITLE: &str = "Dewpoint HUD";
pub const DEFAULT_SIZE: (f32, f32) = (470.0, 88.0);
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
    TopLeft, TopCenter, TopRight,
    MiddleLeft, Center, MiddleRight,
    BottomLeft, BottomCenter, BottomRight,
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
        HudAnchor::TopCenter => (dx/2,0),
        HudAnchor::TopRight => (dx, 0),
        HudAnchor::MiddleLeft => (0,dy/2),
        HudAnchor::Center => (dx / 2, dy / 2),
        HudAnchor::MiddleRight => (dx,dy/2),
        HudAnchor::BottomLeft => (0, dy),
        HudAnchor::BottomCenter => (dx/2,dy),
        HudAnchor::BottomRight => (dx, dy),
    };
    Some((
        i32::try_from(wl + px - cl).ok()?,
        i32::try_from(wt + py - ct).ok()?,
    ))
}

/// Anchor preset of the HUD inside the monitor work area. Persisted by id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HudPlacementAnchor {
    TopLeft, TopCenter,
    #[default]
    TopRight,
    MiddleLeft, Center, MiddleRight,
    BottomLeft, BottomCenter, BottomRight,
}

impl HudPlacementAnchor {
    pub const ALL:[Self;9]=[
        Self::TopLeft,Self::TopCenter,Self::TopRight,
        Self::MiddleLeft,Self::Center,Self::MiddleRight,
        Self::BottomLeft,Self::BottomCenter,Self::BottomRight,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::TopLeft => "top_left",
            Self::TopCenter => "top_center",
            Self::MiddleLeft => "middle_left",
            Self::MiddleRight => "middle_right",
            Self::BottomCenter => "bottom_center",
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
            Self::TopCenter => "Top center",
            Self::MiddleLeft => "Middle left",
            Self::MiddleRight => "Middle right",
            Self::BottomCenter => "Bottom center",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
            Self::Center => "Center",
        }
    }
    pub fn anchor(self) -> HudAnchor {
        match self {
            Self::TopLeft => HudAnchor::TopLeft,
            Self::TopCenter => HudAnchor::TopCenter,
            Self::MiddleLeft => HudAnchor::MiddleLeft,
            Self::MiddleRight => HudAnchor::MiddleRight,
            Self::BottomCenter => HudAnchor::BottomCenter,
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
            P::TopCenter => Self::TopCenter,
            P::MiddleLeft => Self::MiddleLeft,
            P::MiddleRight => Self::MiddleRight,
            P::BottomCenter => Self::BottomCenter,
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
    (clamped, (clamped.0.saturating_sub(current.0), clamped.1.saturating_sub(current.1)))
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
    fn size(self) -> (f32,f32) { (self.logical_size.0 as f32,self.logical_size.1 as f32) }
    fn save(self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(dir)=path.parent() { std::fs::create_dir_all(dir)?; }
        let tmp=path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&[i64::from(self.pos.0),i64::from(self.pos.1),
            i64::from(self.logical_size.0),i64::from(self.logical_size.1)])?)?;
        std::fs::rename(tmp,path)
    }
}

/// Minimum room for a complete single body line, including the caption title,
/// border, horizontal caption gap and bottom padding in hud_view. Shared by
/// the native growth admission and actual layout so partial capacity cannot clip
/// a one-line caption into a sliver.
pub const HUD_SUBTITLE_MIN_RESERVE: f32 = 44.;

/// Space reserved below the original telemetry; conservative width-based wrapping.
pub fn subtitle_space_scaled(width: f32, subtitle: &HudSubtitle, scale: f32) -> f32 {
    if !width.is_finite() || width < MIN_SIZE.0 { return 0.; }
    let scale = if scale.is_finite() { scale.clamp(0.85, 1.35) } else { 1.0 };
    let chars = subtitle.text.chars().count() + if subtitle.partial {3} else {0};
    let per_line = ((width - 58.) / (13. * scale)).floor().max(1.) as usize;
    let lines = chars.div_ceil(per_line).clamp(1, 6);
    HUD_SUBTITLE_MIN_RESERVE * scale + (lines - 1) as f32 * 18. * scale
}
#[cfg(test)]
pub fn subtitle_space(width: f32, subtitle: &HudSubtitle) -> f32 {
    subtitle_space_scaled(width, subtitle, 1.0)
}

/// Keep the height stable when an interim transcription rewrites itself.
/// Without this, a shorter partial hypothesis collapses the native window,
/// followed immediately by another growth request for the same utterance.
/// Monitor capacity and the native maximum remain hard bounds even when the
/// last reserved area was larger.
fn caption_reserve(wanted: f32, previous: Option<f32>, partial: bool, capacity: f32) -> f32 {
    let wanted = if partial { wanted.max(previous.unwrap_or(0.)) } else { wanted };
    wanted.min(capacity.max(0.))
}

/// Native coordinates are converted only from a valid current monitor and DPI.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HudFrame {
    work: [i32; 4],
    pos: (i32, i32),
    extent: [i32; 2],
    scale: f64,
}
impl HudFrame {
    fn from_placement(p: &rune::WindowPlacement) -> Option<Self> {
        if !p.scale.is_finite() || p.scale <= 0. || p.minimized || p.maximized { return None; }
        let work=work_area_of(p)?;
        let extent=window_extent(p);
        if work[2]<=work[0] || work[3]<=work[1] || extent[0]<=0 || extent[1]<=0 { return None; }
        Some(Self { work, pos:p.position, extent, scale:p.scale })
    }
    fn logical_size(self) -> (f32,f32) {
        ((f64::from(self.extent[0])/self.scale) as f32,
            (f64::from(self.extent[1])/self.scale) as f32)
    }
    fn without_caption(self, reserved:f32, anchor:GrowthAnchor) -> Option<HudGeometry> {
        if !reserved.is_finite() || reserved<0. { return None; }
        let caption_px=(f64::from(reserved)*self.scale).round() as i32;
        let base_extent=[self.extent[0],self.extent[1].checked_sub(caption_px)?];
        let pos=match anchor {
            GrowthAnchor::Top => self.pos,
            GrowthAnchor::Bottom => (self.pos.0,self.pos.1.saturating_add(caption_px)),
        };
        let w=(f64::from(base_extent[0])/self.scale).round() as i32;
        let h=(f64::from(base_extent[1])/self.scale).round() as i32;
        HudGeometry::validated(clamp_hud_position(self.work,base_extent,pos),w,h)
    }
    fn with_position(self,pos:(i32,i32))->Self { Self { pos,..self } }
    fn available(self, base:HudGeometry, anchor:GrowthAnchor) -> f32 {
        let base_px=(f64::from(base.logical_size.1)*self.scale).round() as i64;
        let free=match anchor {
            GrowthAnchor::Top => i64::from(self.work[3])-i64::from(base.pos.1)-base_px,
            GrowthAnchor::Bottom => i64::from(base.pos.1)-i64::from(self.work[1]),
        };
        (free.max(0) as f64/self.scale).floor() as f32
    }
}

/// A saved monitor can be unplugged or a desktop rearranged while the HUD is
/// open. Recover a wholly invisible frame only after two identical native
/// observations; partial visibility and ordinary dragging are left alone.
/// Each unchanged offscreen frame gets at most one recovery request.
#[derive(Debug, Default)]
struct OffscreenRecovery {
    candidate: Option<HudFrame>,
    requested: bool,
}
impl OffscreenRecovery {
    fn observe(&mut self, frame: HudFrame) -> Option<(i32,i32)> {
        let [left,top,right,bottom] = frame.work.map(i64::from);
        let (x,y) = (i64::from(frame.pos.0),i64::from(frame.pos.1));
        let [w,h] = frame.extent.map(i64::from);
        let intersects = x < right && x+w > left && y < bottom && y+h > top;
        if intersects || right <= left || bottom <= top || w <= 0 || h <= 0 {
            *self = Self::default();
            return None;
        }
        if self.candidate != Some(frame) {
            *self = Self { candidate: Some(frame), requested:false };
            return None;
        }
        if self.requested { return None; }
        self.requested=true;
        Some(clamp_hud_position(frame.work,frame.extent,frame.pos))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GrowthAnchor { Top, Bottom }
impl GrowthAnchor {
    fn rune_anchor(self)->rune::ResizeAnchor {
        match self { Self::Top=>rune::ResizeAnchor::TopLeft,Self::Bottom=>rune::ResizeAnchor::BottomLeft }
    }
    fn choose(frame:HudFrame,base:HudGeometry,wanted:f32)->Self {
        let below=frame.available(base,Self::Top);
        let above=frame.available(base,Self::Bottom);
        if below<wanted && above>below { Self::Bottom } else { Self::Top }
    }
    fn explicit(placement:HudPlacement)->Option<Self> {
        match placement.anchor {
            HudPlacementAnchor::TopLeft|HudPlacementAnchor::TopCenter|HudPlacementAnchor::TopRight=>Some(Self::Top),
            HudPlacementAnchor::BottomLeft|HudPlacementAnchor::BottomCenter|HudPlacementAnchor::BottomRight=>Some(Self::Bottom),
            HudPlacementAnchor::MiddleLeft|HudPlacementAnchor::Center|HudPlacementAnchor::MiddleRight=>None,
        }
    }
}
#[derive(Debug, Clone, Copy)]
struct HudExpansion {
    base: HudGeometry,
    reserved: f32,
    anchor: GrowthAnchor,
    requested_at: Instant,
    acknowledged: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpansionObservation {
    Waiting,
    Base(HudGeometry),
    UserCollapsed(HudGeometry),
}
impl HudExpansion {
    fn target(self)->(f32,f32) { let (w,h)=self.base.size(); (w,h+self.reserved) }
    /// Don't infer user resize from a stale native result before the queued
    /// native expansion has been observed. Once acknowledged, further physical
    /// moves and manual resizes are the user's new base geometry.
    fn observe(&mut self,frame:HudFrame)->ExpansionObservation {
        let (w,h)=frame.logical_size();
        let (target_w,target_h)=self.target();
        if (w-target_w).abs()<=1. && (h-target_h).abs()<=1. { self.acknowledged=true; }
        if !self.acknowledged { return ExpansionObservation::Waiting; }
        if let Some(base)=frame.without_caption(self.reserved,self.anchor) {
            self.base=base;
            ExpansionObservation::Base(base)
        } else if let Some(base)=frame.without_caption(0.,GrowthAnchor::Top) {
            // Explicit shrink below telemetry + caption space: don't fight the user.
            ExpansionObservation::UserCollapsed(base)
        } else { ExpansionObservation::Waiting }
    }
}
#[derive(Debug,Clone,Copy)]
enum RestorePlacement { Saved(HudGeometry), Anchor(HudPlacement) }
impl RestorePlacement {
    fn target(self,frame:HudFrame)->(i32,i32) {
        match self {
            Self::Saved(saved)=>clamp_hud_position(frame.work,frame.extent,saved.pos),
            Self::Anchor(placement)=>anchored_hud_position(frame.work,frame.extent,frame.scale,placement),
        }
    }
}
const HUD_PLACEMENT_SETTLE: Duration=Duration::from_millis(350);
const HUD_EXPANSION_TIMEOUT: Duration=Duration::from_secs(1);

/// Physical desktop pixels. When a caption is expanded, observed/saved
/// coordinates refer to the normal HUD base rather than the temporary island.
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct HudPositionReadback {
    pub observed:Option<(i32,i32)>,
    pub saved:Option<(i32,i32)>,
    pub work_area:Option<[i32;4]>,
    pub pending:bool,
}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct HudAbsoluteMove {
    pub requested:(i32,i32),
    pub applied:(i32,i32),
}
#[derive(Debug,Clone,Copy)]
struct QueuedPosition {
    target:(i32,i32),
    work:[i32;4],
    extent:[i32;2],
    scale:f64,
}
impl QueuedPosition {
    fn new(frame:HudFrame,target:(i32,i32))->Self {
        Self {target,work:frame.work,extent:frame.extent,scale:frame.scale}
    }
    fn compatible(self,frame:HudFrame)->bool {
        self.work==frame.work && self.extent==frame.extent && self.scale==frame.scale
    }
    /// Repeated one-pixel presses before native placement echoes must accumulate
    /// from the queued target, not repeatedly request the same physical pixel.
    fn origin(self,frame:HudFrame,settling:bool)->(i32,i32) {
        if settling && self.compatible(frame) {self.target} else {frame.pos}
    }
}
fn base_extent(frame:HudFrame,reserve:f32)->[i32;2] {
    [frame.extent[0],frame.extent[1].saturating_sub((f64::from(reserve)*frame.scale).round()as i32).max(1)]
}
fn absolute_frame_target(frame:HudFrame,reserve:f32,anchor:GrowthAnchor,wanted:(i32,i32))->(i32,i32) {
    let caption_px=(f64::from(reserve)*frame.scale).round()as i32;
    let frame_pos=(wanted.0,if anchor==GrowthAnchor::Bottom {wanted.1.saturating_sub(caption_px)} else {wanted.1});
    clamp_hud_position(frame.work,frame.extent,frame_pos)
}
fn exact_offset(frame:HudFrame,base:HudGeometry,reserve:f32,anchor:HudPlacementAnchor)->HudPlacement {
    let origin=anchored_hud_position(frame.work,base_extent(frame,reserve),frame.scale,HudPlacement::at_anchor(anchor));
    HudPlacement{anchor,offset:[base.pos.0.saturating_sub(origin.0),base.pos.1.saturating_sub(origin.1)]}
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
    geometry_dirty: bool,
    offscreen_recovery: OffscreenRecovery,
    queued_position: Option<QueuedPosition>,
    restore_pending: Option<RestorePlacement>,
    caption_suppressed: bool,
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
            geometry_dirty:false,
            offscreen_recovery: OffscreenRecovery::default(),
            queued_position:None,
            restore_pending: None,
            caption_suppressed: false,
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
    /// Ready does not prove a visible native window. This observation is
    /// independent of focus, so a background but shown HUD is eligible.
    pub(crate) fn voice_surface_visible(&self)->bool {
        self.phase==HudPhase::Ready && self.handle.as_ref()
            .is_some_and(crate::main_window_spec::voice_surface_is_visible)
    }


    /// UI-thread poll only. Is-ready is an SDK first-frame-ready signal, not a
    /// promise that pixels are visible or that native composition passed QA.
    pub fn reconcile(&mut self) {
        let Some(handle) = self.handle.as_ref() else { return; };
        if handle.is_closed() {
            if let Some(reason)=handle.failure() {
                self.failure=Some(reason);
                self.phase=HudPhase::Failed;
            } else if self.phase != HudPhase::Failed { self.phase=HudPhase::Closed; }
            self.handle=None;
            self.expansion=None;
            self.queued_position=None;
            self.restore_pending=None;
            self.offscreen_recovery=OffscreenRecovery::default();
            return;
        }
        if self.phase==HudPhase::Opening && handle.is_ready() {
            self.phase=HudPhase::Ready;
        }
        if self.phase==HudPhase::Ready {
            let _=self.try_restore(Instant::now());
        }
    }
    /// Stores the anchor and offset used the next time the HUD becomes ready.
    pub fn set_placement(&mut self, placement: HudPlacement) {
        self.placement=placement;
        if matches!(self.restore_pending,Some(RestorePlacement::Anchor(_))) {
            self.restore_pending=Some(RestorePlacement::Anchor(placement));
        }
    }

    pub fn configure_geometry_file(&mut self, path: PathBuf) {
        self.geometry = std::fs::read_to_string(&path).ok().as_deref().and_then(HudGeometry::decode);
        self.geometry_file = Some(path);
    }

    /// An explicit anchor is newer than any observed drag or old saved coordinates.
    pub fn forget_geometry(&mut self) {
        self.geometry = None;
        self.geometry_dirty=false;
        self.queued_position=None;
        self.geometry_settle_until = Some(Instant::now() + HUD_PLACEMENT_SETTLE);
        if let Some(path) = self.geometry_file.as_ref() {
            let _ = std::fs::remove_file(path);
        }
    }

    fn persist_geometry(&mut self,geometry:HudGeometry,now:Instant,force:bool) {
        self.geometry_dirty|=Some(geometry)!=self.geometry;
        self.geometry=Some(geometry);
        if self.geometry_dirty && (force || self.geometry_save_at.is_none_or(|t|now>=t)) {
            self.geometry_dirty=self.geometry_file.as_ref().is_some_and(|path|geometry.save(path).is_err());
            self.geometry_save_at=Some(now+Duration::from_secs(2));
        }
    }

    /// A close can race a geometry settle, native handle teardown, or an
    /// outstanding expansion. Flush the last *validated* observation even
    /// when no safe new frame is available; never persist guessed coordinates.
    fn flush_observed_geometry(&mut self, now: Instant) {
        if self.geometry_dirty {
            if let Some(geometry)=self.geometry {
                self.persist_geometry(geometry,now,true);
            }
        }
    }

    /// Restore once valid geometry becomes observable. Do not overwrite a saved
    /// monitor position with default startup coordinates while the frame is unsettled.
    fn try_restore(&mut self,now:Instant)->bool {
        let Some(pending)=self.restore_pending else { return true; };
        if self.phase!=HudPhase::Ready { return false; }
        let Some(handle)=self.handle.as_ref() else { return false; };
        let Some(frame)=handle.placement().as_ref().and_then(HudFrame::from_placement) else { return false; };
        let pos=pending.target(frame);
        if let (Some(expansion),RestorePlacement::Anchor(placement))=(&mut self.expansion,pending) {
            if let Some(anchor)=GrowthAnchor::explicit(placement) {
                expansion.anchor=anchor;
                handle.set_resize_anchor(anchor.rune_anchor());
            }
        }
        handle.set_position(pos);
        self.queued_position=Some(QueuedPosition::new(frame,pos));
        self.restore_pending=None;
        self.geometry_settle_until=Some(now+HUD_PLACEMENT_SETTLE);
        // For an explicit anchor, the validated target is user-authorized and
        // should survive immediate close even if the native move is still queued.
        if matches!(pending,RestorePlacement::Anchor(_)) {
            let target=frame.with_position(pos);
            let geometry=if let Some(expansion)=self.expansion.as_mut() {
                if expansion.acknowledged {
                    match expansion.observe(target) {
                        ExpansionObservation::Base(base)=>Some(base),
                        _=>None,
                    }
                } else { None }
            } else { target.without_caption(0.,GrowthAnchor::Top) };
            if let Some(geometry)=geometry { self.persist_geometry(geometry,now,true); }
        }
        true
    }

    fn remember_geometry(&mut self, now: Instant, force: bool)->bool {
        if self.phase != HudPhase::Ready || self.restore_pending.is_some() ||
            self.geometry_settle_until.is_some_and(|deadline| now < deadline) {
            if force { self.flush_observed_geometry(now); }
            return false;
        }
        let Some(frame)=self.handle.as_ref().and_then(WindowHandle::placement)
            .as_ref().and_then(HudFrame::from_placement) else {
            if force { self.flush_observed_geometry(now); }
            return false;
        };
        let queued=self.queued_position.take().is_some();
        let settled=self.geometry_settle_until.take().is_some();
        // Never reposition while explicitly closing, restoring a known position,
        // or waiting for a requested resize to be acknowledged. The valid
        // native monitor's work area also excludes taskbars at any DPI.
        if !force && !queued && !settled && self.expansion.is_none_or(|e|e.acknowledged) {
            if let Some(pos)=self.offscreen_recovery.observe(frame) {
                if let Some(handle)=self.handle.as_ref() {
                    handle.set_position(pos);
                    self.queued_position=Some(QueuedPosition::new(frame,pos));
                    self.geometry_settle_until=Some(now+HUD_PLACEMENT_SETTLE);
                    return true;
                }
            }
        }
        let previous=self.geometry;
        let geometry=if let Some(expansion)=self.expansion.as_mut() {
            match expansion.observe(frame) {
                ExpansionObservation::Waiting=>None,
                ExpansionObservation::Base(base)=>Some(base),
                ExpansionObservation::UserCollapsed(base)=>{
                    self.expansion=None;
                    self.caption_suppressed=true;
                    Some(base)
                }
            }
        } else { frame.without_caption(0.,GrowthAnchor::Top) };
        if let Some(geometry)=geometry {
            self.persist_geometry(geometry,now,force);
        } else if force {
            self.flush_observed_geometry(now);
        }
        queued || settled || previous!=self.geometry
    }

    /// Native placement is a read-only cached observation, never a screen capture.
    pub fn position_readback(&self,now:Instant)->HudPositionReadback {
        let frame=self.handle.as_ref().and_then(WindowHandle::placement).as_ref().and_then(HudFrame::from_placement);
        let observed=if self.phase==HudPhase::Ready {
            frame.and_then(|f|match self.expansion {
                Some(e) if e.acknowledged=>f.without_caption(e.reserved,e.anchor),
                Some(_)=>None,
                None=>f.without_caption(0.,GrowthAnchor::Top),
            }).map(|g|g.pos)
        } else {None};
        HudPositionReadback {observed,saved:self.geometry.map(|g|g.pos),work_area:frame.map(|f|f.work),
            pending:self.restore_pending.is_some() || self.geometry_settle_until.is_some_and(|t|now<t)
                || self.expansion.is_some_and(|e|!e.acknowledged)}
    }

    pub fn subtitle_reserve(&self) -> Option<(f32,f32)> {
        self.expansion.filter(|e|e.acknowledged).map(|e| (e.base.size().1,e.reserved))
    }

    /// Run only on the UI thread. Native growth is temporary; every subsequent
    /// observed manual move/resize updates the original logical base geometry.
    #[cfg(test)]
    pub fn poll_subtitle(&mut self, now: Instant, subtitle: Option<HudSubtitle>) -> bool {
        self.poll_subtitle_scaled(now, subtitle, 1.0)
    }
    pub fn poll_subtitle_scaled(&mut self, now: Instant, subtitle: Option<HudSubtitle>, scale: f32) -> bool {
        let changed=self.shown_subtitle!=subtitle;
        let old_reserve=self.subtitle_reserve();
        self.shown_subtitle=subtitle;
        let geometry_changed=self.remember_geometry(now,false);
        let changed=changed || geometry_changed || old_reserve!=self.subtitle_reserve();
        if self.shown_subtitle.is_none() { self.caption_suppressed=false; }
        if self.phase!=HudPhase::Ready || self.restore_pending.is_some() { return changed; }
        let Some(handle)=self.handle.as_ref() else { return changed; };
        if let Some(subtitle)=self.shown_subtitle.as_ref() {
            if self.caption_suppressed || self.geometry_settle_until.is_some_and(|until| now<until) {
                return changed;
            }
            let Some(frame)=handle.placement().as_ref().and_then(HudFrame::from_placement) else { return changed; };
            if let Some(expansion)=self.expansion {
                if !expansion.acknowledged {
                    if now.saturating_duration_since(expansion.requested_at)>=HUD_EXPANSION_TIMEOUT {
                        // Acknowledge no native growth rather than displaying
                        // clipped text or inferring a fictitious user resize.
                        self.expansion=None;
                        self.caption_suppressed=true;
                        handle.resize_instant(expansion.base.size());
                        self.geometry_settle_until=Some(now+HUD_PLACEMENT_SETTLE);
                        return true;
                    }
                    return changed;
                }
            }
            let Some(base)=self.expansion.map(|e|e.base).or_else(||frame.without_caption(0.,GrowthAnchor::Top)) else { return changed; };
            let (w,h)=base.size();
            let wanted=subtitle_space_scaled(w,subtitle,scale);
            let anchor=self.expansion.map_or_else(||GrowthAnchor::choose(frame,base,wanted),|e|e.anchor);
            let capacity=(MAX_RESIZE_SIZE.1-h).min(frame.available(base,anchor));
            let reserve=caption_reserve(wanted,self.expansion.map(|e|e.reserved),subtitle.partial,capacity);
            // If the monitor cannot fit even one caption line, don't risk
            // hiding telemetry. Partial capacity uses a scrollable caption.
            if reserve<HUD_SUBTITLE_MIN_RESERVE {
                if let Some(expansion)=self.expansion.take() {
                    handle.resize_instant(expansion.base.size());
                    self.geometry_settle_until=Some(now+HUD_PLACEMENT_SETTLE);
                    self.caption_suppressed=true;
                    return true;
                }
                return changed;
            }
            if self.expansion.is_none_or(|e|e.reserved!=reserve) {
                handle.set_resize_anchor(anchor.rune_anchor());
                handle.resize_instant((w,h+reserve));
                self.expansion=Some(HudExpansion { base,reserved:reserve,anchor,requested_at:now,acknowledged:false });
                self.persist_geometry(base,now,true);
                return true;
            }
        } else if let Some(expansion)=self.expansion.take() {
            handle.resize_instant(expansion.base.size());
            self.geometry_settle_until=Some(now+HUD_PLACEMENT_SETTLE);
            return true;
        }
        changed
    }

    pub fn placement(&self) -> HudPlacement {
        self.placement
    }

    /// Moves the live HUD to its anchor plus offset. UI thread only; no-op when closed or
    /// before the native placement is available.
    pub fn apply_placement(&mut self, placement: HudPlacement) -> bool {
        if !self.wants_open() { return false; }
        self.restore_pending=Some(RestorePlacement::Anchor(placement));
        self.try_restore(Instant::now())
    }

    pub fn position_editable(&self)->bool { self.editable_frame().is_some() }
    fn editable_frame(&self)->Option<HudFrame> {
        if self.phase!=HudPhase::Ready || self.restore_pending.is_some()
            || self.expansion.is_some_and(|e|!e.acknowledged) {return None;}
        self.handle.as_ref()?.placement().as_ref().and_then(HudFrame::from_placement)
    }
    fn placement_parts(&self)->(f32,GrowthAnchor) {
        self.expansion.map_or((0.,GrowthAnchor::Top),|e|(e.reserved,e.anchor))
    }
    fn move_frame(&mut self,frame:HudFrame,pos:(i32,i32),now:Instant)->Option<HudGeometry> {
        let (reserve,anchor)=self.placement_parts();
        let target=frame.with_position(pos);
        let geometry=target.without_caption(reserve,anchor)?;
        self.handle.as_ref()?.set_position(pos);
        self.queued_position=Some(QueuedPosition::new(frame,pos));
        self.geometry_settle_until=Some(now+HUD_PLACEMENT_SETTLE);
        if let Some(expansion)=self.expansion.as_mut() {
            let _=expansion.observe(target);
        }
        self.placement=exact_offset(frame,geometry,reserve,self.placement.anchor);
        self.persist_geometry(geometry,now,true);
        Some(geometry)
    }

    /// Relative pixel move of the open HUD, clamped to its current monitor work area.
    /// Repeated presses accumulate during native event latency.
    pub fn nudge_visible(&mut self,dx:i32,dy:i32)->Option<(i32,i32)> {
        let frame=self.editable_frame()?;
        let now=Instant::now();
        let settling=self.geometry_settle_until.is_some_and(|until|now<until);
        let origin=self.queued_position.map_or(frame.pos,|queued|queued.origin(frame,settling));
        let (pos,actual)=nudge_hud_position(frame.work,frame.extent,origin,dx,dy);
        if actual!=(0,0) {self.move_frame(frame,pos,now)?;}
        Some(actual)
    }

    /// Explicit absolute base coordinates in physical desktop pixels, constrained
    /// to the monitor currently hosting the HUD. Drag to another monitor first.
    pub fn set_absolute_visible(&mut self,x:i32,y:i32)->Option<HudAbsoluteMove> {
        let frame=self.editable_frame()?;
        let (reserve,anchor)=self.placement_parts();
        let requested=(x,y);
        let target=absolute_frame_target(frame,reserve,anchor,requested);
        let geometry=self.move_frame(frame,target,Instant::now())?;
        Some(HudAbsoluteMove{requested,applied:geometry.pos})
    }

    /// Open exactly one secondary window after an explicit click/keyboard/tray
    /// request. Repeated open requests while opening/closing are coalesced;
    /// no native API is called until Rune commits the Tx.
    pub fn open<S: HudOwner + 'static>(
        &mut self,
        tx: &mut Tx,
        view: fn(&S, &mut Cx<S>) -> El,
    ) -> bool {
        self.open_with_policy(tx, view, false)
    }

    /// An automatic mini-player must not activate the window in front of a game
    /// or other active application; manual HUD opens retain their normal policy.
    pub(crate) fn open_for_routine<S: HudOwner + 'static>(
        &mut self,
        tx: &mut Tx,
        view: fn(&S, &mut Cx<S>) -> El,
    ) -> bool {
        self.open_with_policy(tx, view, true)
    }

    fn open_with_policy<S: HudOwner + 'static>(
        &mut self,
        tx: &mut Tx,
        view: fn(&S, &mut Cx<S>) -> El,
        routine: bool,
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
        self.caption_suppressed=false;
        self.queued_position=None;
        self.offscreen_recovery=OffscreenRecovery::default();
        self.restore_pending=Some(self.geometry.map_or(RestorePlacement::Anchor(self.placement),RestorePlacement::Saved));
        self.handle =
            Some(tx.open_shared_window(shared_hud_spec_with_geometry(view, self.native_alpha, self.geometry, routine)));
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
        self.restore_pending=None;
        self.failure = Some(reason.into());
    }

    fn note_close(&mut self) {
        // Programmatic/host teardown may precede native close-request handling.
        // Retry a throttled or failed save without consulting a closed window.
        self.flush_observed_geometry(Instant::now());
        self.handle = None;
        self.expansion = None;
        self.queued_position=None;
        self.restore_pending=None;
        self.offscreen_recovery=OffscreenRecovery::default();
        self.caption_suppressed=false;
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
const MAX_VOICE_RESULT_CHARS: usize = 240;

/// Where a HUD subtitle line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudSubtitleKind {
    /// Speech recognized by voice control (final phrase or live partial words).
    Heard,
    /// Exact disposition returned by the shell after processing a voice route.
    /// This is not a command parser guess or a physical-device acknowledgement.
    VoiceResult,
    /// Short response from the optional local-AI module.
    AiReply,
    /// Explicit local speech transcription, unverified and never a command.
    AiTranscript,
    /// Short voice coach cue with reply-style emphasis.
    Coach,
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
    bounded_line_limit(text,MAX_SUBTITLE_CHARS)
}
fn bounded_line_limit(text: &str, limit: usize) -> String {
    let sanitized:String=text.chars().map(|ch|if ch.is_control() && !ch.is_whitespace() {' '} else {ch}).collect();
    let collapsed: String = sanitized
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.chars().count() <= limit {
        return collapsed;
    }
    let mut short: String = collapsed.chars().take(limit - 1).collect();
    short.push('…');
    short
}

/// Tracks what the HUD should show as its subtitle: what voice control last heard, or a short
/// reply from the optional local-AI module (which takes precedence while fresh).
#[derive(Debug, Default)]
pub struct HudSubtitleState {
    voice_generation: Option<u64>,
    seen_phrase_seq: u64,
    heard: Option<TimedLine>,
    partial: Option<TimedLine>,
    voice_result: Option<TimedLine>,
    ai: Option<(HudSubtitleKind,TimedLine)>,
}

impl HudSubtitleState {
    fn clear_voice_lines(&mut self) {
        self.heard=None;
        self.partial=None;
        self.voice_result=None;
    }

    /// A phrase sequence belongs to one recognizer generation, not the HUD
    /// lifetime. Accept new phrases even when a later worker reuses sequence
    /// 1 before the UI observes its initial empty status.
    pub fn observe_voice(&mut self, generation: Option<u64>,
        status: Option<&dewpoint_voice::VoiceStatus>, now: Instant) {
        if self.voice_generation!=generation {
            self.voice_generation=generation;
            self.seen_phrase_seq=0;
            self.clear_voice_lines();
        }
        let Some(st) = status.filter(|_|generation.is_some()) else {
            self.clear_voice_lines();
            return;
        };
        // A backend can pause/restart capture within one owned generation.
        // Advance the watermark without displaying unseen muted/off text,
        // and prevent its cached last phrase from reappearing on unmute.
        if st.state != dewpoint_voice::VoiceState::Listening {
            if st.state == dewpoint_voice::VoiceState::Muted { self.clear_coach(); }
            self.partial = None;
            self.seen_phrase_seq=self.seen_phrase_seq.max(st.last_phrase_seq);
            if st.state!=dewpoint_voice::VoiceState::Muted {
                self.clear_voice_lines();
            }
            return;
        }
        if st.last_phrase_seq < self.seen_phrase_seq {
            // Same generation with an older sequence is not a new owner.
            // Ignore it rather than lowering the watermark and replaying text.
            return;
        }
        if st.last_phrase_seq > self.seen_phrase_seq {
            // Never allow a coach line to cover a newly recognized phrase.
            self.clear_coach();
            self.seen_phrase_seq = st.last_phrase_seq;
            self.partial=None;
            self.voice_result=None;
            self.heard=st.last_phrase.as_deref().map(bounded_line).filter(|t|!t.is_empty())
                .map(|text|TimedLine {text,at:now});
        }
        if let Some(text) = st.partial_phrase.as_deref().map(bounded_line).filter(|t| !t.is_empty()) {
            let started = self.partial.as_ref().is_none_or(|p| p.text != text);
            let at = if started { now } else { self.partial.as_ref().map_or(now, |p| p.at) };
            if started {self.voice_result=None;}
            self.clear_coach();
            self.partial = Some(TimedLine { text, at });
        } else {
            self.partial = None;
        }
    }

    /// Show one exact shell disposition, only for the currently observed
    /// owned generation. Never infer success from a recognizer phrase.
    pub fn set_voice_result(&mut self,generation:u64,text:&str,now:Instant) {
        if self.voice_generation!=Some(generation) {return;}
        let text=bounded_line_limit(text,MAX_VOICE_RESULT_CHARS);
        if !text.is_empty() { self.clear_coach(); }
        self.voice_result=(!text.is_empty()).then_some(TimedLine{text,at:now});
    }

    /// Hook for explicit local AI responses: display-only text, not a proposal action.
    pub fn set_ai_reply(&mut self,text:impl AsRef<str>,now:Instant) {
        self.set_ai_caption(HudSubtitleKind::AiReply,text.as_ref(),now);
    }
    /// User-selected WAV or deliberate recording transcription, explicitly
    /// distinguished from voice-control heard phrases and assistant responses.
    pub fn set_ai_transcript(&mut self,text:impl AsRef<str>,now:Instant) {
        self.set_ai_caption(HudSubtitleKind::AiTranscript,text.as_ref(),now);
    }
    /// Display-only voice coach cue with reply-style emphasis.
    pub fn set_coach(&mut self,text:String,now:Instant) {
        // Lower priority than every user transcript, route result or AI reply.
        if self.current(now).is_some_and(|line| line.kind != HudSubtitleKind::Coach) { return; }
        self.set_ai_caption(HudSubtitleKind::Coach,text.as_str(),now);
    }
    /// Withdraw only coach content, never the user's transcript or AI reply.
    pub fn clear_coach(&mut self) -> bool {
        if self.ai.as_ref().is_some_and(|(kind,_)| *kind == HudSubtitleKind::Coach) {
            self.ai = None;
            true
        } else { false }
    }
    fn set_ai_caption(&mut self,kind:HudSubtitleKind,text:&str,now:Instant) {
        let text=bounded_line(text);
        self.ai=(!text.is_empty()).then_some((kind,TimedLine{text,at:now}));
    }

    /// Clears any local-AI or coach caption immediately (normal voice subtitle
    /// can remain visible if it is still fresh).
    pub fn clear_ai_reply(&mut self) { self.ai=None; }

    /// Current subtitle line, or None when nothing is fresh.
    pub fn current(&self, now: Instant) -> Option<HudSubtitle> {
        let fresh=|line:&TimedLine|now.checked_duration_since(line.at).is_some_and(|age|age<HUD_SUBTITLE_HOLD);
        let ai = self.ai.as_ref().filter(|(_,line)|fresh(line));
        if let Some((kind,line))=ai.filter(|(kind,_)|*kind != HudSubtitleKind::Coach) {
            return Some(HudSubtitle {kind:*kind,text:line.text.clone(),partial:false});
        }
        if let Some(partial) = self.partial.as_ref().filter(|l| fresh(l)) {
            return Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: partial.text.clone(), partial: true });
        }
        if let Some(result)=self.voice_result.as_ref().filter(|l|fresh(l)) {
            return Some(HudSubtitle {kind:HudSubtitleKind::VoiceResult,text:result.text.clone(),partial:false});
        }
        if let Some(heard) = self.heard.as_ref().filter(|l| fresh(l)) {
            return Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: heard.text.clone(), partial: false });
        }
        ai.map(|(kind,line)| HudSubtitle {kind:*kind,text:line.text.clone(),partial:false})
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
    shared_hud_spec_with_geometry(view, native_alpha, None, false)
}
fn shared_hud_spec_with_geometry<S: HudOwner + 'static>(
    view: fn(&S, &mut Cx<S>) -> El, native_alpha: bool, geometry:Option<HudGeometry>, routine:bool,
) -> SharedWindowSpec<S> {
    let mut options=hud_window_options_with_alpha(native_alpha);
    if routine {
        options = options.windows(|win| win.no_activate(true));
    }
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
        // User Escape must take the same close-request path as the window
        // close button. Programmatic close_window bypasses geometry capture.
        tx.request_user_close();
        true
    } else {
        false
    }
}

/// The app may use App::keep_running plus an explicit primary-window CloseResponse
/// policy. Never hide the only accessible window when native tray startup failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
pub enum PrimaryClosePolicy {
    RetainAndHide,
    GracefulQuit,
}
#[cfg(test)]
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
    Page(usize),
    GracefulQuit,
    HostVisibility(bool),
}

/// Pure construction only. Caller must separately create and own the actual
/// Tray. For this preview, use a distinct id so it cannot collide with Dewpoint.
#[cfg(feature = "native-tray")]
pub fn tray_spec(icon: TrayIcon) -> TraySpec {
    TraySpec::new("dewpoint-rune-preview", "Dewpoint", icon)
        .tooltip("Dewpoint")
        .menu(vec![
            TrayItem::action("open", "Open Dewpoint"),
            TrayItem::action("hud", "Toggle HUD"),
            TrayItem::action("history", "Session history"),
            TrayItem::action("settings", "Settings and device health"),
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
        TrayEvent::Menu(id) if id == "settings" => Some(TrayIntent::Page(6)),
        TrayEvent::Menu(id) if id == "history" => Some(TrayIntent::Page(4)),
        TrayEvent::Menu(id) if id == "hud" => Some(TrayIntent::ToggleHud),
        TrayEvent::Menu(id) if id == "quit" => Some(TrayIntent::GracefulQuit),
        TrayEvent::HostChanged(shown) => Some(TrayIntent::HostVisibility(shown)),
        _ => None,
    }
}

/// Focused app shortcuts only. No global shortcut registration or system-wide
/// event hooks. A modal/editor can choose not to call this app-level reducer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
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

#[cfg(test)]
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
#[cfg(test)]
pub struct PreviewHudOwner {
    pub hud: HudLifecycle,
}
#[cfg(test)]
impl HudOwner for PreviewHudOwner {
    fn hud_lifecycle(&self) -> &HudLifecycle {
        &self.hud
    }
    fn hud_lifecycle_mut(&mut self) -> &mut HudLifecycle {
        &mut self.hud
    }
}
#[cfg(test)]
pub fn preview_hud_view(_: &PreviewHudOwner, cx: &mut Cx<PreviewHudOwner>) -> El {
    let (w, h) = cx.window_size();
    let layout = HudLayout::from_size(w, h);
    rune::text(format!("HUD preview · {:?} · offline", layout.tier))
}
#[cfg(test)]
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
        let opts = hud_window_options_with_alpha(true);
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
        for (name,page) in [("history",4),("settings",6)] {assert_eq!(tray_event_intent(TrayEvent::Menu(name.into())),Some(TrayIntent::Page(page)));}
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

    #[test]
    fn hud_escape_uses_the_same_user_close_hook_as_native_close() {
        let mut rt=rune::Runtime::new(PreviewHudOwner::default(),preview_hud_view,
            DEFAULT_SIZE,rune::Env::new(true,1.));
        let escape=KeyEvent {key:Key::Escape,mods:rune::Mods::NONE};
        rt.update(|owner,tx| assert!(hud_local_key(owner,&escape,tx)));
        // Inspect Rune's actual queued request. Direct programmatic close
        // skips on_close_request, losing the last observed HUD position.
        assert!(rt.take_user_close_request());
        assert!(rt.take_shell_request().is_none());
        let modified=KeyEvent {key:Key::Escape,mods:rune::Mods::SHIFT};
        rt.update(|owner,tx| assert!(!hud_local_key(owner,&modified,tx)));
        assert!(!rt.take_user_close_request());
        assert!(rt.take_shell_request().is_none());
    }

    pub(super) fn voice_status(state: dewpoint_voice::VoiceState, phrase: Option<&str>, seq: u64, partial: Option<&str>) -> dewpoint_voice::VoiceStatus {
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

    // Opaque generation IDs from the service owner; the standalone native DWM witness does not own a service.
    fn voice_generations() -> (u64,u64) { (1,3) }

    #[test]
    fn subtitle_shows_heard_partial_and_ai_reply_then_expires() {
        use dewpoint_voice::VoiceState;
        let t0 = Instant::now();
        let generation=Some(voice_generations().0);
        let mut sub = HudSubtitleState::default();
        assert_eq!(sub.current(t0), None, "nothing heard yet");
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Listening, None, 0, None)), t0);
        assert_eq!(sub.current(t0), None);

        // Live partial words appear while the user is still speaking.
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Listening, None, 0, Some("dewpoint move the hud"))), t0);
        assert_eq!(
            sub.current(t0 + Duration::from_millis(200)),
            Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: "dewpoint move the hud".into(), partial: true })
        );
        // The finalized phrase replaces the partial, even when the words are identical.
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Listening, Some("Dewpoint, move the HUD 2 pixels to the left"), 1, None)), t0 + Duration::from_millis(500));
        assert_eq!(
            sub.current(t0 + Duration::from_millis(600)),
            Some(HudSubtitle { kind: HudSubtitleKind::Heard, text: "Dewpoint, move the HUD 2 pixels to the left".into(), partial: false })
        );
        // A repeated phrase is noticed through the phrase sequence number and restarts the timer.
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Listening, Some("Dewpoint, move the HUD 2 pixels to the left"), 2, None)), t0 + Duration::from_secs(2));
        assert_eq!(sub.current(t0 + Duration::from_secs(5)).map(|s| s.text), Some("Dewpoint, move the HUD 2 pixels to the left".into()));

        // Heard subtitle clears about four seconds after the last voice activity.
        assert_eq!(sub.current(t0 + Duration::from_secs(2) + HUD_SUBTITLE_HOLD), None);

        // An AI reply replaces the heard subtitle while it is fresh.
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Listening, Some("Dewpoint move hud left 2"), 3, None)), t0 + Duration::from_secs(6));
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
        let (first,second)=voice_generations();
        let generation=Some(first);
        let mut sub = HudSubtitleState::default();
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Listening, Some("Dewpoint boost"), 4, None)), t0);
        assert!(sub.current(t0).is_some());
        // Muting clears live partial words but keeps an already heard phrase until it expires.
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Listening, None, 4, Some("stop"))), t0 + Duration::from_millis(100));
        assert!(sub.current(t0 + Duration::from_millis(150)).is_some_and(|s| s.partial));
        sub.observe_voice(generation,Some(&voice_status(VoiceState::Muted, None, 4, None)), t0 + Duration::from_millis(200));
        assert_eq!(sub.current(t0 + Duration::from_millis(250)).map(|s| (s.text, s.partial)), Some(("Dewpoint boost".into(), false)));
        // A restarted recognizer (sequence reset) never replays the previous phrase.
        let mut restarted = HudSubtitleState::default();
        restarted.observe_voice(generation,Some(&voice_status(VoiceState::Listening, Some("old phrase"), 9, None)), t0);
        restarted.observe_voice(Some(second),Some(&voice_status(VoiceState::Listening, None, 0, None)), t0 + Duration::from_millis(100));
        assert!(restarted.current(t0 + Duration::from_millis(100)).is_none());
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
    fn voice_generation_reuse_and_exact_route_result_do_not_replay_or_fake_execution() {
        use dewpoint_voice::VoiceState;
        let t=Instant::now();
        let (first,second)=voice_generations();
        let mut sub=HudSubtitleState::default();
        sub.observe_voice(Some(first),Some(&voice_status(VoiceState::Listening,Some("old phrase"),1,None)),t);
        sub.set_voice_result(first,"Opened Control Deck.",t);
        assert_eq!(sub.current(t).unwrap().kind,HudSubtitleKind::VoiceResult);
        // The first snapshot from a new worker may already contain its first
        // phrase at sequence 1; no intermediate empty status is guaranteed.
        let reused=voice_status(VoiceState::Listening,Some("new phrase"),1,None);
        let now=t+Duration::from_millis(100);
        sub.observe_voice(Some(second),Some(&reused),now);
        assert_eq!(sub.current(now),Some(HudSubtitle {kind:HudSubtitleKind::Heard,text:"new phrase".into(),partial:false}));
        sub.set_voice_result(first,"Old result must not return.",now);
        assert_eq!(sub.current(now).unwrap().kind,HudSubtitleKind::Heard);
        let reviewed="Voice recognized: Start session. Not executed; use the control in Control Deck to confirm manually.";
        sub.set_voice_result(second,reviewed,now);
        assert_eq!(sub.current(now),Some(HudSubtitle {kind:HudSubtitleKind::VoiceResult,text:reviewed.into(),partial:false}));
        // Repeated and out-of-order snapshots in this generation never
        // regress the phrase watermark or clear a fresh, actual disposition.
        let next=now+Duration::from_millis(100);
        sub.observe_voice(Some(second),Some(&reused),next);
        sub.observe_voice(Some(second),Some(&voice_status(VoiceState::Listening,Some("obsolete"),0,None)),next);
        assert_eq!(sub.current(next).unwrap().text,reviewed);
        sub.observe_voice(Some(second),Some(&voice_status(VoiceState::Listening,Some("new phrase"),1,Some("new words"))),next);
        assert_eq!(sub.current(next),Some(HudSubtitle {kind:HudSubtitleKind::Heard,text:"new words".into(),partial:true}));
        // Error/off clears all recognition captions immediately. A separate
        // explicit local AI response is not tied to the Windows voice owner.
        sub.set_ai_reply("AI is separate.",next);
        sub.observe_voice(Some(second),Some(&voice_status(VoiceState::Error,None,1,None)),next);
        assert_eq!(sub.current(next).unwrap().kind,HudSubtitleKind::AiReply);
        sub.clear_ai_reply();
        assert!(sub.current(next).is_none());
        sub.observe_voice(Some(second),Some(&reused),next);
        assert!(sub.current(next).is_none(),"do not replay retained phrase after backend resumes");
        sub.observe_voice(None,Some(&reused),next);
        assert!(sub.current(next).is_none(),"no owned generation, no recognized caption");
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

#[cfg(test)]
mod hud_geometry_observation_tests {
    use super::*;
    fn frame(pos:(i32,i32),extent:[i32;2],scale:f64)->HudFrame {
        HudFrame { work:[-1920,0,0,1080],pos,extent,scale }
    }
    fn expansion(base:HudGeometry,reserved:f32,anchor:GrowthAnchor)->HudExpansion {
        HudExpansion {base,reserved,anchor,requested_at:Instant::now(),acknowledged:false}
    }
    #[test]
    fn queued_growth_does_not_reinterpret_stale_size_then_tracks_drag_and_manual_resize() {
        let initial=frame((-1700,100),[470,88],1.);
        let base=initial.without_caption(0.,GrowthAnchor::Top).unwrap();
        let mut grown=expansion(base,75.,GrowthAnchor::Top);
        assert_eq!(grown.observe(initial),ExpansionObservation::Waiting);
        assert_eq!(grown.base,base);
        let grown_frame=frame((-1700,100),[470,163],1.);
        assert_eq!(grown.observe(grown_frame),ExpansionObservation::Base(base));
        assert!(grown.acknowledged);
        let manual=frame((-1600,165),[520,180],1.);
        let updated=HudGeometry {pos:(-1600,165),logical_size:(520,105)};
        assert_eq!(grown.observe(manual),ExpansionObservation::Base(updated));
        assert_eq!(grown.base.size(),(520.,105.));
        let user_shrunk=frame((-1500,220),[520,95],1.);
        assert_eq!(grown.observe(user_shrunk),ExpansionObservation::UserCollapsed(
            HudGeometry {pos:(-1500,220),logical_size:(520,95)}));
    }
    #[test]
    fn bottom_growth_uses_actual_dpi_to_keep_base_position_after_drag() {
        let initial=frame((-1800,850),[588,110],1.25);
        let base=initial.without_caption(0.,GrowthAnchor::Top).unwrap();
        assert_eq!(base.logical_size,(470,88));
        assert_eq!(GrowthAnchor::choose(initial,base,125.),GrowthAnchor::Bottom);
        let mut grown=expansion(base,75.,GrowthAnchor::Bottom);
        assert_eq!(grown.observe(frame((-1800,756),[588,204],1.25)),ExpansionObservation::Base(base));
        let moved=HudGeometry {pos:(-1700,794),logical_size:(470,88)};
        assert_eq!(grown.observe(frame((-1700,700),[588,204],1.25)),ExpansionObservation::Base(moved));
        assert_eq!(grown.base,moved);
    }
    #[test]
    fn missing_monitor_uses_actual_work_area_and_limits_caption_without_guessing() {
        let saved=HudGeometry {pos:(-1700,850),logical_size:(470,88)};
        let current=HudFrame {work:[0,0,800,600],pos:(0,500),extent:[470,88],scale:1.};
        assert_eq!(RestorePlacement::Saved(saved).target(current),(0,512));
        let base=current.without_caption(0.,GrowthAnchor::Top).unwrap();
        assert_eq!(current.available(base,GrowthAnchor::Top),12.);
        assert_eq!(current.available(base,GrowthAnchor::Bottom),500.);
        assert_eq!(GrowthAnchor::choose(current,base,126.),GrowthAnchor::Bottom);
        let moved=RestorePlacement::Anchor(HudPlacement::at_anchor(HudPlacementAnchor::BottomRight));
        assert_eq!(moved.target(current),(330,512));
    }
    #[test]
    fn invisible_hud_recovers_once_after_monitor_change_without_fighting_drag() {
        let mut recovery=OffscreenRecovery::default();
        let on_left=frame((-1700,850),[588,110],1.25);
        assert_eq!(recovery.observe(on_left),None);
        let surviving=HudFrame {work:[0,0,1600,860],..on_left};
        assert_eq!(recovery.observe(surviving),None);
        // The monitor is now observed twice at the same physical geometry.
        assert_eq!(recovery.observe(surviving),Some((0,750)));
        assert_eq!(recovery.observe(surviving),None);
        // A subsequent user drag with a sliver visible must not be snapped.
        let visible=surviving.with_position((-570,100));
        assert_eq!(recovery.observe(visible),None);
        assert_eq!(recovery.observe(visible),None);
        // Coordinate extremes don't wrap and a changing observation doesn't snap.
        assert_eq!(recovery.observe(surviving.with_position((i32::MAX,100))),None);
        let moved=surviving.with_position((-1800,100));
        assert_eq!(recovery.observe(moved),None);
        assert_eq!(recovery.observe(moved),Some((0,100)));
    }
    #[test]
    fn partial_caption_does_not_resize_down_except_when_monitor_capacity_requires_it() {
        let initial=frame((-1800,850),[588,110],1.25);
        let base=initial.without_caption(0.,GrowthAnchor::Top).unwrap();
        let anchor=GrowthAnchor::choose(initial,base,125.);
        assert_eq!(anchor,GrowthAnchor::Bottom);
        let capacity=initial.available(base,anchor);
        assert_eq!(caption_reserve(44.,Some(80.),true,capacity),80.);
        assert_eq!(caption_reserve(98.,Some(80.),true,capacity),98.);
        assert_eq!(caption_reserve(44.,Some(98.),false,capacity),44.);
        // Moving between monitors or a new taskbar may shrink actual capacity.
        assert_eq!(caption_reserve(44.,Some(98.),true,52.),52.);
        assert_eq!(caption_reserve(44.,Some(98.),true,-1.),0.);
    }
    #[test]
    fn forced_close_flushes_throttled_observed_geometry_without_real_store() {
        let now=Instant::now();
        let mut life=HudLifecycle::default();
        let root=std::env::temp_dir().join(format!("dewpoint-hud-geometry-fixture-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&root).unwrap();
        let file=root.join("isolated-hud-geometry.json");
        life.configure_geometry_file(file.clone());
        let first=HudGeometry {pos:(10,20),logical_size:(470,88)};
        let moved=HudGeometry {pos:(30,40),logical_size:(470,88)};
        life.persist_geometry(first,now,false);
        life.persist_geometry(moved,now+Duration::from_millis(10),false);
        assert!(life.geometry_dirty);
        assert_eq!(HudGeometry::decode(&std::fs::read_to_string(&file).unwrap()),Some(first));
        // Escape/native close can happen while the freshly moved native
        // frame is still settling. In that case no new position is safe to
        // infer, but the last observed position already existed and is dirty.
        life.phase=HudPhase::Ready;
        life.geometry_settle_until=Some(now+HUD_PLACEMENT_SETTLE);
        assert!(!life.remember_geometry(now+Duration::from_millis(20),false));
        assert!(life.geometry_dirty);
        assert_eq!(HudGeometry::decode(&std::fs::read_to_string(&file).unwrap()),Some(first));
        assert!(!life.remember_geometry(now+Duration::from_millis(20),true));
        assert!(!life.geometry_dirty);
        assert_eq!(HudGeometry::decode(&std::fs::read_to_string(&file).unwrap()),Some(moved));
        // An app/host teardown which never delivers a user-close request
        // must still flush the validated observation without a native handle.
        let last=HudGeometry {pos:(50,60),logical_size:(500,88)};
        life.persist_geometry(last,now+Duration::from_millis(30),false);
        assert!(life.geometry_dirty);
        life.note_close();
        assert_eq!(life.phase(),HudPhase::Closed);
        assert!(!life.geometry_dirty);
        assert_eq!(HudGeometry::decode(&std::fs::read_to_string(&file).unwrap()),Some(last));
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn explicit_local_transcript_replaces_reply_and_clears_or_expires_without_replay() {
        let t=Instant::now();
        let mut state=HudSubtitleState::default();
        state.set_ai_reply("Old response",t);
        state.set_ai_transcript("  Dewpoint, start   session. ",t+Duration::from_millis(1));
        let now=t+Duration::from_millis(1);
        assert_eq!(state.current(now),Some(HudSubtitle{
            kind:HudSubtitleKind::AiTranscript,text:"Dewpoint, start session.".into(),partial:false,
        }));
        assert!(state.current(t).is_none(),"future local transcript must not be shown");
        assert!(state.current(now+HUD_SUBTITLE_HOLD).is_none());
        state.clear_ai_reply();
        assert!(state.current(now).is_none(),"old response must not reappear");
        state.set_ai_transcript("selected WAV",now);
        state.set_ai_reply("New reply",now);
        assert_eq!(state.current(now).unwrap().kind,HudSubtitleKind::AiReply);
        state.clear_ai_reply();
        assert!(state.current(now).is_none());
    }

    #[test]
    fn coach_caption_shares_reply_slot_bounds_expiry_and_clear() {
        let t=Instant::now();
        let mut state=HudSubtitleState::default();
        state.set_ai_reply("Old response",t);
        state.set_coach("Suppressed".into(),t+Duration::from_millis(1));
        assert_eq!(state.current(t+Duration::from_millis(1)).unwrap().kind,HudSubtitleKind::AiReply);
        state.clear_ai_reply();
        state.set_coach("  Breathe slowly\nand sip evenly. ".to_string(),t+Duration::from_millis(1));
        let now=t+Duration::from_millis(1);
        assert_eq!(state.current(now),Some(HudSubtitle{
            kind:HudSubtitleKind::Coach,text:"Breathe slowly and sip evenly.".into(),partial:false,
        }));
        assert!(state.current(t).is_none(),"future coach cue must not be shown");
        assert!(state.current(now+HUD_SUBTITLE_HOLD).is_none());
        state.clear_ai_reply();
        assert!(state.current(now).is_none(),"old response must not reappear");
        state.set_coach("  ".to_string(),now);
        assert!(state.current(now).is_none());
        state.set_coach("word ".repeat(60),now);
        let line=state.current(now).unwrap();
        assert_eq!(line.kind,HudSubtitleKind::Coach);
        assert!(line.text.chars().count()<=MAX_SUBTITLE_CHARS);
        assert!(!line.text.contains('\n') && line.text.ends_with('…'));
        state.set_ai_reply("New reply",now);
        assert_eq!(state.current(now).unwrap().kind,HudSubtitleKind::AiReply);
    }

    #[test]
    fn coach_does_not_hide_or_replay_over_live_voice_captions() {
        use dewpoint_voice::VoiceState;
        let t=Instant::now();
        let mut state=HudSubtitleState::default();
        state.observe_voice(Some(7),Some(&super::tests::voice_status(VoiceState::Listening,None,0,None)),t);
        state.set_coach("Warm-up update".into(),t);
        assert_eq!(state.current(t).unwrap().kind,HudSubtitleKind::Coach);
        let t1=t+Duration::from_millis(1);
        state.observe_voice(Some(7),Some(&super::tests::voice_status(VoiceState::Listening,None,0,Some("Puffco open settings"))),t1);
        assert_eq!(state.current(t1).unwrap().kind,HudSubtitleKind::Heard);
        state.set_coach("No overlap".into(),t1);
        assert_eq!(state.current(t1).unwrap().text,"Puffco open settings");
        let t2=t1+Duration::from_millis(1);
        state.observe_voice(Some(7),Some(&super::tests::voice_status(VoiceState::Listening,Some("Puffco open settings"),1,None)),t2);
        state.set_voice_result(7,"Opened settings",t2);
        state.set_coach("No overlap".into(),t2);
        assert_eq!(state.current(t2).unwrap().kind,HudSubtitleKind::VoiceResult);
        assert!(state.current(t2+HUD_SUBTITLE_HOLD).is_none(),"old coach must not replay");
        state.set_coach("New update".into(),t2+HUD_SUBTITLE_HOLD);
        assert!(state.clear_coach());
        assert!(!state.clear_coach());
        assert!(state.current(t2+HUD_SUBTITLE_HOLD).is_none());
    }

    #[test]
    fn all_nine_monitor_anchors_are_exact_and_preferences_roundtrip() {
        let work=[-1600,20,0,920];
        let window=[400,100];
        let expected=[(-1600,20),(-1000,20),(-400,20),(-1600,420),(-1000,420),
            (-400,420),(-1600,820),(-1000,820),(-400,820)];
        for (anchor,pos) in HudPlacementAnchor::ALL.into_iter().zip(expected) {
            let placement=HudPlacement::at_anchor(anchor);
            assert_eq!(anchored_hud_position(work,window,1.,placement),pos);
            assert_eq!(HudPlacementAnchor::from_id(anchor.id()),Some(anchor));
            let mut prefs=dewpoint_voice::VoicePrefs::default();
            placement.write_prefs(&mut prefs);
            assert_eq!(HudPlacement::from_prefs(&prefs),placement);
        }
    }
    #[test]
    fn rapid_pixel_nudges_accumulate_without_native_echo_then_reset_on_monitor_change() {
        let old=frame((-1400,120),[470,88],1.);
        let first=QueuedPosition::new(old,(-1399,120));
        let origin=first.origin(old,true);
        assert_eq!(origin,(-1399,120));
        let (next,delta)=nudge_hud_position(old.work,old.extent,origin,1,-5);
        assert_eq!(next,(-1398,115));
        assert_eq!(delta,(1,-5));
        assert_eq!(first.origin(old,false),old.pos);
        let other=HudFrame{work:[0,0,1920,1080],pos:(100,100),..old};
        assert_eq!(first.origin(other,true),other.pos);
    }
    #[test]
    fn absolute_base_move_converts_bottom_caption_at_fractional_dpi_and_clamps() {
        let native=frame((-1800,700),[588,204],1.25);
        let wanted=(-1700,794);
        let target=absolute_frame_target(native,75.,GrowthAnchor::Bottom,wanted);
        assert_eq!(target,(-1700,700));
        let base=native.with_position(target).without_caption(75.,GrowthAnchor::Bottom).unwrap();
        assert_eq!(base.pos,wanted);
        let clamped=absolute_frame_target(native,75.,GrowthAnchor::Bottom,(-2000,0));
        assert_eq!(clamped,(-1920,0));
        let base=native.with_position(clamped).without_caption(75.,GrowthAnchor::Bottom).unwrap();
        assert_eq!(base.pos,(-1920,94));
        let placement=exact_offset(native,base,75.,HudPlacementAnchor::TopLeft);
        assert_eq!(placement.offset,[0,94]);
    }

}
