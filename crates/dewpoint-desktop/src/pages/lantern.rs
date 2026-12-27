use crate::app::{short, DabApp};
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::codec::Rgb;
use dewpoint_core::engine::Op;
use dewpoint_core::lantern::{self, LanternKind, LedParams};
use dewpoint_core::led_show::{LedShow, LedStep};
use dewpoint_core::snapshot::Snapshot;
use dewpoint_core::store::LedSchedule;
use eframe::egui::{self, Align, Align2, Color32, ComboBox, CornerRadius, CursorIcon, Frame, Id, Layout, Margin, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};


const LANTERN_SEED: u64 = 0x5EED_DAB1;
const MIDDOT: &str = "\u{00B7}";
const STATE_ID: &str = "dewpoint_led_studio_v1";
const MAX_SHOW_STEPS: usize = 24;

const W_SOFT: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 10);
const W_HOVER: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 22);
const W_LINE: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 18);
const W_LINE_HI: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 46);

const COLOR_PRESETS: [(u8, u8, u8); 16] = [
    (200, 242, 107),
    (111, 231, 224),
    (174, 155, 255),
    (255, 141, 199),
    (255, 211, 110),
    (95, 230, 160),
    (111, 160, 255),
    (255, 107, 125),
    (255, 150, 70),
    (255, 92, 176),
    (250, 247, 255),
    (140, 255, 190),
    (70, 200, 255),
    (255, 70, 70),
    (120, 90, 255),
    (255, 236, 170),
];

// ------------------------------------------------------------------ transient editor state (egui temp memory)

#[derive(Clone)]
struct StepDraft {
    effect: LanternKind,
    color: Rgb,
    palette: Option<String>,
    speed: f32,
    intensity: f32,
    hold_s: f64,
}

impl Default for StepDraft {
    fn default() -> Self {
        StepDraft {
            effect: LanternKind::Breathing,
            color: Rgb { r: 200, g: 242, b: 107, anim: 1 },
            palette: None,
            speed: 1., intensity: 1., hold_s: 4.0,
        }
    }
}

#[derive(Clone)]
struct ShowDraft {
    id: String,
    name: String,
    description: String,
    loop_forever: bool,
    steps: Vec<StepDraft>,
    error: Option<String>,
}

impl ShowDraft {
    fn new() -> Self {
        ShowDraft {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            loop_forever: true,
            steps: vec![StepDraft::default()],
            error: None,
        }
    }

    fn from_show(s: &LedShow) -> Self {
        let mut steps: Vec<StepDraft> = s
            .steps
            .iter()
            .map(|st| StepDraft { speed: st.speed, intensity: st.intensity, effect: st.effect, color: st.color, palette: st.palette.clone(), hold_s: st.hold_s.clamp(0.3, 30.0) })
            .collect();
        if steps.is_empty() {
            steps.push(StepDraft::default());
        }
        ShowDraft {
            id: s.id.clone(),
            name: s.name.clone(),
            description: s.description.clone(),
            loop_forever: s.loop_forever,
            steps,
            error: None,
        }
    }
}

#[derive(Clone)]
struct SchedDraft {
    enabled: bool,
    start_hm: String,
    end_hm: String,
    kind: LanternKind,
    color: Rgb,
    error: Option<String>,
}

impl Default for SchedDraft {
    fn default() -> Self {
        SchedDraft {
            enabled: true,
            start_hm: "18:00".to_string(),
            end_hm: "23:00".to_string(),
            kind: LanternKind::NightLight,
            color: Rgb { r: 255, g: 176, b: 96, anim: 1 },
            error: None,
        }
    }
}

#[derive(Clone)]
struct Studio {
    cat: String,
    wheel_dirty: bool,
    hex_buf: String,
    hex_for: Option<Rgb>,
    tuning: Option<LedParams>,
    tuning_sent: Option<LedParams>,
    show: Option<ShowDraft>,
    sched: SchedDraft,
    sched_dirty: bool,
    sched_await: Option<LedSchedule>,
}

impl Default for Studio {
    fn default() -> Self {
        Studio {
            cat: "All".to_string(),
            wheel_dirty: false,
            hex_buf: String::new(),
            hex_for: None,
            tuning: None,
            tuning_sent: None,
            show: None,
            sched: SchedDraft::default(),
            sched_dirty: false,
            sched_await: None,
        }
    }
}

// ------------------------------------------------------------------ small helpers

fn parse_hex6(s: &str) -> Option<Rgb> {
    let t = s.trim().trim_start_matches('#');
    if t.len() != 6 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&t[0..2], 16).ok()?;
    let g = u8::from_str_radix(&t[2..4], 16).ok()?;
    let b = u8::from_str_radix(&t[4..6], 16).ok()?;
    Some(Rgb { r, g, b, anim: 1 })
}

fn selected_kind(snap: &Snapshot) -> LanternKind {
    snap.led.kind.or(snap.lantern.kind).unwrap_or(LanternKind::Static)
}

fn rgb_c(c: Rgb) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

fn valid_hm(s: &str) -> bool {
    let t = s.trim().as_bytes();
    if t.len() != 5 || t[2] != b':' || !t[..2].iter().all(|c| c.is_ascii_digit()) || !t[3..].iter().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let h = (t[0] - b'0') as u32 * 10 + (t[1] - b'0') as u32;
    let m = (t[3] - b'0') as u32 * 10 + (t[4] - b'0') as u32;
    h < 24 && m < 60
}

fn same_sched(x: &LedSchedule, y: &LedSchedule) -> bool {
    x.enabled == y.enabled
        && x.start_hm == y.start_hm
        && x.end_hm == y.end_hm
        && x.kind == y.kind
        && x.color.r == y.color.r
        && x.color.g == y.color.g
        && x.color.b == y.color.b
        && x.params == y.params
}

#[allow(unreachable_patterns)]
fn kind_icon(k: LanternKind) -> &'static str {
    use egui_phosphor::regular as ph;
    match k {
        LanternKind::Static => ph::SUN,
        LanternKind::Breathing => ph::WIND,
        LanternKind::Flicker => ph::FLAME,
        LanternKind::Campfire => ph::CAMPFIRE,
        LanternKind::NightLight => ph::MOON,
        LanternKind::Rainbow => ph::RAINBOW,
        LanternKind::Waterfall => ph::WAVES,
        LanternKind::Disco => ph::MUSIC_NOTES,
        LanternKind::Aurora => ph::SPARKLE,
        LanternKind::Pulse => ph::HEART,
        LanternKind::Strobe => ph::LIGHTNING,
        LanternKind::Fireworks => ph::CONFETTI,
        LanternKind::Meteor => ph::METEOR,
        LanternKind::Tide => ph::WAVE_SINE,
        LanternKind::Glitter => ph::STAR_FOUR,
        _ => ph::LIGHTBULB,
    }
}

fn soft_well() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 8))
        .stroke(Stroke::new(1.0, W_LINE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(12, 10))
}

fn card_header(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(inter_semi(11.5)).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
}

fn meta_pill(ui: &mut Ui, text: &str) {
    pill(ui, text, MUTED, Color32::from_rgba_unmultiplied(255, 255, 255, 12));
}

fn palette_name(snap: &Snapshot, id: Option<&str>) -> Option<String> {
    let id = id?;
    snap.led.palettes.iter().find(|p| p.id == id).map(|p| p.name.clone())
}

fn wrap_short_words(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    if max_chars <= 3 {
        return ".".repeat(max_chars);
    }
    let budget = max_chars - 3;
    let prefix: String = s.chars().take(budget + 1).collect();
    let cut = match prefix.rfind(|c: char| c.is_whitespace()) {
        Some(i) if i >= budget / 2 && i <= budget => i,
        _ => budget,
    };
    let mut out: String = s.chars().take(cut).collect();
    while out.ends_with(|c: char| [',', ';', ':', ' '].contains(&c)) {
        out.pop();
    }
    out.push_str("...");
    out
}

fn icon_btn(ui: &mut Ui, glyph: &str, color: Color32, tip: &str) -> bool {
    let enabled = ui.is_enabled();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), if enabled { Sense::click() } else { Sense::hover() });
    let resp = if enabled { resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip) } else { resp };
    let hovered = enabled && resp.hovered();
    let p = ui.painter();
    let cr = CornerRadius::same(9);
    let col = if enabled { color } else { mix(color, MUTED, 0.6) };
    if hovered {
        p.rect_filled(rect, cr, alpha(col, 0.16));
    }
    p.rect_stroke(rect, cr, Stroke::new(1.0, alpha(col, if hovered { 0.55 } else if enabled { 0.24 } else { 0.10 })), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, glyph, icon(14.0), mix(col, TEXT, if hovered { 0.3 } else { 0.05 }));
    if enabled {
        focus_ring(p, &resp, 9);
    }
    enabled && resp.clicked()
}

fn label_slider(ui: &mut Ui, label: &str, value_text: &str, accent: Color32, range: std::ops::RangeInclusive<f64>, value: &mut f64) -> (bool, bool) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(inter(12.5)).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value_text).font(mono(11.5)).color(TEXT));
        });
    });
    let mut changed = false;
    let mut released = false;
    let w = ui.available_width();
    ui.scope(|ui| {
        slider_style(ui, accent);
        ui.spacing_mut().slider_width = (w - 4.0).max(60.0);
        let r = ui.add(egui::Slider::new(value, range).show_value(false));
        if r.changed() {
            changed = true;
        }
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            released = true;
        }
    });
    (changed, released)
}

/// Large glass LED orb for the hero card: halo rings, glowing sphere, rim light and specular highlights.
fn paint_hero_orb(p: &egui::Painter, c: egui::Pos2, r: f32, rgb: Color32, pulse: f32) {
    radial_glow(p, c, r * 2.3, rgb, 0.28 + 0.14 * pulse);
    p.circle_stroke(c, r + 13.0 + 3.0 * pulse, Stroke::new(1.0, alpha(rgb, 0.24 + 0.10 * pulse)));
    p.circle_stroke(c, r + 26.0 + 5.0 * pulse, Stroke::new(1.0, alpha(rgb, 0.11 + 0.06 * pulse)));
    p.circle_filled(c, r, mix(rgb, base_bg(), 0.34));
    radial_glow(p, c - Vec2::new(r * 0.10, r * 0.12), r * 1.12, rgb, 0.92);
    radial_glow(p, c - Vec2::new(r * 0.26, r * 0.34), r * 0.62, Color32::WHITE, 0.40);
    sheen(p, egui::Rect::from_center_size(c, Vec2::splat(2.0 * r)), r as u8, 0.30);
    p.circle_stroke(c, r - 0.8, Stroke::new(1.6, alpha(mix(rgb, TEXT, 0.55), 0.78)));
    p.circle_filled(c - Vec2::new(r * 0.36, r * 0.46), r * 0.085, Color32::from_white_alpha(200));
    p.circle_filled(c - Vec2::new(r * 0.20, r * 0.62), r * 0.036, Color32::from_white_alpha(150));
}

/// Palette tile: stacked colour strip over a name label.
fn palette_tile(ui: &mut Ui, w: f32, name: &str, colors: &[Color32], selected: bool, accent: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 46.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();
    let cr = CornerRadius::same(12);
    let (fill, edge) = if selected {
        (alpha(accent, 0.13), alpha(accent, 0.62))
    } else if hovered {
        (W_HOVER, W_LINE_HI)
    } else {
        (W_SOFT, W_LINE)
    };
    p.rect_filled(rect, cr, fill);
    p.rect_stroke(rect, cr, Stroke::new(if selected { 1.4 } else { 1.0 }, edge), StrokeKind::Inside);
    focus_ring(p, &resp, 12);
    let strip = egui::Rect::from_min_size(rect.min + Vec2::new(9.0, 8.0), Vec2::new((rect.width() - 18.0).max(4.0), 10.0));
    p.rect_filled(strip, CornerRadius::same(5), alpha(Color32::WHITE, 0.08));
    if !colors.is_empty() {
        let n = colors.len();
        let seg_w = strip.width() / n as f32;
        let clip = p.with_clip_rect(strip.intersect(p.clip_rect()));
        for (i, c) in colors.iter().enumerate() {
            let x0 = strip.left() + seg_w * i as f32;
            let x1 = if i + 1 == n { strip.right() } else { strip.left() + seg_w * (i as f32 + 1.0) + 0.5 };
            let r = egui::Rect::from_min_max(egui::pos2(x0, strip.top()), egui::pos2(x1, strip.bottom()));
            let radius = if n == 1 { CornerRadius::same(5) } else { CornerRadius::same(2) };
            clip.rect_filled(r, radius, *c);
        }
    }
    let max_chars = (((rect.width() - 20.0) / 6.0).max(5.0)) as usize;
    let tc = if selected { TEXT } else { mix(TEXT, MUTED, 0.22) };
    p.text(egui::pos2(rect.left() + 10.0, rect.top() + 32.0), Align2::LEFT_CENTER, short(name, max_chars), inter_med(11.5), tc);
    resp
}

struct TileState {
    pulse: f32,
    tried: bool,
    live: bool,
    preview: bool,
}

fn effect_tile(ui: &mut Ui, size: Vec2, k: LanternKind, fc: Color32, ts: TileState) -> egui::Response {
    let TileState { pulse, tried, live, preview } = ts;
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(k.description());
    let hovered = resp.hovered();
    let p = ui.painter();
    let cr = CornerRadius::same(16);
    let (fill, edge) = if live {
        (alpha(primary(), 0.11), alpha(primary(), 0.66))
    } else if hovered {
        (W_HOVER, W_LINE_HI)
    } else {
        (W_SOFT, W_LINE)
    };
    p.rect_filled(rect, cr, fill);
    p.rect_stroke(rect, cr, Stroke::new(if live { 1.4 } else { 1.0 }, edge), StrokeKind::Inside);
    focus_ring(p, &resp, 16);
    // Phosphor icon on a tinted tile.
    let ir = egui::Rect::from_min_size(rect.min + Vec2::new(10.0, 10.0), Vec2::splat(28.0));
    let irc = CornerRadius::same(9);
    radial_glow(p, ir.center(), 22.0, fc, 0.14 + 0.10 * pulse);
    p.rect_filled(ir, irc, alpha(fc, 0.16 + 0.08 * pulse));
    p.rect_stroke(ir, irc, Stroke::new(1.0, alpha(fc, 0.30)), StrokeKind::Inside);
    p.text(ir.center(), Align2::CENTER_CENTER, kind_icon(k), icon(15.0), mix(fc, Color32::WHITE, 0.35));
    // Tried check + active / preview marker.
    if tried {
        p.text(egui::pos2(rect.right() - 14.0, rect.top() + 24.0), Align2::CENTER_CENTER, egui_phosphor::regular::CHECK, icon(12.0), alpha(primary(), 0.88));
    }
    let dot_x = rect.right() - if tried { 31.0 } else { 15.0 };
    if live {
        p.circle_filled(egui::pos2(dot_x, rect.top() + 24.0), 3.8, primary());
    } else if preview {
        p.circle_filled(egui::pos2(dot_x, rect.top() + 24.0), 3.4, alpha(primary(), 0.9));
    }
    // Name + one-line description.
    let name_max = (((rect.width() - 20.0) / 6.9).max(8.0)) as usize;
    let desc_max = (((rect.width() - 20.0) / 5.6).max(10.0)) as usize;
    p.text(
        egui::pos2(rect.left() + 11.0, rect.top() + 56.0),
        Align2::LEFT_CENTER,
        short(k.name(), name_max),
        inter_semi(12.5),
        if live { TEXT } else { mix(TEXT, MUTED, 0.16) },
    );
    p.text(egui::pos2(rect.left() + 11.0, rect.top() + 74.0), Align2::LEFT_CENTER, wrap_short_words(k.description(), desc_max), inter(10.5), MUTED);
    resp
}

// ------------------------------------------------------------------ page

impl DabApp {
    pub(crate) fn page_lantern(&mut self, ui: &mut Ui) {
        let snap = self.snap.clone();
        let mem_id = Id::unique(STATE_ID);
        let mut st: Studio = ui.data_mut(|d| d.get_temp::<Studio>(mem_id)).unwrap_or_default();
        let mut ops: Vec<Op> = Vec::new();

        let color = self.color_draft.unwrap_or(snap.led.color);

        // Drop local drafts once the engine snapshot catches up with what we sent.
        if let Some(sent) = st.tuning_sent.clone() {
            if sent == snap.led.params && st.tuning.as_ref() == Some(&sent) {
                st.tuning_sent = None;
                st.tuning = None;
            }
        }
        if let Some(awaiting) = st.sched_await.clone() {
            if same_sched(&snap.led.schedule, &awaiting) {
                st.sched_await = None;
                st.sched_dirty = false;
            }
        }
        if !st.sched_dirty {
            let s = &snap.led.schedule;
            st.sched = SchedDraft {
                enabled: s.enabled,
                start_hm: s.start_hm.clone(),
                end_hm: s.end_hm.clone(),
                kind: s.kind,
                color: s.color,
                error: None,
            };
        }
        if let Some(d) = self.brightness_draft {
            if d == snap.led.brightness {
                self.brightness_draft = None;
            }
        }
        ui.ctx().request_repaint();

        ScrollArea::vertical().id_salt("page_mood_lights").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);

            self.led_hero(ui, &snap, color, &mut ops);

            let total_w = ui.available_width();
            let stacked = total_w < 900.0;
            let gap = 12.0;
            let right_w = if stacked { total_w } else { (total_w * 0.385).clamp(380.0, 470.0) };
            let left_w = if stacked { total_w } else { (total_w - right_w - gap).max(360.0) };
            if stacked {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                    self.led_left_col(ui, &snap, &mut st, &mut ops);
                    self.led_right_col(ui, &snap, &mut st, &mut ops);
                });
            } else {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(left_w);
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                        self.led_left_col(ui, &snap, &mut st, &mut ops);
                    });
                    ui.allocate_ui_with_layout(Vec2::new(right_w, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(right_w);
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                        self.led_right_col(ui, &snap, &mut st, &mut ops);
                    });
                });
            }
            ui.add_space(6.0);
        });

        ui.data_mut(|d| d.insert_temp(mem_id, st));
        for op in ops {
            self.cmd(op);
        }
    }

    fn queue_color(&mut self, ops: &mut Vec<Op>, snap: &Snapshot, active: bool, kind: LanternKind, color: Rgb) {
        self.color_draft = Some(color);
        if active {
            ops.push(Op::LanternStartWith { kind, color, params: snap.led.params.clone() });
        } else {
            ops.push(Op::LanternSelect { kind, color });
        }
    }

    fn led_left_col(&mut self, ui: &mut Ui, snap: &Snapshot, st: &mut Studio, ops: &mut Vec<Op>) {
        self.led_scenes(ui, snap, st, ops);
        self.led_effects(ui, snap, ops);
        self.led_color(ui, snap, st, ops);
    }

    fn led_right_col(&mut self, ui: &mut Ui, snap: &Snapshot, st: &mut Studio, ops: &mut Vec<Op>) {
        self.led_tuning(ui, snap, st, ops);
        Self::led_shows(ui, snap, st, ops);
        Self::led_automation(ui, snap, st, ops);
    }

    // -------------------------------------------------------------- header

    fn led_hero(&mut self, ui: &mut Ui, snap: &Snapshot, color: Rgb, ops: &mut Vec<Op>) {
        let active = snap.lantern.active;
        let connected = self.connected();
        let stealth = snap.led.stealth;
        let sel_kind = selected_kind(snap);
        let live_kind = snap.lantern.kind;
        let params = snap.led.params.clone();
        let t_ms = (ui.input(|i| i.time) * 1000.0) as u64;
        let shown_kind = if active { live_kind.unwrap_or(sel_kind) } else { sel_kind };
        let base = if active { snap.lantern.color } else { color };
        let preview = lantern::frame_with(shown_kind, base, t_ms, LANTERN_SEED, &params);
        let fc = rgb_c(preview.rgb);
        let rem = snap.live.lantern_remaining_s;
        let msg = if !snap.led.message.is_empty() { snap.led.message.clone() } else { snap.lantern.message.clone() };
        let speed = params.speed.max(0.25);

        show_glass(ui, glass_tint(20, fc), |ui| {
            ui.set_width(ui.available_width());
            let w = ui.available_width();
            let orb_w = (w * 0.28).clamp(210.0, 310.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(20.0, 0.0);
                // Animated LED orb.
                let (rect, _) = ui.allocate_exact_size(Vec2::new(orb_w, 196.0), Sense::hover());
                let p = ui.painter().with_clip_rect(rect);
                p.rect_filled(rect, CornerRadius::same(20), Color32::from_rgba_unmultiplied(4, 7, 16, 96));
                p.rect_stroke(rect, CornerRadius::same(20), Stroke::new(1.0, alpha(fc, 0.24)), StrokeKind::Inside);
                let tt = t_ms as f32 / 1000.0;
                let pulse = 0.5 + 0.5 * (tt * (std::f32::consts::TAU / 3.4) * speed).sin();
                radial_glow(&p, rect.center() - Vec2::new(0.0, 10.0), rect.height() * 0.72, fc, 0.16 + 0.10 * pulse);
                paint_hero_orb(&p, egui::pos2(rect.center().x, rect.top() + 86.0), 58.0, fc, pulse);
                p.text(rect.center_bottom() + Vec2::new(0.0, -14.0), Align2::CENTER_CENTER, format!("frame {}", hex(fc)), mono(10.5), alpha(TEXT, 0.72));

                // Details.
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 7.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        ui.label(RichText::new(shown_kind.name()).font(inter_semi(25.0)).color(TEXT));
                        if active {
                            pill(ui, "LIVE", primary(), alpha(primary(), 0.16));
                        } else {
                            pill(ui, "PREVIEW", MUTED, Color32::from_rgba_unmultiplied(255, 255, 255, 14));
                        }
                        if active && rem > 0.0 {
                            pill(ui, &format!("{} left", fmt_secs(rem)), iris(), alpha(iris(), 0.16));
                        }
                        if active && sel_kind != shown_kind {
                            pill(ui, &format!("Next: {}", sel_kind.name()), secondary(), alpha(secondary(), 0.14));
                        }
                    });
                    ui.label(RichText::new(shown_kind.description()).font(inter(13.0)).color(MUTED));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        meta_pill(ui, &format!("{:.2}x speed", params.speed));
                        meta_pill(ui, &format!("{:.0}% intensity", params.intensity * 100.0));
                        meta_pill(ui, &format!("{:.0}% glow", params.brightness * 100.0));
                        meta_pill(ui, &palette_name(snap, params.palette.as_deref()).unwrap_or_else(|| "Base colour".to_string()));
                        meta_pill(ui, &hex(color.to_color()).to_uppercase());
                    });
                    if !msg.is_empty() {
                        ui.label(RichText::new(msg.as_str()).font(inter(12.0)).color(DIM));
                    }
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_enabled_ui(connected && !stealth, |ui| {
                            if button(ui, &format!("{}  Start lantern", egui_phosphor::fill::LIGHTBULB), Btn::Primary, 172.0).clicked() {
                                ops.push(Op::LanternStartWith { kind: sel_kind, color, params: params.clone() });
                            }
                        });
                        ui.add_enabled_ui(active, |ui| {
                            if button(ui, &format!("{}  Stop lantern", egui_phosphor::fill::POWER), Btn::Dark, 0.0).clicked() {
                                ops.push(Op::LanternStop);
                            }
                        });
                        if active && button_sized(ui, &format!("{}  Restart", egui_phosphor::regular::ARROW_CLOCKWISE), Btn::Ghost, 0.0, 40.0).clicked() {
                            ops.push(Op::LanternStartWith { kind: sel_kind, color, params: params.clone() });
                        }
                    });
                    if !connected {
                        ui.label(RichText::new("Connect a device to start the lantern. Preview and tuning stay available.").font(inter(11.5)).color(DIM));
                    } else if stealth {
                        ui.label(RichText::new("Stealth mode is on - the lantern is disabled until you turn it off in Tuning.").font(inter(11.5)).color(GOLD));
                    }
                });
            });
        });
    }

    // -------------------------------------------------------------- quick scenes

    fn led_scenes(&mut self, ui: &mut Ui, snap: &Snapshot, st: &mut Studio, ops: &mut Vec<Op>) {
        let scenes = &snap.led.scenes;
        let live = snap.lantern.active;
        let live_kind = snap.lantern.kind;
        let live_color = snap.lantern.color;
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            card_header(ui, "QUICK SCENES", |ui| {
                ui.label(RichText::new(format!("{} scenes", scenes.len())).font(mono(10.5)).color(DIM));
            });
            if scenes.is_empty() {
                ui.label(RichText::new("No scenes available yet.").font(inter(12.0)).color(DIM));
                return;
            }
            let mut cats: Vec<String> = Vec::new();
            for s in scenes {
                if !cats.iter().any(|c| c == &s.category) {
                    cats.push(s.category.clone());
                }
            }
            if st.cat != "All" && !cats.iter().any(|c| c == &st.cat) {
                st.cat = "All".to_string();
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                if chip(ui, "All", st.cat == "All", primary()).clicked() {
                    st.cat = "All".to_string();
                }
                for c in &cats {
                    if chip(ui, c, st.cat == *c, primary()).clicked() {
                        st.cat = c.clone();
                    }
                }
            });
            let list: Vec<&dewpoint_core::led_scene::LedScene> = scenes.iter().filter(|s| st.cat == "All" || s.category == st.cat).collect();
            let inner_w = ui.available_width();
            let gcols = (((inner_w + 8.0) / (204.0 + 8.0)).floor() as usize).clamp(1, 4);
            let card_w = ((inner_w - 8.0 * (gcols as f32 - 1.0)) / gcols as f32).floor();
            for chunk in list.chunks(gcols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for s in chunk {
                        let lit = live && live_kind == Some(s.kind) && live_color.r == s.color.r && live_color.g == s.color.g && live_color.b == s.color.b;
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, 66.0), Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(s.description.as_str());
                        let hovered = resp.hovered();
                        let p = ui.painter();
                        let cr = CornerRadius::same(14);
                        let (fill, edge) = if lit {
                            (alpha(primary(), 0.10), alpha(primary(), 0.56))
                        } else if hovered {
                            (W_HOVER, W_LINE_HI)
                        } else {
                            (W_SOFT, W_LINE)
                        };
                        p.rect_filled(rect, cr, fill);
                        p.rect_stroke(rect, cr, Stroke::new(if lit { 1.4 } else { 1.0 }, edge), StrokeKind::Inside);
                        focus_ring(p, &resp, 14);
                        let sc = rgb_c(s.color);
                        let dot = egui::pos2(rect.left() + 17.0, rect.top() + 20.0);
                        radial_glow(p, dot, 16.0, sc, 0.30);
                        p.circle_stroke(dot, 8.5, Stroke::new(1.0, alpha(sc, 0.35)));
                        p.circle_filled(dot, 5.0, sc);
                        let name_max = (((rect.width() - 30.0 - 26.0) / 6.7).max(8.0)) as usize;
                        p.text(egui::pos2(rect.left() + 31.0, rect.top() + 19.0), Align2::LEFT_CENTER, short(&s.name, name_max), inter_semi(12.5), if lit { TEXT } else { mix(TEXT, MUTED, 0.12) });
                        p.text(egui::pos2(rect.left() + 31.0, rect.top() + 35.0), Align2::LEFT_CENTER, short(&s.category, 18), inter(10.5), DIM);
                        p.text(egui::pos2(rect.right() - 13.0, rect.top() + 19.0), Align2::RIGHT_CENTER, egui_phosphor::regular::PLAY, icon(11.0), alpha(TEXT, if hovered { 0.75 } else { 0.32 }));
                        let pal = palette_name(snap, s.params.palette.as_deref()).unwrap_or_else(|| s.color.hex());
                        let line = format!("{:.2}x {MIDDOT} {}", s.params.speed, pal);
                        p.text(egui::pos2(rect.left() + 12.0, rect.top() + 53.0), Align2::LEFT_CENTER, short(&line, (((rect.width() - 24.0) / 5.9).max(10.0)) as usize), mono(10.0), MUTED);
                        if resp.clicked() {
                            self.color_draft = Some(s.color);
                            st.hex_for = Some(s.color);
                            ops.push(Op::LanternStartWith { kind: s.kind, color: s.color, params: s.params.clone() });
                        }
                    }
                });
            }
        });
    }

    // -------------------------------------------------------------- effects

    fn led_effects(&mut self, ui: &mut Ui, snap: &Snapshot, ops: &mut Vec<Op>) {
        let active = snap.lantern.active;
        let sel_kind = selected_kind(snap);
        let live_kind = snap.lantern.kind;
        let color = self.color_draft.unwrap_or(snap.led.color);
        let params = snap.led.params.clone();
        let t_ms = (ui.input(|i| i.time) * 1000.0) as u64;
        let tried_list = &snap.stats.counters.lantern_effects;
        let used = LanternKind::ALL.iter().filter(|k| tried_list.iter().any(|e| e == k.id())).count();
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            card_header(ui, "EFFECTS", |ui| {
                ui.label(RichText::new(format!("{used} / {} tried", LanternKind::ALL.len())).font(mono(10.5)).color(DIM));
            });
            let inner_w = ui.available_width();
            let cols = (((inner_w + 8.0) / (148.0 + 8.0)).floor() as usize).clamp(1, 5);
            let tile_w = ((inner_w - 8.0 * (cols as f32 - 1.0)) / cols as f32).floor();
            let tt = t_ms as f32 / 1000.0;
            let pulse = 0.5 + 0.5 * (tt * (std::f32::consts::TAU / 3.4) * params.speed.clamp(0.25, 3.0)).sin();
            for chunk in LanternKind::ALL.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for k in chunk {
                        let f = lantern::frame_with(*k, color, t_ms, LANTERN_SEED, &params);
                        let fc = rgb_c(f.rgb);
                        let tried = tried_list.iter().any(|e| e == k.id());
                        let live = active && live_kind == Some(*k);
                        let preview = sel_kind == *k;
                        let resp = effect_tile(ui, Vec2::new(tile_w, 90.0), *k, fc, TileState { pulse, tried, live, preview });
                        if resp.clicked() && !live {
                            self.color_draft = None;
                            if active {
                                ops.push(Op::LanternStartWith { kind: *k, color, params: params.clone() });
                            } else {
                                ops.push(Op::LanternSelect { kind: *k, color });
                            }
                        }
                    }
                });
            }
        });
    }

    // -------------------------------------------------------------- colour

    fn led_color(&mut self, ui: &mut Ui, snap: &Snapshot, st: &mut Studio, ops: &mut Vec<Op>) {
        let active = snap.lantern.active;
        let kind = selected_kind(snap);
        let color = self.color_draft.unwrap_or(snap.led.color);
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            card_header(ui, "COLOR", |ui| {
                ui.label(RichText::new(hex(rgb_c(color)).to_uppercase()).font(mono(11.0)).color(TEXT));
            });
            ui.collapsing("Colour wheel", |ui| {
                let mut wheel = color;
                if crate::led_ui::color_wheel(ui, &mut wheel, 168.) {
                    st.wheel_dirty = true;
                    self.color_draft = Some(wheel);
                    st.hex_for = None;
                }
                if ui.input(|i| i.pointer.any_released()) && std::mem::take(&mut st.wheel_dirty) && wheel != snap.led.color {
                    self.queue_color(ops, snap, active, kind, wheel);
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(7.0, 7.0);
                for (r, g, b) in COLOR_PRESETS {
                    let pc = Color32::from_rgb(r, g, b);
                    let sel = color.r == r && color.g == g && color.b == b;
                    if crate::led_ui::swatch_button(ui, pc, sel, 26.).on_hover_text(format!("#{:02X}{:02X}{:02X}", r, g, b)).clicked() {
                        let c = Rgb { r, g, b, anim: 1 };
                        st.hex_for = Some(c);
                        self.queue_color(ops, snap, active, kind, c);
                    }
                }
            });
            // Hex field.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                ui.label(RichText::new("HEX").font(inter_semi(11.0)).color(MUTED));
                Frame::new()
                    .fill(field_fill())
                    .stroke(Stroke::new(1.0, glass_border()))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(9, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            ui.label(RichText::new("#").font(mono(12.5)).color(DIM));
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut st.hex_buf)
                                    .font(mono(12.5))
                                    .frame(Frame::NONE)
                                    .desired_width(66.0)
                                    .char_limit(6)
                                    .hint_text("C8F26B")
                                    .text_color(TEXT),
                            );
                            if !resp.has_focus() && st.hex_for != Some(color) {
                                st.hex_buf = format!("{:02X}{:02X}{:02X}", color.r, color.g, color.b);
                                st.hex_for = Some(color);
                            }
                            if resp.changed() {
                                st.hex_for = Some(color);
                                if let Some(c) = parse_hex6(&st.hex_buf) {
                                    if c.r != color.r || c.g != color.g || c.b != color.b {
                                        st.hex_for = Some(c);
                                        self.queue_color(ops, snap, active, kind, c);
                                    }
                                }
                            }
                            if resp.lost_focus() {
                                st.hex_for = None;
                            }
                        });
                    });
                ui.label(RichText::new("6 hex digits").font(inter(11.0)).color(DIM));
            });
            // R / G / B sliders.
            let mut cr = color.r as f64;
            let mut cg = color.g as f64;
            let mut cb = color.b as f64;
            let mut edited = false;
            let mut released = false;
            ui.spacing_mut().item_spacing.y = 6.0;
            for (label, val, col) in [("R", &mut cr, RED), ("G", &mut cg, GREEN), ("B", &mut cb, BLUE)] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).font(mono_bold(11.5)).color(col));
                    slider_style(ui, col);
                    ui.spacing_mut().slider_width = (ui.available_width() - 46.0).max(60.0);
                    let r = ui.add(egui::Slider::new(val, 0.0..=255.0).show_value(false));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}", *val)).font(mono(11.0)).color(MUTED));
                    });
                    if r.changed() {
                        edited = true;
                    }
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        released = true;
                    }
                });
            }
            if edited {
                let c = Rgb { r: cr.round() as u8, g: cg.round() as u8, b: cb.round() as u8, anim: 1 };
                self.color_draft = Some(c);
                st.hex_for = Some(c);
            }
            if released {
                let c = Rgb { r: cr.round() as u8, g: cg.round() as u8, b: cb.round() as u8, anim: 1 };
                st.hex_for = Some(c);
                self.queue_color(ops, snap, active, kind, c);
            }
        });
    }

    // -------------------------------------------------------------- tuning

    fn led_tuning(&mut self, ui: &mut Ui, snap: &Snapshot, st: &mut Studio, ops: &mut Vec<Op>) {
        let connected = self.connected();
        let color = self.color_draft.unwrap_or(snap.led.color);
        let mut p = st.tuning.clone().unwrap_or_else(|| snap.led.params.clone());
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            card_header(ui, "TUNING", |ui| {
                ui.label(RichText::new("live parameters").font(mono(10.5)).color(DIM));
            });

            let mut any_changed = false;
            let mut any_released = false;

            // Speed 0.25..=3.0x
            let mut sf = p.speed as f64;
            let (c, r) = label_slider(ui, "Speed", &format!("{:.2}x", p.speed), secondary(), 0.25..=3.0, &mut sf);
            if c {
                p.speed = (sf as f32).clamp(0.25, 3.0);
                any_changed = true;
            }
            any_released |= r;

            // Intensity 0..=100%
            let mut inf = (p.intensity * 100.0) as f64;
            let (c, r) = label_slider(ui, "Intensity", &format!("{:.0}%", p.intensity * 100.0), iris(), 0.0..=100.0, &mut inf);
            if c {
                p.intensity = ((inf as f32) / 100.0).clamp(0.0, 1.0);
                any_changed = true;
            }
            any_released |= r;

            // Glow brightness 20..=100%
            let mut bf = (p.brightness * 100.0) as f64;
            let (c, r) = label_slider(ui, "Glow brightness", &format!("{:.0}%", p.brightness * 100.0), primary(), 20.0..=100.0, &mut bf);
            if c {
                p.brightness = ((bf as f32) / 100.0).clamp(0.2, 1.0);
                any_changed = true;
            }
            any_released |= r;

            // Palette picker.
            ui.add_space(2.0);
            ui.label(RichText::new("PALETTE").font(inter_semi(11.0)).color(MUTED));
            let mut items: Vec<(Option<String>, String, Vec<Color32>)> = Vec::new();
            items.push((None, "None".to_string(), vec![rgb_c(color)]));
            for pal in &snap.led.palettes {
                let sw: Vec<Color32> = pal.colors.iter().filter_map(|h| parse_hex6(h)).map(rgb_c).collect();
                items.push((Some(pal.id.clone()), pal.name.clone(), sw));
            }
            let inner_w = ui.available_width();
            let pcols = (((inner_w + 8.0) / (96.0 + 8.0)).floor() as usize).clamp(2, 4);
            let pw = ((inner_w - 8.0 * (pcols as f32 - 1.0)) / pcols as f32).floor();
            let mut chosen: Option<Option<String>> = None;
            let current_pal = p.palette.clone();
            for chunk in items.chunks(pcols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for (pid, name, sw) in chunk {
                        let selected = current_pal.as_deref() == pid.as_deref();
                        if palette_tile(ui, pw, name, sw, selected, iris()).clicked() {
                            chosen = Some(pid.clone());
                        }
                    }
                });
            }

            if any_changed {
                st.tuning = Some(p.clone());
            }
            if let Some(new_pal) = chosen {
                p.palette = new_pal;
                let norm = p.normalized();
                ops.push(Op::SetLedParams { params: norm.clone() });
                st.tuning = Some(norm.clone());
                st.tuning_sent = Some(norm);
            } else if any_released {
                let norm = p.normalized();
                ops.push(Op::SetLedParams { params: norm.clone() });
                st.tuning = Some(norm.clone());
                st.tuning_sent = Some(norm);
            }

            // Device controls.
            ui.add_space(2.0);
            soft_well().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                let dev_b = snap.led.brightness;
                let has_dev = dev_b > 0;
                let mut b = self.brightness_draft.unwrap_or(dev_b).clamp(38, 255);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Device brightness").font(inter(12.5)).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let btxt = if has_dev { format!("{} / 255", b) } else { "-- / 255".to_string() };
                        ui.label(RichText::new(btxt).font(mono(11.5)).color(TEXT));
                    });
                });
                let mut bfv = b as f64;
                let mut b_changed = false;
                let mut b_released = false;
                let bw = ui.available_width();
                ui.scope(|ui| {
                    slider_style(ui, secondary());
                    ui.spacing_mut().slider_width = (bw - 4.0).max(60.0);
                    let r = ui.add_enabled(connected && has_dev, egui::Slider::new(&mut bfv, 38.0..=255.0).show_value(false));
                    if r.changed() {
                        b_changed = true;
                    }
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        b_released = true;
                    }
                });
                b = bfv.round().clamp(38.0, 255.0) as u8;
                if b_changed {
                    self.brightness_draft = Some(b);
                }
                if b_released {
                    self.brightness_draft = Some(b);
                    ops.push(Op::SetBrightness { value: b });
                }
                if let Some(v) = self.brightness_draft {
                    if v == dev_b {
                        self.brightness_draft = None;
                    }
                }
                ui.add_space(2.0);
                divider(ui);
                ui.add_space(2.0);
                let mut st_on = snap.led.stealth;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new("Stealth mode").font(inter_med(12.5)).color(TEXT));
                        ui.label(RichText::new("Turns off every LED and the lantern.").font(inter(11.0)).color(DIM));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_enabled_ui(connected, |ui| {
                            if toggle(ui, &mut st_on).changed() {
                                ops.push(Op::SetStealth { on: st_on });
                            }
                        });
                    });
                });
                if !connected {
                    ui.label(RichText::new("Connect a device to adjust brightness and stealth mode.").font(inter(11.0)).color(DIM));
                }
            });
        });
    }

    // -------------------------------------------------------------- shows

    fn led_shows(ui: &mut Ui, snap: &Snapshot, st: &mut Studio, ops: &mut Vec<Op>) {
        let active_show: Option<&str> = snap.led.active_show.as_deref();
        let progress = (snap.led.show_progress as f32).clamp(0.0, 1.0);
        let connected = snap.connection.status == dewpoint_core::snapshot::ConnStatus::Connected && snap.device.is_some();
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            card_header(ui, "SHOWS", |ui| {
                if button_sized(ui, &format!("{}  New show", egui_phosphor::regular::PLUS), Btn::Soft, 0.0, 28.0).clicked() {
                    st.show = Some(ShowDraft::new());
                }
            });

            if let Some(mut ed) = st.show.take() {
                let close = show_editor_ui(ui, snap, &mut ed, ops);
                if !close {
                    st.show = Some(ed);
                }
            }

            if active_show.is_some() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}  Playing show", egui_phosphor::regular::PLAY)).font(inter_med(12.0)).color(primary()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}%", progress * 100.0)).font(mono(11.0)).color(TEXT));
                    });
                });
                progress_bar(ui, progress, primary(), 6.0);
            }

            if snap.led.shows.is_empty() {
                ui.label(RichText::new("No shows yet. Tap New show to build your first light show.").font(inter(12.0)).color(DIM));
                return;
            }
            for show in &snap.led.shows {
                let is_active = active_show == Some(show.id.as_str());
                soft_well().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(RichText::new(short(&show.name, 16)).font(inter_med(13.0)).color(if is_active { primary() } else { TEXT }))
                                    .on_hover_text(show.name.as_str());
                                if show.builtin {
                                    pill(ui, "BUILTIN", secondary(), alpha(secondary(), 0.13));
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    RichText::new(format!("{} steps {MIDDOT} {}", show.steps.len(), fmt_secs(show.duration_s())))
                                        .font(mono(10.5))
                                        .color(DIM),
                                );
                                if is_active {
                                    pill(ui, "PLAYING", primary(), alpha(primary(), 0.16));
                                }
                            });
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if is_active {
                                if button_sized(ui, &format!("{} Stop", egui_phosphor::regular::STOP), Btn::Danger, 0.0, 28.0).clicked() {
                                    ops.push(Op::StopLedShow);
                                }
                            } else {
                                ui.add_enabled_ui(connected, |ui| {
                                    if button_sized(ui, &format!("{} Run", egui_phosphor::regular::PLAY), Btn::Primary, 0.0, 28.0).clicked() {
                                        ops.push(Op::RunLedShow { id: show.id.clone() });
                                    }
                                });
                            }
                            if !show.builtin {
                                if icon_btn(ui, egui_phosphor::regular::TRASH, RED, "Delete show") {
                                    ops.push(Op::DeleteLedShow { id: show.id.clone() });
                                    if st.show.as_ref().map(|e| e.id == show.id).unwrap_or(false) {
                                        st.show = None;
                                    }
                                }
                                if icon_btn(ui, egui_phosphor::regular::PENCIL_SIMPLE, MUTED, "Edit show") {
                                    st.show = Some(ShowDraft::from_show(show));
                                }
                            }
                        });
                    });
                });
            }
        });
    }

    // -------------------------------------------------------------- automation

    fn led_automation(ui: &mut Ui, snap: &Snapshot, st: &mut Studio, ops: &mut Vec<Op>) {
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            card_header(ui, "AUTOMATION", |ui| {
                ui.label(RichText::new("hands-free glow").font(mono(10.5)).color(DIM));
            });

            // Session glow.
            soft_well().show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut auto = snap.led.auto_session_led;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new("Session glow").font(inter_med(12.5)).color(TEXT));
                        ui.label(RichText::new("Light the lantern automatically while a session runs.").font(inter(11.0)).color(DIM));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if toggle(ui, &mut auto).changed() {
                            ops.push(Op::SetAutoSessionLed { on: auto });
                        }
                    });
                });
            });

            // Current schedule summary.
            {
                let s = &snap.led.schedule;
                if s.enabled {
                    let summary = format!(
                        "Schedule on {MIDDOT} {} to {} {MIDDOT} {} {MIDDOT} {}",
                        s.start_hm,
                        s.end_hm,
                        s.kind.name(),
                        s.color.hex().to_uppercase()
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(egui_phosphor::regular::CALENDAR_BLANK).font(icon(13.0)).color(iris()));
                        ui.label(RichText::new(summary).font(inter(12.0)).color(TEXT));
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(egui_phosphor::regular::CALENDAR_BLANK).font(icon(13.0)).color(DIM));
                        ui.label(RichText::new("No schedule active - the lantern stays fully manual.").font(inter(12.0)).color(DIM));
                    });
                }
            }

            // Schedule editor.
            soft_well().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Schedule").font(inter_med(12.5)).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut en = st.sched.enabled;
                        if toggle(ui, &mut en).changed() {
                            st.sched.enabled = en;
                            st.sched_dirty = true;
                            if valid_hm(&st.sched.start_hm) && valid_hm(&st.sched.end_hm) {
                                let sched = LedSchedule {
                                    enabled: en,
                                    start_hm: st.sched.start_hm.trim().to_string(),
                                    end_hm: st.sched.end_hm.trim().to_string(),
                                    kind: st.sched.kind,
                                    color: st.sched.color,
                                    params: snap.led.params.clone(),
                                };
                                ops.push(Op::SetLedSchedule { schedule: sched.clone() });
                                st.sched_await = Some(sched);
                                st.sched.error = None;
                            } else {
                                st.sched.error = Some("Fix the start and end times, then tap Apply schedule.".to_string());
                            }
                        }
                        ui.label(RichText::new(if st.sched.enabled { "Enabled" } else { "Paused" }).font(inter(11.0)).color(if st.sched.enabled { primary() } else { DIM }));
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    ui.label(RichText::new("From").font(inter(12.0)).color(MUTED));
                    let r1 = ui.add(
                        egui::TextEdit::singleline(&mut st.sched.start_hm)
                            .font(mono(12.5))
                            .desired_width(56.0)
                            .char_limit(5)
                            .hint_text("18:00")
                            .text_color(TEXT),
                    );
                    ui.label(RichText::new("to").font(inter(12.0)).color(MUTED));
                    let r2 = ui.add(
                        egui::TextEdit::singleline(&mut st.sched.end_hm)
                            .font(mono(12.5))
                            .desired_width(56.0)
                            .char_limit(5)
                            .hint_text("23:00")
                            .text_color(TEXT),
                    );
                    if r1.changed() || r2.changed() {
                        st.sched_dirty = true;
                        st.sched.error = None;
                    }
                    ui.label(RichText::new("24h HH:MM").font(inter(10.5)).color(DIM));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                    ui.label(RichText::new("Look").font(inter(12.0)).color(MUTED));
                    ComboBox::from_id_salt("led_sched_effect").selected_text(st.sched.kind.name()).width(118.0).show_ui(ui, |ui| {
                        for k in LanternKind::ALL {
                            if ui.selectable_value(&mut st.sched.kind, k, k.name()).changed() {
                                st.sched_dirty = true;
                            }
                        }
                    });
                    let mut rgb = [st.sched.color.r, st.sched.color.g, st.sched.color.b];
                    if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                        st.sched.color = Rgb { r: rgb[0], g: rgb[1], b: rgb[2], anim: 1 };
                        st.sched_dirty = true;
                    }
                    ui.label(RichText::new(hex(Color32::from_rgb(rgb[0], rgb[1], rgb[2])).to_uppercase()).font(mono(11.0)).color(MUTED));
                });
                if let Some(err) = &st.sched.error {
                    ui.label(RichText::new(err.as_str()).font(inter(11.5)).color(RED));
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let ok = valid_hm(&st.sched.start_hm) && valid_hm(&st.sched.end_hm);
                    let mut apply_clicked = false;
                    if button_sized(ui, &format!("{}  Apply schedule", egui_phosphor::regular::CHECK), Btn::Violet, 0.0, 32.0).clicked() {
                        apply_clicked = true;
                    }
                    if button_sized(ui, "Clear", Btn::Ghost, 0.0, 32.0).clicked() {
                        let mut cleared = snap.led.schedule.clone();
                        cleared.enabled = false;
                        ops.push(Op::SetLedSchedule { schedule: cleared.clone() });
                        st.sched.enabled = false;
                        st.sched_dirty = true;
                        st.sched_await = Some(cleared);
                        st.sched.error = None;
                    }
                    if apply_clicked {
                        if ok {
                            let sched = LedSchedule {
                                enabled: st.sched.enabled,
                                start_hm: st.sched.start_hm.trim().to_string(),
                                end_hm: st.sched.end_hm.trim().to_string(),
                                kind: st.sched.kind,
                                color: st.sched.color,
                                params: snap.led.params.clone(),
                            };
                            ops.push(Op::SetLedSchedule { schedule: sched.clone() });
                            st.sched_dirty = true;
                            st.sched_await = Some(sched);
                            st.sched.error = None;
                        } else {
                            st.sched.error = Some("Use 24-hour HH:MM times, for example 18:00 and 23:00.".to_string());
                        }
                    }
                });
            });
        });
    }
}

// ------------------------------------------------------------------ show editor

fn show_editor_ui(ui: &mut Ui, snap: &Snapshot, ed: &mut ShowDraft, ops: &mut Vec<Op>) -> bool {
    let mut close = false;
    let mut remove: Option<usize> = None;
    let mut move_up: Option<usize> = None;
    let mut move_down: Option<usize> = None;
    let mut add = false;
    let mut save = false;
    let mut cancel = false;
    let palettes = &snap.led.palettes;
    let step_count = ed.steps.len();

    soft_well().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(egui_phosphor::regular::MAGIC_WAND).font(icon(13.0)).color(primary()));
            ui.label(RichText::new(if ed.id.is_empty() { "NEW SHOW" } else { "EDIT SHOW" }).font(inter_semi(11.5)).color(primary()));
        });
        ui.add(
            egui::TextEdit::singleline(&mut ed.name)
                .font(inter_med(13.5))
                .desired_width(ui.available_width())
                .char_limit(40)
                .hint_text("Show name")
                .text_color(TEXT),
        );
        ui.horizontal(|ui| {
            ui.label(RichText::new("Loop forever").font(inter(12.5)).color(TEXT));
            ui.label(RichText::new("repeat until stopped").font(inter(11.0)).color(DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut lp = ed.loop_forever;
                if toggle(ui, &mut lp).changed() {
                    ed.loop_forever = lp;
                }
            });
        });
        divider(ui);

        for (i, step) in ed.steps.iter_mut().enumerate() {
            Frame::new()
                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 6))
                .stroke(Stroke::new(1.0, W_LINE))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("STEP {}", i + 1)).font(mono_bold(10.5)).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.add_enabled_ui(step_count > 1, |ui| {
                                if icon_btn(ui, egui_phosphor::regular::TRASH, RED, "Remove step") {
                                    remove = Some(i);
                                }
                            });
                            ui.add_enabled_ui(i + 1 < step_count, |ui| {
                                if icon_btn(ui, egui_phosphor::regular::ARROW_DOWN, MUTED, "Move down") {
                                    move_down = Some(i);
                                }
                            });
                            ui.add_enabled_ui(i > 0, |ui| {
                                if icon_btn(ui, egui_phosphor::regular::ARROW_UP, MUTED, "Move up") {
                                    move_up = Some(i);
                                }
                            });
                        });
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        ComboBox::from_id_salt(("led_step_effect", i)).selected_text(step.effect.name()).width(124.0).show_ui(ui, |ui| {
                            for k in LanternKind::ALL {
                                ui.selectable_value(&mut step.effect, k, k.name());
                            }
                        });
                        let mut rgb = [step.color.r, step.color.g, step.color.b];
                        if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).on_hover_text("Step colour").changed() {
                            step.color = Rgb { r: rgb[0], g: rgb[1], b: rgb[2], anim: 1 };
                        }
                        ComboBox::from_id_salt(("led_step_palette", i))
                            .selected_text(palette_name(snap, step.palette.as_deref()).unwrap_or_else(|| "No palette".to_string()))
                            .width(104.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut step.palette, None, "No palette");
                                for pal in palettes {
                                    ui.selectable_value(&mut step.palette, Some(pal.id.clone()), pal.name.as_str());
                                }
                            });
                        ui.scope(|ui| {
                            slider_style(ui, secondary());
                            ui.spacing_mut().slider_width = 78.0;
                            ui.add(egui::Slider::new(&mut step.hold_s, 0.3..=30.0).suffix("s").max_decimals(1).step_by(0.1));
                        });
                    });
                });
        }

        if let Some(i) = remove {
            if step_count > 1 && i < ed.steps.len() {
                ed.steps.remove(i);
            }
        }
        if let Some(i) = move_up {
            if i > 0 && i < ed.steps.len() {
                ed.steps.swap(i - 1, i);
            }
        }
        if let Some(i) = move_down {
            if i + 1 < ed.steps.len() {
                ed.steps.swap(i, i + 1);
            }
        }

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_enabled_ui(ed.steps.len() < MAX_SHOW_STEPS, |ui| {
                if button_sized(ui, &format!("{}  Add step", egui_phosphor::regular::PLUS), Btn::Soft, 0.0, 30.0).clicked() {
                    add = true;
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if button_sized(ui, "Save show", Btn::Primary, 0.0, 30.0).clicked() {
                    save = true;
                }
                if button_sized(ui, "Cancel", Btn::Ghost, 0.0, 30.0).clicked() {
                    cancel = true;
                }
            });
        });
        if let Some(err) = &ed.error {
            ui.label(RichText::new(err.as_str()).font(inter(11.5)).color(RED));
        }
    });

    if add {
        ed.steps.push(StepDraft::default());
        ed.error = None;
    }
    if cancel {
        return true;
    }
    if save {
        let name = ed.name.trim().to_string();
        if name.is_empty() {
            ed.error = Some("Give the show a name first.".to_string());
        } else if ed.steps.is_empty() {
            ed.error = Some("Add at least one step.".to_string());
        } else {
            let show = LedShow {
                id: ed.id.clone(),
                name,
                description: ed.description.trim().to_string(),
                steps: ed
                    .steps
                    .iter()
                    .map(|s| LedStep {
                        effect: s.effect,
                        color: s.color,
                        palette: s.palette.clone(),
                        speed: s.speed,
                        intensity: s.intensity,
                        hold_s: s.hold_s.clamp(0.3, 30.0),
                    })
                    .collect(),
                loop_forever: ed.loop_forever,
                builtin: false,
                tags: Vec::new(),
                created_at: String::new(),
            };
            if show.duration_s() > 600.0 {
                ed.error = Some("Trim the show to 10 minutes or less.".into());
                return false;
            }
            ops.push(Op::SaveLedShow { show });
            close = true;
        }
    }
    close
}

trait RgbExt {
    fn to_color(&self) -> Color32;
}

impl RgbExt for Rgb {
    fn to_color(&self) -> Color32 {
        Color32::from_rgb(self.r, self.g, self.b)
    }
}
