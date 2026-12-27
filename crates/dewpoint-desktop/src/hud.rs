#![allow(dead_code)]
//! HUD mode: a frameless, transparent, always-on-top glass overlay that reflows as it is resized.
//!
//! Entry point: [\`show\`]. Layout tiers are picked every frame from the window size:
//! - Full:    w >= 520 and h >= 150  (header, big temp + setpoint, progress/idle line, live score, controls)
//! - Compact: w >= 390 and h >= 120  (single row: dot, temp, setpoint, time/state, score, battery, round buttons)
//! - Tiny:    w >= 300 and h >= 104  (dot, temp, time/state, grade chip, round primary button)
//! - Micro:   anything smaller        (dot + temp only; below the enforced minimum)
//! Height based drops: live-score metric bars only at h >= 200, tiny sublabel only at h >= 118.

use std::sync::Arc;
use std::time::Duration;
#[cfg(windows)]
static HUD_PLACE: std::sync::Mutex<Option<HudPosition>> = std::sync::Mutex::new(None);

pub fn request_position(pos: HudPosition) {
    #[cfg(windows)]
    {
        if let Ok(mut g) = HUD_PLACE.lock() { *g = Some(pos); }
    }
    #[cfg(not(windows))]
    {
        let _ = pos;
    }
}

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Galley, Id, Painter, Pos2, Rect, ResizeDirection, Sense, Stroke,
    StrokeKind, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
};
use egui_phosphor::{fill as pf, regular as pr};

use dewpoint_core::engine::Op;
use dewpoint_voice::HudPosition;

use crate::app::DabApp;
use crate::theme::{
    alpha, grade_color, icon_fill, inter_med, inter_semi, mix, mono, mono_bold, state_color, temp_color, secondary, hud_fill, hud_border,
    DIM, GOLD, GREEN, INK, primary, primary_hi, MUTED, PINK, RED, TEXT, iris, iris_hi,
};
use crate::widgets::fmt_secs;

// ------------------------------------------------------------------ layout constants

pub const MIN_WIDTH: f32 = 300.0;
pub const MIN_HEIGHT: f32 = 72.0;
pub const DEFAULT_WIDTH: f32 = 470.0;
pub const DEFAULT_HEIGHT: f32 = 88.0;
/// Full tier needs at least this width and height.
pub const FULL_MIN_WIDTH: f32 = 480.0;
pub const FULL_MIN_HEIGHT: f32 = 142.0;
/// Compact tier needs at least this width and height; otherwise Tiny (while above the minimum).
pub const COMPACT_MIN_WIDTH: f32 = 390.0;
pub const COMPACT_MIN_HEIGHT: f32 = 84.0;
/// Quick -10F/+10F chips only appear in Full at or above this width.
pub const CHIPS_MIN_WIDTH: f32 = 620.0;
/// Compact shows the battery capsule from this width on (when it also fits).
pub const COMPACT_BATTERY_MIN_WIDTH: f32 = 430.0;
/// Full shows the five live-score metric bars only at or above this height.
pub const SCORE_BARS_MIN_HEIGHT: f32 = 200.0;
/// Tiny drops its secondary text line below this height (ultra row).
pub const SUBLABEL_MIN_HEIGHT: f32 = 106.0;

const CARD_MARGIN: f32 = 6.0;
const CARD_RADIUS: u8 = 22;
const BARS_WIDTH: f32 = 104.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tier {
    Full,
    Compact,
    Tiny,
    Micro,
}

/// Pick the layout tier for a HUD window of the given logical size.
pub fn tier_for(width: f32, height: f32) -> Tier {
    if width < MIN_WIDTH || height < MIN_HEIGHT {
        Tier::Micro
    } else if width >= FULL_MIN_WIDTH && height >= FULL_MIN_HEIGHT {
        Tier::Full
    } else if width >= COMPACT_MIN_WIDTH && height >= COMPACT_MIN_HEIGHT {
        Tier::Compact
    } else {
        Tier::Tiny
    }
}

// ------------------------------------------------------------------ public entry point

/// Draw the HUD viewport for this frame. Call every frame from the main window UI; does nothing
/// while \`app.hud_open\` is false.
pub fn show(app: &mut DabApp, ctx: &egui::Context) {
    if !app.hud_open {
        return;
    }
    // Immediate viewports are rendered inside the parent pass, so the parent has to keep ticking too.
    if app_animating(app) {
        ctx.request_repaint_after(Duration::from_millis(100));
    }
    ctx.show_viewport_immediate(ViewportId::from_hash_of("dewpoint_hud"), hud_builder(), |ui, _class| {
        hud_ui(app, ui);
    });
}

fn app_animating(app: &DabApp) -> bool {
    let s = &app.snap;
    s.live.heating || s.live.state.is_heating() || s.session.active || s.curve_run.is_some() || s.lantern.active
}

fn hud_builder() -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title("Dewpoint HUD")
        .with_app_id("dewpoint-hud")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_resizable(true)
        .with_taskbar(false)
        .with_min_inner_size([MIN_WIDTH, MIN_HEIGHT])
        .with_inner_size([DEFAULT_WIDTH, DEFAULT_HEIGHT])
}

fn hud_ui(app: &mut DabApp, ui: &mut Ui) {
    if crate::theme::activate(ui.ctx(), &app.snap.settings.theme) {
        ui.set_style(ui.ctx().global_style());
    }
    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
        // Keep the root surface transparent: the glass card inside draw() is the only painted surface.
        ui.style_mut().visuals.panel_fill = Color32::TRANSPARENT;
        let full = ui.max_rect();
        draw(app, ui, full);
    });
}

/// Paint the whole HUD for a window occupying `full`, picking the tier and dropping data to fit.
fn draw(app: &mut DabApp, ui: &mut Ui, full: Rect) {
    if full.width() < 48.0 || full.height() < 36.0 {
        return;
    }
    let p = ui.painter().clone();
    let time = ui.ctx().input(|i| i.time);
    let d = HudData::collect(app);
    if d.hot {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    let card = paint_card(&p, full, app.snap.settings.hud_opacity, d.led);
    match tier_for(full.width(), full.height()) {
        Tier::Full => full_tier(app, ui, &p, card, &d, time, full),
        Tier::Compact => compact_tier(app, ui, &p, card, &d, time, full),
        Tier::Tiny => tiny_tier(app, ui, &p, card, &d, time, full),
        Tier::Micro => micro_tier(ui, &p, card, &d, time),
    }
    resize_grips(ui, full);
}

// ------------------------------------------------------------------ data snapshot for one frame

struct ScoreView {
    total: f64,
    grade: String,
    trend: f64,
    metrics: [f64; 5],
    draw: Option<f64>,
}

struct HudData {
    connected: bool,
    /// Active session, heating state or curve run: drives the Stop action and progress line.
    hot: bool,
    /// Raw telemetry heating flag: Boost is only accepted by the engine while this is true.
    heating: bool,
    curve: bool,
    state_label: String,
    state_text: String,
    color: Color32,
    temp_f: Option<f64>,
    temp_color: Color32,
    target_f: f64,
    remaining_s: f64,
    frac: f32,
    profile: Option<String>,
    batt_pct: f64,
    charging: bool,
    score: Option<ScoreView>,
    /// Live LED colour while the lantern is on; tints the card edge and the header dot.
    led: Option<Color32>,
}

impl HudData {
    fn collect(app: &DabApp) -> Self {
        let snap = &app.snap;
        let live = &snap.live;
        let connected = app.connected();
        let state = live.state;
        let curve = snap.curve_run.is_some();
        let hot = live.heating || state.is_heating() || snap.session.active || curve;
        let color = if connected { state_color(state, live.heating) } else { DIM };
        let state_text = if connected { state.label().to_string() } else { "Offline".to_string() };
        let state_label = state_text.to_uppercase();
        // Raw temperature display is independent of all hot/heating actions.
        let temp_f = app.display_temperature_f();
        let temp_color = match (temp_f, connected && hot) {
            (Some(t), true) => temp_color(((t.clamp(400.0, 644.0) - 400.0) / 244.0) as f32),
            (Some(_), false) => TEXT,
            (None, _) => alpha(MUTED, 0.75),
        };
        let profile = snap.active_slot.and_then(|s| snap.profiles.get(s as usize));
        let target_f = if live.target_f > 1.0 {
            live.target_f
        } else {
            profile.map(|p| p.temp_f).unwrap_or(0.0)
        };

        let (remaining_s, frac) = if let Some(r) = &snap.curve_run {
            let dur = r.duration_s.max(1.0);
            (r.remaining_s.max(0.0), (r.elapsed_s / dur).clamp(0.0, 1.0) as f32)
        } else if snap.session.active {
            let planned = if snap.session.planned_s > 1.0 { snap.session.planned_s } else { live.total_s.max(1.0) };
            let elapsed = if snap.session.elapsed_s > 0.0 { snap.session.elapsed_s } else { live.elapsed_s };
            let rem = if snap.session.remaining_s > 0.0 { snap.session.remaining_s } else { (planned - elapsed).max(0.0) };
            (rem, (elapsed / planned).clamp(0.0, 1.0) as f32)
        } else {
            let dur = live.total_s.max(1.0);
            (live.remaining_s.max(0.0), (live.elapsed_s / dur).clamp(0.0, 1.0) as f32)
        };

        let score = if snap.session.active && snap.settings.live_scoring {
            snap.live_score.as_ref().map(|ls| ScoreView {
                total: ls.total,
                grade: ls.grade.clone(),
                trend: ls.trend,
                metrics: [ls.stability, ls.precision, ls.extraction, ls.completion, ls.smoothness],
                draw: ls.draw_estimate.map(|d| d.consistency_pct),
            })
        } else {
            None
        };

        let led = if connected && snap.lantern.active {
            let rgb = snap.lantern.frame_rgb.unwrap_or(snap.led.color);
            Some(Color32::from_rgb(rgb.r, rgb.g, rgb.b))
        } else {
            None
        };

        HudData {
            connected,
            hot,
            heating: live.heating,
            curve,
            state_label,
            state_text,
            color,
            temp_f,
            temp_color,
            target_f,
            remaining_s,
            frac,
            profile: profile.map(|p| p.name.clone()),
            batt_pct: live.battery_pct,
            charging: live.charging(),
            score,
            led,
        }
    }

    /// Header dot: LED colour while the lantern is on, otherwise the session state colour.
    fn dot_color(&self) -> Color32 {
        if !self.connected {
            DIM
        } else {
            self.led.unwrap_or(self.color)
        }
    }

    /// Dot pulses while hot or while the lantern is on.
    fn dot_pulse(&self) -> bool {
        self.connected && (self.hot || self.led.is_some())
    }

    fn can_start(&self) -> bool {
        self.connected && !self.hot && !self.curve
    }

    fn can_boost(&self) -> bool {
        self.connected && self.heating
    }

    fn can_tune(&self) -> bool {
        self.connected && self.heating
    }
}

#[derive(Clone, Copy)]
enum Action {
    Start,
    Stop,
    StopCurve,
    Boost,
    Temp(f64),
}

fn primary_action(d: &HudData) -> Action {
    if d.curve {
        Action::StopCurve
    } else if d.hot {
        Action::Stop
    } else {
        Action::Start
    }
}

fn run_action(app: &DabApp, act: Action) {
    let op = match act {
        Action::Start => Op::Start { slot: app.snap.active_slot },
        Action::Stop => Op::Stop,
        Action::StopCurve => Op::StopCurve,
        Action::Boost => Op::Boost,
        Action::Temp(delta_f) => Op::AddTemp { delta_f },
    };
    app.cmd(op);
}

fn boost_tip(d: &HudData) -> &'static str {
    if d.can_boost() {
        "Boost temperature and time for this session"
    } else if !d.connected {
        "Connect a device first"
    } else {
        "Boost is available while a session is heating"
    }
}

// ------------------------------------------------------------------ painting primitives

fn white(a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn draw_pill(p: &Painter, rect: Rect, fill: Color32, border: Color32) {
    let r = CornerRadius::same((rect.height() * 0.5).round().clamp(2.0, 255.0) as u8);
    p.rect_filled(rect, r, fill);
    if border.a() > 0 {
        p.rect_stroke(rect.shrink(0.5), r, Stroke::new(1.0, border), StrokeKind::Inside);
    }
}

fn paint_card(p: &Painter, full: Rect, opacity: f32, accent: Option<Color32>) -> Rect {
    let op = if opacity.is_finite() { opacity.clamp(dewpoint_core::store::MIN_OPACITY, 1.0) } else { 1.0 };
    let card = full.shrink(CARD_MARGIN);
    let cr = CornerRadius::same(CARD_RADIUS);
    let fill = alpha(hud_fill(), 0.59 * op);
    let border = alpha(hud_border(), 0.19 * op);
    // Barely-there falloff so the glass floats on whatever is behind the transparent window.
    p.rect_filled(card.expand(3.0), CornerRadius::same(CARD_RADIUS + 2), Color32::from_black_alpha((10.0 * op).round() as u8));
    p.rect_filled(card.expand(1.0), CornerRadius::same(CARD_RADIUS + 1), Color32::from_black_alpha((18.0 * op).round() as u8));
    p.rect_filled(card, cr, fill);
    // Live LED tint: a faint colour wash and soft halo inside the glass, plus a tinted rim.
    let border = if let Some(col) = accent {
        p.rect_filled(card, cr, alpha(col, 0.05 * op));
        let glow_c = card.left_top() + egui::vec2(50.0, 30.0);
        let cp = p.with_clip_rect(card.intersect(p.clip_rect()));
        for i in 0..5 {
            let t = i as f32 / 4.0;
            let r = 20.0 + 30.0 * t;
            let a = 0.07 * (1.0 - t) * (1.0 - t) * op;
            cp.circle_filled(glow_c, r, alpha(col, a));
        }
        mix(border, alpha(col, 0.50 * op), 0.45)
    } else {
        border
    };
    // Faint inner gloss sitting just inside the glass rim.
    let gloss_h = (card.height() * 0.44).clamp(14.0, 72.0);
    let gloss = Rect::from_min_max(card.min + egui::vec2(1.0, 1.0), egui::pos2(card.right() - 1.0, card.top() + gloss_h));
    p.rect_filled(
        gloss,
        CornerRadius { nw: CARD_RADIUS - 1, ne: CARD_RADIUS - 1, sw: 8, se: 8 },
        white(0.045 * op),
    );
    // 1px glass edge plus a faint top highlight that suggests light catching the rounded rim.
    p.rect_stroke(card.shrink(0.5), cr, Stroke::new(1.0, border), StrokeKind::Inside);
    let inset = (card.width() * 0.09).clamp(12.0, 26.0);
    if card.width() > inset * 2.0 + 8.0 {
        let y = card.top() + 1.0;
        let hi = Rect::from_min_max(egui::pos2(card.left() + inset, y), egui::pos2(card.right() - inset, y + 1.0));
        let hi_col = if let Some(col) = accent {
            mix(white(0.10 * op), alpha(col, 0.55 * op), 0.55)
        } else {
            white(0.10 * op)
        };
        p.rect_filled(hi, CornerRadius::same(1), hi_col);
    }
    // Subtle corner grip hint at the bottom right so resizing is discoverable.
    for i in 0..3 {
        let d = 9.0 + i as f32 * 3.5;
        let a = egui::pos2(card.right() - 4.0, card.bottom() - d);
        let b = egui::pos2(card.right() - d, card.bottom() - 4.0);
        if b.x > card.left() + 10.0 && a.y > card.top() + 10.0 {
            p.line_segment([a, b], Stroke::new(1.2, white(0.18 * op.max(0.55))));
        }
    }
    card
}

/// Easy-resize edges and corners: a frameless transparent window has no OS resize border, so the
/// outer 8 px ring of the card starts a native resize drag on the HUD viewport.
fn resize_grips(ui: &Ui, full: Rect) {
    if full.width() < 60.0 || full.height() < 40.0 {
        return;
    }
    let ctx = ui.ctx();
    let e = CARD_MARGIN + 8.0;
    let c = CARD_MARGIN + 16.0;
    let (l, r, t, b) = (full.left(), full.right(), full.top(), full.bottom());
    let grips: [(Rect, ResizeDirection, CursorIcon, &str); 8] = [
        (Rect::from_min_max(Pos2::new(l, t), Pos2::new(l + c, t + c)), ResizeDirection::NorthWest, CursorIcon::ResizeNwSe, "nw"),
        (Rect::from_min_max(Pos2::new(r - c, t), Pos2::new(r, t + c)), ResizeDirection::NorthEast, CursorIcon::ResizeNeSw, "ne"),
        (Rect::from_min_max(Pos2::new(l, b - c), Pos2::new(l + c, b)), ResizeDirection::SouthWest, CursorIcon::ResizeNeSw, "sw"),
        (Rect::from_min_max(Pos2::new(r - c, b - c), Pos2::new(r, b)), ResizeDirection::SouthEast, CursorIcon::ResizeNwSe, "se"),
        (Rect::from_min_max(Pos2::new(l + c, t), Pos2::new(r - c, t + e)), ResizeDirection::North, CursorIcon::ResizeVertical, "n"),
        (Rect::from_min_max(Pos2::new(l + c, b - e), Pos2::new(r - c, b)), ResizeDirection::South, CursorIcon::ResizeVertical, "s"),
        (Rect::from_min_max(Pos2::new(l, t + c), Pos2::new(l + e, b - c)), ResizeDirection::West, CursorIcon::ResizeHorizontal, "w"),
        (Rect::from_min_max(Pos2::new(r - e, t + c), Pos2::new(r, b - c)), ResizeDirection::East, CursorIcon::ResizeHorizontal, "e"),
    ];
    for (rect, dir, cursor, name) in grips {
        let resp = ui.interact(rect, Id::unique(("dewpoint_hud", "resize", name)), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ctx.set_cursor_icon(cursor);
        }
        if resp.dragged() {
            resize_by_pointer(ui.ctx(), dir, name, &resp);
        }
    }
}

/// Resize the HUD window by following the pointer, without the blocking Win32 resize loop.
fn resize_by_pointer(ctx: &egui::Context, dir: ResizeDirection, name: &str, resp: &egui::Response) {
    const MAX_W: f32 = 1600.0;
    const MAX_H: f32 = 1000.0;
    let key = Id::unique(("dewpoint_hud", "resize_state", name));
    let delta = ctx.input(|i| i.pointer.delta());
    let cur = ctx.data(|d| d.get_temp::<(Pos2, Vec2)>(key)).or_else(|| {
        ctx.input(|i| i.viewport().outer_rect.zip(i.viewport().inner_rect).map(|(o, inn)| (o.min, inn.size())))
    });
    if let Some((mut outer, mut size)) = cur {
        let west = matches!(dir, ResizeDirection::West | ResizeDirection::NorthWest | ResizeDirection::SouthWest);
        let east = matches!(dir, ResizeDirection::East | ResizeDirection::NorthEast | ResizeDirection::SouthEast);
        let north = matches!(dir, ResizeDirection::North | ResizeDirection::NorthWest | ResizeDirection::NorthEast);
        let south = matches!(dir, ResizeDirection::South | ResizeDirection::SouthWest | ResizeDirection::SouthEast);
        let want_w = size.x + if west { -delta.x } else if east { delta.x } else { 0.0 };
        let want_h = size.y + if north { -delta.y } else if south { delta.y } else { 0.0 };
        let new_w = want_w.clamp(MIN_WIDTH, MAX_W);
        let new_h = want_h.clamp(MIN_HEIGHT, MAX_H);
        let dx = new_w - size.x;
        let dy = new_h - size.y;
        if dx != 0.0 || dy != 0.0 {
            if west {
                outer.x -= dx;
            }
            if north {
                outer.y -= dy;
            }
            size = Vec2::new(new_w, new_h);
            ctx.data_mut(|d| d.insert_temp(key, (outer, size)));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            if west || north {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(outer));
            }
        }
    }
    if resp.drag_stopped() {
        ctx.data_mut(|d| d.remove::<(Pos2, Vec2)>(key));
    }
}

#[cfg(windows)]
mod native {
    use super::{HudPosition, CARD_MARGIN, CARD_RADIUS, HUD_PLACE};
    use std::cell::Cell;

    type Bounds = [i32; 4];
    type Subclass = unsafe extern "system" fn(isize, u32, usize, isize, usize, usize) -> isize;

    #[repr(C)]
    #[derive(Default)]
    struct MonitorInfo {
        size: u32,
        monitor: Bounds,
        work: Bounds,
        flags: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowExW(parent: isize, after: isize, class: *const u16, title: *const u16) -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowRect(hwnd: isize, rect: *mut Bounds) -> i32;
        fn GetClientRect(hwnd: isize, rect: *mut Bounds) -> i32;
        fn ClientToScreen(hwnd: isize, point: *mut [i32; 2]) -> i32;
        fn ScreenToClient(hwnd: isize, point: *mut [i32; 2]) -> i32;
        fn SetWindowRgn(hwnd: isize, region: isize, redraw: i32) -> i32;
        fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
        fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
        fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    }

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(hwnd: isize, proc: Subclass, id: usize, data: usize) -> i32;
        fn RemoveWindowSubclass(hwnd: isize, proc: Subclass, id: usize) -> i32;
        fn DefSubclassProc(hwnd: isize, msg: u32, w: usize, l: isize) -> isize;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> isize;
        fn DeleteObject(object: isize) -> i32;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attr: u32, val: *const u32, size: u32) -> i32;
    }

    thread_local! {
        static HWND: Cell<isize> = const { Cell::new(0) };
        static DRAG: Cell<Bounds> = const { Cell::new([0; 4]) };
        static SHAPE: Cell<Option<(Bounds, i32)>> = const { Cell::new(None) };
    }

    unsafe extern "system" fn hit_test(hwnd: isize, msg: u32, w: usize, l: isize, id: usize, _: usize) -> isize {
        const WM_NCHITTEST: u32 = 0x84;
        const WM_NCDESTROY: u32 = 0x82;
        const HTCAPTION: isize = 2;
        if msg == WM_NCHITTEST {
            let mut point = [l as i16 as i32, (l >> 16) as i16 as i32];
            let [left, top, right, bottom] = DRAG.get();
            if ScreenToClient(hwnd, &mut point) != 0
                && (left..right).contains(&point[0]) && (top..bottom).contains(&point[1])
            {
                return HTCAPTION;
            }
        } else if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, hit_test, id);
            HWND.set(0);
            SHAPE.set(None);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }

    unsafe fn attach() -> Option<isize> {
        let mut hwnd = HWND.get();
        if hwnd != 0 {
            return Some(hwnd);
        }
        let title: Vec<u16> = "Dewpoint HUD\0".encode_utf16().collect();
        loop {
            hwnd = FindWindowExW(0, hwnd, std::ptr::null(), title.as_ptr());
            if hwnd == 0 {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == std::process::id() && SetWindowSubclass(hwnd, hit_test, 1, 0) != 0 {
                HWND.set(hwnd);
                DwmSetWindowAttribute(hwnd, 34, &0xFFFF_FFFE, 4);
                DwmSetWindowAttribute(hwnd, 33, &1, 4);
                DwmSetWindowAttribute(hwnd, 20, &1, 4);
                return Some(hwnd);
            }
        }
    }

    pub(super) fn sync(scale: f32, drag: [f32; 4]) {
        DRAG.set(drag.map(|v| (v * scale).round() as i32));
        unsafe {
            let Some(hwnd) = attach() else { return };
            let mut window = [0; 4];
            let mut client = [0; 4];
            let mut origin = [0; 2];
            if GetWindowRect(hwnd, &mut window) == 0 || GetClientRect(hwnd, &mut client) == 0
                || ClientToScreen(hwnd, &mut origin) == 0
            {
                return;
            }
            let margin = (CARD_MARGIN * scale).round() as i32;
            let diameter = (2.0 * CARD_RADIUS as f32 * scale).round() as i32;
            let x = origin[0] - window[0];
            let y = origin[1] - window[1];
            let bounds = [x + margin, y + margin, x + client[2] - margin, y + client[3] - margin];
            let [l, t, r, b] = bounds;
            if r <= l || b <= t {
                return;
            }
            if SHAPE.get() != Some((bounds, diameter)) {
                let region = CreateRoundRectRgn(l, t, r + 1, b + 1, diameter, diameter);
                if region != 0 {
                    if SetWindowRgn(hwnd, region, 1) != 0 {
                        SHAPE.set(Some((bounds, diameter)));
                    } else {
                        DeleteObject(region);
                    }
                }
            }

            let Some(pos) = HUD_PLACE.lock().ok().and_then(|mut slot| slot.take()) else { return };
            let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, ..Default::default() };
            if GetMonitorInfoW(MonitorFromWindow(hwnd, 2), &mut info) == 0 {
                return;
            }
            let [left, top, right, bottom] = info.work;
            let dx = (right - left - (r - l)).max(0);
            let dy = (bottom - top - (b - t)).max(0);
            let (px, py) = match pos {
                HudPosition::TopLeft => (0, 0),
                HudPosition::TopRight => (dx, 0),
                HudPosition::BottomLeft => (0, dy),
                HudPosition::BottomRight => (dx, dy),
                HudPosition::Center => (dx / 2, dy / 2),
            };
            const SWP_NOSIZE: u32 = 1;
            const SWP_NOZORDER: u32 = 4;
            const SWP_NOACTIVATE: u32 = 16;
            SetWindowPos(hwnd, 0, left + px - l, top + py - t, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

fn paint_dot(p: &Painter, pos: Pos2, r: f32, color: Color32, pulse_on: bool, time: f64) {
    if pulse_on {
        let phase = ((time * 2.6).sin() as f32) * 0.5 + 0.5;
        let ring_r = r + 2.5 + 3.0 * phase;
        p.circle_filled(pos, ring_r, alpha(color, 0.05 + 0.17 * (1.0 - phase)));
    }
    p.circle_filled(pos, r, color);
}

/// Register the draggable background strip. Must be called before any hover or click widget inside
/// \`rect\` so those widgets stay on top for hit testing.
fn drag_handle(ui: &Ui, rect: Rect) {
    if rect.width() < 12.0 || rect.height() < 12.0 {
        return;
    }
    #[cfg(windows)]
    {
        let safe = ui.max_rect().shrink(CARD_MARGIN + 16.0).intersect(rect);
        native::sync(ui.ctx().pixels_per_point(), [safe.left(), safe.top(), safe.right(), safe.bottom()]);
    }
    #[cfg(not(windows))]
    {
        let resp = ui.interact(rect, Id::unique(("dewpoint_hud", "drag")), Sense::drag());
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        resp.on_hover_cursor(CursorIcon::Grab);
    }
}

fn elide(p: &Painter, s: &str, font: FontId, color: Color32, max_w: f32) -> Option<Arc<Galley>> {
    if max_w <= 0.0 {
        return None;
    }
    let full = p.layout_no_wrap(s.to_string(), font.clone(), color);
    if full.size().x <= max_w {
        return Some(full);
    }
    let chars: Vec<char> = s.chars().collect();
    let mut n = chars.len();
    while n > 0 {
        n -= 1;
        let mut t: String = chars[..n].iter().collect();
        t.push_str("...");
        let g = p.layout_no_wrap(t, font.clone(), color);
        if g.size().x <= max_w {
            return Some(g);
        }
    }
    None
}

// ------------------------------------------------------------------ temperature readout

struct TempRead {
    value: Arc<Galley>,
    unit: Arc<Galley>,
    gap: f32,
    w: f32,
    h: f32,
    color: Color32,
}

impl TempRead {
    fn new(p: &Painter, d: &HudData, size: f32, unit_size: f32) -> Self {
        let (txt, color) = if let Some(temp_f) = d.temp_f {
            (format!("{:.0}", temp_f), d.temp_color)
        } else {
            ("--".to_string(), alpha(MUTED, 0.75))
        };
        let value = p.layout_no_wrap(txt, mono_bold(size), color);
        let unit = p.layout_no_wrap("°F".to_string(), inter_semi(unit_size), alpha(color, 0.72));
        let gap = (size * 0.07).max(1.5);
        let w = value.size().x + gap + unit.size().x;
        let h = value.size().y;
        TempRead { value, unit, gap, w, h, color }
    }

    fn paint(&self, p: &Painter, left: f32, cy: f32) -> Rect {
        let top = cy - self.h * 0.5;
        let vh = self.value.size().y;
        let uh = self.unit.size().y;
        // Sit the unit on the numeric baseline (mono line box has ~77% ascent, Inter ~80%).
        let baseline = top + vh * 0.775;
        let uy = baseline - uh * 0.80;
        p.galley(egui::pos2(left, top), self.value.clone(), self.color);
        p.galley(egui::pos2(left + self.value.size().x + self.gap, uy), self.unit.clone(), self.color);
        Rect::from_min_size(egui::pos2(left, top), Vec2::new(self.w, self.h))
    }
}

// ------------------------------------------------------------------ buttons

#[derive(Clone, Copy, PartialEq, Eq)]
enum PillKind {
    Primary,
    Danger,
    Violet,
    Ghost,
}

fn pill_colors(kind: PillKind, enabled: bool, hovered: bool, pressed: bool) -> (Color32, Color32, Color32) {
    if !enabled {
        return (white(0.045), white(0.09), alpha(MUTED, 0.55));
    }
    match kind {
        PillKind::Primary => {
            if pressed {
                (mix(primary(), secondary(), 0.55), alpha(primary(), 0.90), INK)
            } else if hovered {
                (mix(primary_hi(), secondary(), 0.24), alpha(primary_hi(), 0.95), INK)
            } else {
                (mix(primary(), secondary(), 0.22), alpha(primary(), 0.55), INK)
            }
        }
        PillKind::Danger => {
            if pressed {
                (alpha(RED, 0.34), alpha(RED, 0.78), Color32::WHITE)
            } else if hovered {
                (alpha(RED, 0.24), alpha(RED, 0.64), mix(RED, Color32::WHITE, 0.38))
            } else {
                (alpha(RED, 0.14), alpha(RED, 0.46), mix(RED, Color32::WHITE, 0.22))
            }
        }
        PillKind::Violet => {
            if pressed {
                (alpha(iris(), 0.30), alpha(iris(), 0.78), mix(iris_hi(), Color32::WHITE, 0.30))
            } else if hovered {
                (alpha(iris(), 0.18), alpha(iris(), 0.64), mix(iris_hi(), Color32::WHITE, 0.30))
            } else {
                (alpha(iris(), 0.08), alpha(iris(), 0.45), iris_hi())
            }
        }
        PillKind::Ghost => {
            if pressed {
                (white(0.17), white(0.26), TEXT)
            } else if hovered {
                (white(0.11), white(0.20), TEXT)
            } else {
                (white(0.05), white(0.10), MUTED)
            }
        }
    }
}

/// Small painted pill button anchored by its left edge and vertical center. Returns (width, clicked).
#[allow(clippy::too_many_arguments)]
fn pill_button(
    ui: &Ui,
    p: &Painter,
    left: f32,
    cy: f32,
    height: f32,
    pad_x: f32,
    id: Id,
    kind: PillKind,
    text: &str,
    font: FontId,
    enabled: bool,
    tooltip: &str,
) -> (f32, bool) {
    let probe = p.layout_no_wrap(text.to_string(), font.clone(), TEXT);
    let w = (probe.size().x + pad_x * 2.0).ceil();
    let rect = Rect::from_min_size(egui::pos2(left, cy - height * 0.5), Vec2::new(w, height));
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let resp = if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    let resp = resp.on_hover_text(tooltip);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (fill, border, fg) = pill_colors(kind, enabled, hovered, pressed);
    draw_pill(p, rect, fill, border);
    let g = p.layout_no_wrap(text.to_string(), font, fg);
    let pos = egui::pos2(rect.center().x - g.size().x * 0.5, rect.center().y - g.size().y * 0.5);
    p.galley(pos, g, fg);
    (w, resp.clicked())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CircleKind {
    Start,
    Stop,
    StopCurve,
    Boost,
}

fn circle_colors(kind: CircleKind, enabled: bool, hovered: bool, pressed: bool) -> (Color32, Color32, Color32) {
    if !enabled {
        return (white(0.045), white(0.10), alpha(MUTED, 0.50));
    }
    match kind {
        CircleKind::Start => {
            if pressed {
                (mix(primary(), secondary(), 0.55), alpha(primary(), 0.90), INK)
            } else if hovered {
                (mix(primary_hi(), secondary(), 0.24), alpha(primary_hi(), 0.95), INK)
            } else {
                (mix(primary(), secondary(), 0.22), alpha(primary(), 0.55), INK)
            }
        }
        CircleKind::Stop => {
            if pressed {
                (alpha(RED, 0.34), alpha(RED, 0.78), Color32::WHITE)
            } else if hovered {
                (alpha(RED, 0.24), alpha(RED, 0.64), mix(RED, Color32::WHITE, 0.40))
            } else {
                (alpha(RED, 0.14), alpha(RED, 0.48), mix(RED, Color32::WHITE, 0.24))
            }
        }
        CircleKind::StopCurve => {
            if pressed {
                (alpha(secondary(), 0.32), alpha(secondary(), 0.78), Color32::WHITE)
            } else if hovered {
                (alpha(secondary(), 0.22), alpha(secondary(), 0.64), mix(secondary(), Color32::WHITE, 0.38))
            } else {
                (alpha(secondary(), 0.12), alpha(secondary(), 0.46), mix(secondary(), Color32::WHITE, 0.20))
            }
        }
        CircleKind::Boost => {
            if pressed {
                (alpha(iris(), 0.30), alpha(iris(), 0.78), mix(iris_hi(), Color32::WHITE, 0.30))
            } else if hovered {
                (alpha(iris(), 0.20), alpha(iris(), 0.65), mix(iris_hi(), Color32::WHITE, 0.30))
            } else {
                (alpha(iris(), 0.10), alpha(iris(), 0.45), iris_hi())
            }
        }
    }
}

fn circle_button(
    ui: &Ui,
    p: &Painter,
    rect: Rect,
    id: Id,
    kind: CircleKind,
    glyph: &str,
    enabled: bool,
    tooltip: &str,
) -> bool {
    let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
    let resp = if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    let resp = resp.on_hover_text(tooltip);
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let (fill, border, fg) = circle_colors(kind, enabled, hovered, pressed);
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    p.circle_filled(c, r, fill);
    p.circle_stroke(c, (r - 0.5).max(1.0), Stroke::new(1.0, border));
    p.text(c, Align2::CENTER_CENTER, glyph, icon_fill((r * 0.86).clamp(9.0, 15.0)), fg);
    resp.clicked()
}

fn primary_circle(act: Action, d: &HudData) -> (CircleKind, &'static str, bool, &'static str) {
    match act {
        Action::Start => (
            CircleKind::Start,
            pf::PLAY,
            d.can_start(),
            if d.connected { "Start session" } else { "Connect a device first" },
        ),
        Action::Stop => (CircleKind::Stop, pf::STOP, d.connected, "Stop session"),
        Action::StopCurve => (CircleKind::StopCurve, pf::STOP, d.connected, "Stop curve"),
        Action::Boost | Action::Temp(_) => (CircleKind::Stop, pf::STOP, false, "Unavailable"),
    }
}

fn battery_galley(p: &Painter, d: &HudData) -> Option<Arc<Galley>> {
    if !d.connected || (d.batt_pct <= 0.5 && !d.charging) {
        return None;
    }
    let glyph = if d.charging { pf::BATTERY_CHARGING } else { pr::BATTERY_HIGH };
    let col = if d.charging { primary() } else { MUTED };
    Some(p.layout_no_wrap(format!("{} {:.0}%", glyph, d.batt_pct.clamp(0.0, 100.0)), inter_med(10.5), col))
}

fn paint_state_pill(p: &Painter, x: f32, cy: f32, h: f32, text: &str, font: FontId, col: Color32, pad_x: f32) -> f32 {
    let probe = p.layout_no_wrap(text.to_string(), font.clone(), TEXT);
    let w = (probe.size().x + pad_x * 2.0).ceil();
    let rect = Rect::from_min_size(egui::pos2(x, cy - h * 0.5), Vec2::new(w, h));
    draw_pill(p, rect, alpha(col, 0.14), alpha(col, 0.30));
    let g = p.layout_no_wrap(text.to_string(), font, mix(col, Color32::WHITE, 0.18));
    let pos = egui::pos2(rect.center().x - g.size().x * 0.5, rect.center().y - g.size().y * 0.5);
    p.galley(pos, g, col);
    w
}

// ------------------------------------------------------------------ FULL tier

struct ScoreParts<'a> {
    grade: &'a str,
    gcol: Color32,
    num: Arc<Galley>,
    trend: Arc<Galley>,
    pill_w: f32,
    row_h: f32,
    cap: Arc<Galley>,
    col_w: f32,
    col_h: f32,
}

fn full_tier(app: &mut DabApp, ui: &Ui, p: &Painter, card: Rect, d: &HudData, time: f64, full: Rect) {
    let inner = card.shrink2(Vec2::new(16.0, 9.0));
    let (il, ir, it) = (inner.left(), inner.right(), inner.top());
    let inner_w = inner.width();

    // ---- measure rows
    let header_h = 22.0;
    let temp = TempRead::new(p, d, 34.0, 14.0);
    let show_bars = d.score.is_some() && full.height() >= SCORE_BARS_MIN_HEIGHT;

    let sc_parts: Option<ScoreParts<'_>> = d.score.as_ref().map(|sc| {
        let gcol = grade_color(&sc.grade);
        let num = p.layout_no_wrap(format!("{:.0}", sc.total.clamp(0.0, 100.0)), mono_bold(26.0), gcol);
        let (trend_txt, trend_col) = if sc.trend > 0.05 {
            (format!("{} {:.1}", pr::CARET_UP, sc.trend.abs()), GREEN)
        } else if sc.trend < -0.05 {
            (format!("{} {:.1}", pr::CARET_DOWN, sc.trend.abs()), RED)
        } else {
            ("steady".to_string(), MUTED)
        };
        let trend = p.layout_no_wrap(trend_txt, inter_med(10.5), trend_col);
        let grade_probe = p.layout_no_wrap(sc.grade.clone(), inter_semi(11.0), gcol);
        let pill_w = (grade_probe.size().x + 14.0).ceil();
        let row_w = num.size().x + 7.0 + pill_w + 8.0 + trend.size().x;
        let row_h = num.size().y.max(20.0).max(trend.size().y);
        let cap = p.layout_no_wrap("LIVE SCORE".to_string(), inter_med(9.0), alpha(TEXT, 0.45));
        let col_w = row_w.max(cap.size().x);
        let col_h = cap.size().y + 1.0 + row_h;
        ScoreParts { grade: &sc.grade, gcol, num, trend, pill_w, row_h, cap, col_w, col_h }
    });
    let bars_block = if show_bars { BARS_WIDTH + 14.0 } else { 0.0 };
    let sc_right_w = sc_parts.as_ref().map(|sp| bars_block + sp.col_w).unwrap_or(0.0);
    let bars_h = 5.0 * 3.0 + 4.0 * 5.0;

    let main_h = match &sc_parts {
        Some(sp) => temp.h.max(sp.col_h).max(if show_bars { bars_h } else { 0.0 }),
        None => temp.h,
    };
    let line_h = 5.0;
    let ctrl_h = 26.0;
    let rows_h = header_h + main_h + line_h + ctrl_h;
    let gap = ((inner.height() - rows_h) / 3.0).clamp(5.0, 16.0);
    let block_h = rows_h + gap * 3.0;
    let top = it + ((inner.height() - block_h) * 0.5).max(0.0);
    let header_top = top;
    let main_top = header_top + header_h + gap;
    let line_top = main_top + main_h + gap;
    let ctrl_top = line_top + line_h + gap;

    // Dragging is available everywhere except the control row, so buttons stay clickable.
    drag_handle(ui, Rect::from_min_max(card.left_top(), egui::pos2(card.right(), ctrl_top - 2.0)));

    // ---- header row: dot, state pill, CURVE pill, profile name | remaining pill, battery
    let hcy = header_top + header_h * 0.5;
    let mut right = ir;
    if let Some(bg) = battery_galley(p, d) {
        let bw = (bg.size().x + 14.0).ceil();
        let br = Rect::from_min_size(egui::pos2(right - bw, hcy - 10.0), Vec2::new(bw, 20.0));
        let col = if d.charging { primary() } else { MUTED };
        draw_pill(p, br, white(0.055), white(0.10));
        p.galley(egui::pos2(br.center().x - bg.size().x * 0.5, br.center().y - bg.size().y * 0.5), bg, col);
        right -= bw + 8.0;
    }
    if d.hot {
        let g = p.layout_no_wrap(fmt_secs(d.remaining_s), mono(11.5), TEXT);
        let tw = (g.size().x + 16.0).ceil();
        let tr = Rect::from_min_size(egui::pos2(right - tw, hcy - 10.0), Vec2::new(tw, 20.0));
        draw_pill(p, tr, white(0.075), white(0.14));
        p.galley(egui::pos2(tr.center().x - g.size().x * 0.5, tr.center().y - g.size().y * 0.5), g, TEXT);
        right -= tw + 8.0;
    }
    let left_limit = right - 6.0;

    let mut x = il;
    let dot_col = d.dot_color();
    paint_dot(p, egui::pos2(x + 4.0, hcy), 4.0, dot_col, d.dot_pulse(), time);
    x += 8.0 + 8.0;
    {
        let probe_w = p.layout_no_wrap(d.state_label.clone(), inter_med(10.0), TEXT).size().x + 16.0;
        if x + probe_w <= left_limit {
            x += paint_state_pill(p, x, hcy, 20.0, &d.state_label, inter_med(10.0), d.color, 8.0) + 8.0;
        }
    }
    if d.curve {
        let probe_w = p.layout_no_wrap("CURVE".to_string(), inter_med(10.0), TEXT).size().x + 14.0;
        if x + probe_w <= left_limit {
            x += paint_state_pill(p, x, hcy, 20.0, "CURVE", inter_med(10.0), secondary(), 7.0) + 8.0;
        }
    }
    if let Some(name) = &d.profile {
        let avail = left_limit - x;
        if avail > 20.0 {
            if let Some(g) = elide(p, name, inter_med(11.5), alpha(TEXT, 0.82), avail) {
                p.galley(egui::pos2(x, hcy - g.size().y * 0.5), g.clone(), TEXT);
            }
        }
    }

    // ---- main row: temp + setpoint | live score cluster
    let mcy = main_top + main_h * 0.5;
    if let Some(sp) = &sc_parts {
        let col_left = ir - sp.col_w;
        let col_top = mcy - sp.col_h * 0.5;
        let rcy = col_top + sp.cap.size().y + 1.0 + sp.row_h * 0.5;
        p.galley(egui::pos2(col_left, col_top), sp.cap.clone(), alpha(TEXT, 0.45));
        p.galley(egui::pos2(col_left, rcy - sp.num.size().y * 0.5), sp.num.clone(), sp.gcol);
        let pill_x = col_left + sp.num.size().x + 7.0;
        let pill_rect = Rect::from_min_size(egui::pos2(pill_x, rcy - 10.0), Vec2::new(sp.pill_w, 20.0));
        draw_pill(p, pill_rect, alpha(sp.gcol, 0.15), alpha(sp.gcol, 0.42));
        let pg = p.layout_no_wrap(sp.grade.to_string(), inter_semi(11.0), sp.gcol);
        let ppos = egui::pos2(pill_rect.center().x - pg.size().x * 0.5, pill_rect.center().y - pg.size().y * 0.5);
        p.galley(ppos, pg, sp.gcol);
        let trend_x = pill_x + sp.pill_w + 8.0;
        p.galley(egui::pos2(trend_x, rcy - sp.trend.size().y * 0.5), sp.trend.clone(), TEXT);
        if show_bars {
            paint_score_bars(ui, p, col_left - 14.0 - BARS_WIDTH, mcy, d);
        }
    }

    let t_rect = temp.paint(p, il, mcy);
    if d.connected && d.target_f > 1.0 {
        let cap = p.layout_no_wrap("SETPOINT".to_string(), inter_med(9.0), alpha(TEXT, 0.45));
        let val = p.layout_no_wrap(format!("{:.0}°F", d.target_f), mono(13.0), secondary());
        let bw = cap.size().x.max(val.size().x);
        let bh = cap.size().y + 2.0 + val.size().y;
        let limit = ir - sc_right_w - if sc_parts.is_some() { 16.0 } else { 0.0 };
        let sx = t_rect.right() + 14.0;
        if sx + bw <= limit {
            let b_top = mcy - bh * 0.5;
            p.galley(egui::pos2(sx, b_top), cap.clone(), alpha(TEXT, 0.45));
            p.galley(egui::pos2(sx, b_top + cap.size().y + 2.0), val.clone(), secondary());
        }
    }

    // ---- progress bar while hot, otherwise an idle target rail with an aqua marker
    if d.hot {
        let track = Rect::from_min_size(egui::pos2(il, line_top), Vec2::new(inner_w, line_h));
        p.rect_filled(track, CornerRadius::same(3), white(0.09));
        let f = d.frac.clamp(0.0, 1.0);
        if f > 0.002 {
            let fw = (inner_w * f).clamp(line_h, inner_w);
            let col = if d.curve { secondary() } else { primary() };
            p.rect_filled(Rect::from_min_size(track.min, Vec2::new(fw, line_h)), CornerRadius::same(3), col);
        }
    } else {
        let ly = line_top + line_h * 0.5;
        let rail = Rect::from_min_size(egui::pos2(il, ly - 1.0), Vec2::new(inner_w, 2.0));
        p.rect_filled(rail, CornerRadius::same(1), white(0.10));
        if d.connected && d.target_f > 1.0 {
            let f = ((d.target_f - 400.0) / 244.0).clamp(0.015, 0.985) as f32;
            let mx = il + inner_w * f;
            p.circle_filled(egui::pos2(mx, ly), 3.2, alpha(secondary(), 0.26));
            p.circle_filled(egui::pos2(mx, ly), 1.8, secondary());
        }
    }

    // ---- control row
    let ccy = ctrl_top + ctrl_h * 0.5;
    let mut cx = il;
    let act = primary_action(d);
    let (plabel, pkind) = match act {
        Action::StopCurve => (format!("{}  Stop Curve", pf::STOP), PillKind::Danger),
        Action::Stop => (format!("{}  Stop", pf::STOP), PillKind::Danger),
        _ => (format!("{}  Start", pf::PLAY), PillKind::Primary),
    };
    let penabled = match act {
        Action::Start => d.can_start(),
        _ => d.connected,
    };
    let ptip = match act {
        Action::Start => {
            if d.connected {
                "Start a session with the active profile"
            } else {
                "Connect a device first"
            }
        }
        Action::Stop => "Stop the session",
        Action::StopCurve => "Abort the running curve",
        _ => "Start a session",
    };
    let (pw, pclicked) = pill_button(
        ui, p, cx, ccy, ctrl_h, 12.0, Id::unique(("dewpoint_hud", "primary")), pkind, &plabel, inter_semi(12.0),
        penabled, ptip,
    );
    if pclicked {
        run_action(app, act);
    }
    cx += pw + 8.0;

    let boost_label = format!("{}  Boost", pr::LIGHTNING);
    let (bw, bclicked) = pill_button(
        ui, p, cx, ccy, ctrl_h, 11.0, Id::unique(("dewpoint_hud", "boost")), PillKind::Violet, &boost_label,
        inter_semi(11.5), d.can_boost(), boost_tip(d),
    );
    if bclicked {
        run_action(app, Action::Boost);
    }
    cx += bw + 8.0;

    if full.width() >= CHIPS_MIN_WIDTH && d.can_tune() {
        cx += 2.0;
        let chips: [(f64, &str, &str); 2] = [
            (-10.0, "temp_down", "Lower the chamber target by 10°F"),
            (10.0, "temp_up", "Raise the chamber target by 10°F"),
        ];
        for (delta, id, tip) in chips {
            let glyph = if delta < 0.0 { pr::MINUS } else { pr::PLUS };
            let label = format!("{}  10°F", glyph);
            let est = p.layout_no_wrap(label.clone(), inter_med(11.0), TEXT).size().x + 18.0;
            if cx + est > ir {
                break;
            }
            let (cw, cclicked) = pill_button(
                ui, p, cx, ccy, 24.0, 9.0, Id::unique(("dewpoint_hud", id)), PillKind::Ghost, &label, inter_med(11.0),
                true, tip,
            );
            if cclicked {
                run_action(app, Action::Temp(delta));
            }
            cx += cw + 6.0;
        }
    }
}

fn paint_score_bars(ui: &Ui, p: &Painter, left: f32, cy: f32, d: &HudData) {
    let Some(sc) = &d.score else {
        return;
    };
    let rows = [
        ("ST", "Stability", sc.metrics[0], 30., secondary()),
        ("PR", "Precision", sc.metrics[1], 30., primary()),
        ("IN", "In range", sc.metrics[2], 15., PINK),
        ("CO", "Completion", sc.metrics[3], 15., iris()),
        ("SM", "Smoothness", sc.metrics[4], 10., GOLD),
        ("DR", "Estimated draw consistency", sc.draw.unwrap_or_default(), 100., secondary())
    ];
    let rows = &rows[..if sc.draw.is_some() { 6 } else { 5 }];
    let bar_h = 3.0;
    let step = 5.0;
    let bar_off = 22.0;
    let bar_w = BARS_WIDTH - bar_off;
    let total_h = rows.len() as f32 * (bar_h + step) - step;
    let top = cy - total_h * 0.5;
    for (i, (init, name, val, max, col)) in rows.iter().enumerate() {
        let ry = top + i as f32 * (bar_h + step);
        let lg = p.layout_no_wrap((*init).to_string(), inter_med(8.5), alpha(TEXT, 0.50));
        p.galley(egui::pos2(left, ry - lg.size().y * 0.5 + bar_h * 0.5), lg, TEXT);
        let track = Rect::from_min_size(egui::pos2(left + bar_off, ry), Vec2::new(bar_w, bar_h));
        let cr = CornerRadius::same(2);
        p.rect_filled(track, cr, white(0.09));
        let f = (val / max).clamp(0.0, 1.0) as f32;
        if f > 0.0 {
            let fw = (bar_w * f).max(bar_h);
            p.rect_filled(Rect::from_min_size(track.min, Vec2::new(fw, bar_h)), cr, *col);
        }
        let hit = Rect::from_min_max(egui::pos2(left, ry - 2.4), egui::pos2(left + BARS_WIDTH, ry + bar_h + 2.4));
        let resp = ui.interact(hit, Id::unique(("dewpoint_hud", "metric", i)), Sense::hover());
        let _ = resp.on_hover_text(format!("{} {:.1} / {:.0}", name, val, max));
    }
}

// ------------------------------------------------------------------ COMPACT tier

fn compact_tier(app: &mut DabApp, ui: &Ui, p: &Painter, card: Rect, d: &HudData, time: f64, full: Rect) {
    let inner = card.shrink2(Vec2::new(12.0, 8.0));
    let (il, ir, cy) = (inner.left(), inner.right(), inner.center().y);

    // Two smallest buttons on the right: [Boost] [Primary].
    let btn_d = (inner.height() - 4.0).clamp(24.0, 30.0);
    let btn_gap = 6.0;
    let prim_rect = Rect::from_center_size(egui::pos2(ir - btn_d * 0.5, cy), Vec2::splat(btn_d));
    let boost_rect = Rect::from_center_size(egui::pos2(prim_rect.left() - btn_gap - btn_d * 0.5, cy), Vec2::splat(btn_d));
    let right_limit = boost_rect.left() - 8.0;
    drag_handle(ui, Rect::from_min_max(card.left_top(), egui::pos2(boost_rect.left() - 4.0, card.bottom())));

    let mut x = il;
    let dot_col = d.dot_color();
    paint_dot(p, egui::pos2(x + 4.0, cy), 4.0, dot_col, d.dot_pulse(), time);
    x += 8.0 + 9.0;

    let temp = TempRead::new(p, d, 28.0, 12.5);
    temp.paint(p, x, cy);
    x += temp.w + 9.0;

    // Setpoint: "SET 485°F"
    if d.connected && d.target_f > 1.0 {
        let cap = p.layout_no_wrap("SET".to_string(), inter_med(9.0), alpha(TEXT, 0.45));
        let val = p.layout_no_wrap(format!("{:.0}°F", d.target_f), mono(12.5), secondary());
        let tw = cap.size().x + 4.0 + val.size().x;
        if x + tw <= right_limit {
            let vt = cy - val.size().y * 0.5;
            p.galley(egui::pos2(x, vt + (val.size().y - cap.size().y) * 0.5 - 0.5), cap.clone(), alpha(TEXT, 0.45));
            p.galley(egui::pos2(x + cap.size().x + 4.0, vt), val.clone(), secondary());
            x += tw + 9.0;
        }
    }

    // Remaining time while hot, state label otherwise.
    if d.hot {
        let col = mix(primary(), Color32::WHITE, 0.25);
        let g = p.layout_no_wrap(fmt_secs(d.remaining_s), mono(13.5), col);
        if x + g.size().x <= right_limit {
            p.galley(egui::pos2(x, cy - g.size().y * 0.5), g.clone(), col);
            x += g.size().x + 9.0;
        }
    } else {
        let col = mix(d.color, MUTED, 0.35);
        let g = p.layout_no_wrap(d.state_text.clone(), inter_semi(12.0), col);
        if x + g.size().x <= right_limit {
            p.galley(egui::pos2(x, cy - g.size().y * 0.5), g.clone(), col);
            x += g.size().x + 9.0;
        }
    }

    // Optional: live score number + grade pill (never bars).
    if let Some(sc) = &d.score {
        let gcol = grade_color(&sc.grade);
        let num = p.layout_no_wrap(format!("{:.0}", sc.total.clamp(0.0, 100.0)), mono_bold(22.0), gcol);
        let gr = p.layout_no_wrap(sc.grade.clone(), inter_semi(10.5), gcol);
        let pw = (gr.size().x + 12.0).ceil();
        let sw = num.size().x + 5.0 + pw;
        if x + sw <= right_limit {
            let hit = Rect::from_min_max(egui::pos2(x, cy - 14.0), egui::pos2(x + sw, cy + 14.0));
            let resp = ui.interact(hit, Id::unique(("dewpoint_hud", "score")), Sense::hover());
            let _ = resp.on_hover_text(format!("Live score {:.1} / 100 · grade {}", sc.total, sc.grade));
            p.galley(egui::pos2(x, cy - num.size().y * 0.5), num.clone(), gcol);
            let prect = Rect::from_min_size(egui::pos2(x + num.size().x + 5.0, cy - 9.0), Vec2::new(pw, 18.0));
            draw_pill(p, prect, alpha(gcol, 0.15), alpha(gcol, 0.42));
            let pp = egui::pos2(prect.center().x - gr.size().x * 0.5, prect.center().y - gr.size().y * 0.5);
            p.galley(pp, gr.clone(), gcol);
            x += sw + 9.0;
        }
    }

    // Optional: battery capsule, only from 430px on and only while it fits.
    if full.width() >= COMPACT_BATTERY_MIN_WIDTH {
        if let Some(bg) = battery_galley(p, d) {
            let bw = (bg.size().x + 14.0).ceil();
            if x + bw <= right_limit {
                let col = if d.charging { primary() } else { MUTED };
                let br = Rect::from_min_size(egui::pos2(x, cy - 10.0), Vec2::new(bw, 20.0));
                draw_pill(p, br, white(0.055), white(0.10));
                p.galley(egui::pos2(br.center().x - bg.size().x * 0.5, br.center().y - bg.size().y * 0.5), bg, col);
                x += bw + 9.0;
            }
        }
    }

    // Optional: CURVE pill while a curve run is active and there is room for it.
    if d.curve {
        let probe_w = p.layout_no_wrap("CURVE".to_string(), inter_med(9.5), TEXT).size().x + 12.0;
        if x + probe_w <= right_limit {
            paint_state_pill(p, x, cy, 18.0, "CURVE", inter_med(9.5), secondary(), 6.0);
        }
    }

    // Buttons.
    let boost_ok = d.can_boost();
    if circle_button(ui, p, boost_rect, Id::unique(("dewpoint_hud", "boost")), CircleKind::Boost, pf::LIGHTNING, boost_ok, boost_tip(d)) {
        run_action(app, Action::Boost);
    }
    let act = primary_action(d);
    let (kind, glyph, enabled, tip) = primary_circle(act, d);
    if circle_button(ui, p, prim_rect, Id::unique(("dewpoint_hud", "primary")), kind, glyph, enabled, tip) {
        run_action(app, act);
    }
}

// ------------------------------------------------------------------ TINY tier

fn tiny_tier(app: &mut DabApp, ui: &Ui, p: &Painter, card: Rect, d: &HudData, time: f64, full: Rect) {
    let inner = card.shrink2(Vec2::new(14.0, 8.0));
    let (il, ir, cy) = (inner.left(), inner.right(), inner.center().y);

    let btn_d = (inner.height() - 4.0).clamp(28.0, 36.0);
    let prim_rect = Rect::from_center_size(egui::pos2(ir - btn_d * 0.5, cy), Vec2::splat(btn_d));
    let right_limit = prim_rect.left() - 8.0;
    drag_handle(ui, Rect::from_min_max(card.left_top(), egui::pos2(prim_rect.left() - 4.0, card.bottom())));

    let mut x = il;
    let dot_col = d.dot_color();
    paint_dot(p, egui::pos2(x + 4.5, cy), 4.5, dot_col, d.dot_pulse(), time);
    x += 9.0 + 9.0;

    let temp = TempRead::new(p, d, 24.0, 11.0);
    temp.paint(p, x, cy);
    x += temp.w + 10.0;

    let show_sub = full.height() >= SUBLABEL_MIN_HEIGHT;
    let (primary, pcol, pfont, sub): (String, Color32, FontId, Option<(String, Color32)>) = if d.hot {
        let sub = if show_sub {
            if d.curve {
                Some(("CURVE".to_string(), secondary()))
            } else {
                Some((d.state_label.clone(), alpha(TEXT, 0.45)))
            }
        } else {
            None
        };
        (fmt_secs(d.remaining_s), mix(primary(), Color32::WHITE, 0.25), mono(14.5), sub)
    } else {
        (d.state_text.clone(), mix(d.color, MUTED, 0.30), inter_semi(12.5), None)
    };

    let probe = p.layout_no_wrap(primary.clone(), pfont.clone(), pcol);
    let mut chip_w = 0.0;
    if let Some(sc) = &d.score {
        let gg = p.layout_no_wrap(sc.grade.clone(), inter_semi(10.5), grade_color(&sc.grade));
        chip_w = (gg.size().x + 12.0).ceil();
    }
    let avail = (right_limit - x).max(0.0);
    let mut draw_chip = chip_w > 0.0 && avail >= probe.size().x + 8.0 + chip_w;
    let mut text_limit = if draw_chip { avail - chip_w - 8.0 } else { avail };
    if text_limit < 24.0 {
        draw_chip = false;
        text_limit = avail;
    }
    if text_limit >= 12.0 {
        let pg = elide(p, &primary, pfont.clone(), pcol, text_limit).unwrap_or(probe.clone());
        let sg = sub.as_ref().and_then(|(s, c)| elide(p, s, inter_med(9.0), *c, text_limit));
        let sub_h = sg.as_ref().map(|g| 2.0 + g.size().y).unwrap_or(0.0);
        let block_h = pg.size().y + sub_h;
        let top = cy - block_h * 0.5;
        p.galley(egui::pos2(x, top), pg.clone(), pcol);
        if let (Some(sg), Some((_, c))) = (&sg, &sub) {
            p.galley(egui::pos2(x + 0.5, top + pg.size().y + 2.0), sg.clone(), *c);
        }
        if draw_chip {
            if let Some(sc) = &d.score {
                let gcol = grade_color(&sc.grade);
                let crect = Rect::from_min_size(egui::pos2(right_limit - chip_w, cy - 9.5), Vec2::new(chip_w, 19.0));
                let resp = ui.interact(crect, Id::unique(("dewpoint_hud", "score")), Sense::hover());
                let _ = resp.on_hover_text(format!("Live score {:.1} / 100 · grade {}", sc.total, sc.grade));
                draw_pill(p, crect, alpha(gcol, 0.15), alpha(gcol, 0.42));
                let g = p.layout_no_wrap(sc.grade.clone(), inter_semi(10.5), gcol);
                let gp = egui::pos2(crect.center().x - g.size().x * 0.5, crect.center().y - g.size().y * 0.5);
                p.galley(gp, g.clone(), gcol);
            }
        }
    }

    let act = primary_action(d);
    let (kind, glyph, enabled, tip) = primary_circle(act, d);
    if circle_button(ui, p, prim_rect, Id::unique(("dewpoint_hud", "primary")), kind, glyph, enabled, tip) {
        run_action(app, act);
    }
}

// ------------------------------------------------------------------ MICRO fallback (below minimum)

fn micro_tier(ui: &Ui, p: &Painter, card: Rect, d: &HudData, time: f64) {
    drag_handle(ui, card);
    let inner = card.shrink2(Vec2::new(12.0, 6.0));
    if inner.width() < 12.0 || inner.height() < 8.0 {
        return;
    }
    let cy = inner.center().y;
    let r = (inner.height() * 0.10).clamp(2.5, 5.0);
    let dot_col = d.dot_color();
    paint_dot(p, egui::pos2(inner.left() + r, cy), r, dot_col, d.dot_pulse(), time);
    let x = inner.left() + 2.0 * r + 7.0;
    let avail_w = inner.right() - x;
    if avail_w < 18.0 {
        return;
    }
    let size = ((inner.height() * 0.66).clamp(13.0, 28.0)).min(avail_w * 0.42).max(10.0);
    let mut temp = TempRead::new(p, d, size, (size * 0.42).max(7.5));
    if temp.w > avail_w {
        let scaled = (size * avail_w / temp.w * 0.98).max(9.0);
        temp = TempRead::new(p, d, scaled, (scaled * 0.42).max(7.0));
    }
    if temp.h <= inner.height() + 2.0 && temp.w <= avail_w + 0.5 {
        temp.paint(p, x, cy);
    } else if temp.h > inner.height() + 2.0 {
        let scaled = (size * (inner.height() + 2.0) / temp.h * 0.95).max(9.0);
        let t2 = TempRead::new(p, d, scaled, (scaled * 0.42).max(7.0));
        if t2.w <= avail_w + 0.5 {
            t2.paint(p, x, cy);
        }
    }
}
