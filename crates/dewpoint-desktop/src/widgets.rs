use crate::theme::*;
use dewpoint_core::scoring::TracePoint;
use eframe::egui::epaint::PathStroke;
use eframe::egui::{self, Align2, Color32, CornerRadius, CursorIcon, FontId, Frame, Margin, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

const CARD_RADIUS: u8 = 24;

// ------------------------------------------------------------------ glass primitives

fn wa(a: f32) -> Color32 {
    alpha(Color32::WHITE, a)
}

fn surface_light(rect: Rect, radius: f32, strength: f32, rim: bool) -> Shape {
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    if r <= 0.0 || !rect.is_finite() {
        return Shape::Noop;
    }
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices(20);
    mesh.reserve_triangles(18);
    let h = (rect.height() * 0.5).min(88.0);
    let mut row = |y: f32, left: f32, right: f32| {
        let inset = r - (r * r - (r - y).max(0.0).powi(2)).max(0.0).sqrt();
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(rect.left_top() + Vec2::new(inset, y), wa(left));
        mesh.colored_vertex(rect.right_top() + Vec2::new(-inset, y), wa(right));
        if i > 0 {
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i - 1, i, i + 1);
        }
    };
    let edge = if rim { 1.0 } else { 0.0 };
    if rim {
        row(0.0, 0.26, 0.025);
    }
    for step in 0..=8 {
        let t = step as f32 / 8.0;
        let y = edge + (h - edge) * t * t;
        let a = strength * (1.0 - y / h).powi(2);
        row(y, a, if rim { a * 0.35 } else { a });
    }
    Shape::mesh(mesh)
}

pub(crate) fn sheen(p: &Painter, rect: Rect, radius: u8, a: f32) {
    p.add(surface_light(rect, radius as f32, a, false));
}

pub(crate) fn focus_ring(p: &Painter, response: &Response, radius: u8) {
    if response.has_focus() {
        p.rect_stroke(response.rect.expand(3.0), radius + 3, Stroke::new(1.5, secondary()), StrokeKind::Inside);
    }
}

pub fn glass(pad: i8) -> Frame {
    Frame::new()
        .fill(glass_fill())
        .stroke(Stroke::new(1.0, glass_border()))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(pad))
        .shadow(glass_shadow())
}

pub fn glass_tint(pad: i8, tint: Color32) -> Frame {
    glass(pad)
        .fill(mix(glass_fill(), alpha(tint, 0.18), 0.44))
        .stroke(Stroke::new(1.0, alpha(mix(tint, TEXT, 0.22), 0.32)))
}

fn highlight(rect: Rect) -> Shape {
    surface_light(rect.shrink(1.0), CARD_RADIUS as f32 - 1.0, 0.078, true)
}

pub fn glass_highlight(p: &Painter, rect: Rect) {
    p.add(highlight(rect));
}

pub(crate) fn show_glass(ui: &mut Ui, frame: Frame, content: impl FnOnce(&mut Ui)) {
    let mut panel = frame.begin(ui);
    let light = ui.painter().add(Shape::Noop);
    content(&mut panel.content_ui);
    let rect = panel.end(ui).rect;
    if ui.is_rect_visible(rect) {
        ui.painter().set(light, highlight(rect));
    }
}

pub(crate) fn slider_style(ui: &mut Ui, color: Color32) {
    ui.spacing_mut().interact_size.y = 24.0;
    let v = ui.visuals_mut();
    v.selection.bg_fill = alpha(color, 0.85);
    let w = &mut v.widgets;
    w.inactive.bg_fill = wa(0.14);
    w.inactive.corner_radius = CornerRadius::same(3);
    w.inactive.fg_stroke = Stroke::new(2.0, TEXT);
    w.hovered.bg_fill = color;
    w.hovered.fg_stroke = Stroke::new(2.0, TEXT);
    w.active.bg_fill = TEXT;
    w.active.fg_stroke = Stroke::new(2.0, color);
}

/// Standard frosted glass card (delegates to `glass`).
pub fn card(pad: i8) -> Frame {
    glass(pad)
}

/// Flat tinted tile with caller-supplied fill / stroke / radius (no shadow).
pub fn card_flat(pad: i8, fill: Color32, stroke: Color32, radius: u8) -> Frame {
    Frame::new().fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(CornerRadius::same(radius)).inner_margin(Margin::same(pad))
}

// ------------------------------------------------------------------ pills, buttons, chips

/// Non-interactive glass capsule label.
pub fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let font = inter_med(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), fg);
    let size = Vec2::new(galley.size().x + 20.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    let cr = CornerRadius::same(12);
    p.rect_filled(rect, cr, bg);
    sheen(p, rect.shrink(0.5), 11, 0.06);
    p.rect_stroke(rect.shrink(0.5), cr, Stroke::new(1.0, wa(0.10)), StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Btn {
    Primary,
    Dark,
    Soft,
    Outline(Color32),
    Ghost,
    Danger,
    Success,
    Violet,
    VioletFill,
}

pub fn button(ui: &mut Ui, label: &str, kind: Btn, min_w: f32) -> Response {
    button_sized(ui, label, kind, min_w, 40.0)
}

pub fn button_sized(ui: &mut Ui, label: &str, kind: Btn, min_w: f32, height: f32) -> Response {
    let enabled = ui.is_enabled();
    let font = inter_semi(if height < 34.0 { 12.5 } else { 13.5 });
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, TEXT);
    let padding = if height < 34.0 { 26.0 } else { 36.0 };
    let size = Vec2::new((galley.size().x + padding).max(min_w), height);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (r, resp) = ui.allocate_exact_size(size, sense);
    let resp = if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp };
    let hovered = enabled && resp.hovered();
    let pressed = enabled && resp.is_pointer_button_down_on();
    let p = ui.painter();
    let rad = (height * 0.5).round().clamp(6.0, 128.0) as u8;
    let (fill, edge, label_color, gloss) = if !enabled {
        (wa(0.06), glass_border(), MUTED, 0.0)
    } else {
        match kind {
            Btn::Primary | Btn::VioletFill => {
                let (base, bright) = if kind == Btn::Primary { (primary(), primary_hi()) } else { (iris(), iris_hi()) };
                let fill = if pressed { mix(base, base_bg(), 0.12) } else if hovered { bright } else { base };
                if !pressed {
                    let shadow = egui::Shadow {
                        offset: [0, 3], blur: 12, spread: 0,
                        color: alpha(base, if hovered { 0.22 } else { 0.11 }),
                    };
                    p.add(shadow.as_shape(r, rad));
                }
                (fill, wa(0.36), INK, 0.22)
            }
            Btn::Dark | Btn::Soft => {
                let fill = if pressed { field_fill() } else if hovered { wa(0.16) } else if kind == Btn::Soft { glass_fill_hi() } else { glass_fill() };
                (fill, if hovered { wa(0.32) } else { glass_border() }, TEXT, 0.065)
            }
            Btn::Outline(_) | Btn::Danger | Btn::Success | Btn::Violet => {
                let c = match kind {
                    Btn::Outline(c) => c,
                    Btn::Danger => RED,
                    Btn::Success => GREEN,
                    _ => iris(),
                };
                let fill = alpha(c, if pressed { 0.22 } else if hovered { 0.15 } else { 0.08 });
                let fg = mix(c, TEXT, if hovered { 0.38 } else { 0.18 });
                (fill, alpha(c, if hovered { 0.76 } else { 0.40 }), fg, 0.045)
            }
            Btn::Ghost => (if hovered { glass_fill_hi() } else { Color32::TRANSPARENT }, Color32::TRANSPARENT, if hovered { TEXT } else { MUTED }, 0.0),
        }
    };
    p.rect_filled(r, rad, fill);
    if gloss > 0.0 && !pressed {
        sheen(p, r.shrink(1.0), rad - 1, gloss);
    }
    p.rect_stroke(r, rad, Stroke::new(1.0, edge), StrokeKind::Inside);
    focus_ring(p, &resp, rad);
    let sink = if pressed { Vec2::new(0.0, 0.5) } else { Vec2::ZERO };
    p.galley_with_override_text_color(r.center() - galley.size() / 2.0 + sink, galley, label_color);
    resp
}

/// Glass capsule filter chip. Selected = accent-tinted glass with accent edge; unselected = faint white glass.
pub fn chip(ui: &mut Ui, label: &str, selected: bool, accent: Color32) -> Response {
    let font = inter_med(12.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT);
    let size = Vec2::new(galley.size().x + 28.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();
    let cr = CornerRadius::same(15);
    let (bg, fg, stroke, sheen_a) = if selected {
        if hovered {
            (alpha(accent, 0.22), mix(accent, Color32::WHITE, 0.44), alpha(accent, 0.86), 0.09)
        } else {
            (alpha(accent, 0.13), mix(accent, Color32::WHITE, 0.30), alpha(accent, 0.52), 0.055)
        }
    } else if hovered {
        (wa(0.11), TEXT, wa(0.20), 0.06)
    } else {
        (wa(0.05), MUTED, wa(0.10), 0.04)
    };
    focus_ring(p, &resp, 15);
    p.rect_filled(rect, cr, bg);
    sheen(p, rect.shrink(0.5), 14, sheen_a);
    p.rect_stroke(rect.shrink(0.5), cr, Stroke::new(1.0, stroke), StrokeKind::Inside);
    let g = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, fg);
    resp
}

/// iOS-style glass switch: frosted track that lights acid-lime, white knob with a soft shadow.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::click());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let enabled = ui.is_enabled();
    let t = ui.ctx().animate_bool(resp.id, *on);
    let hovered = resp.hovered();
    let p = ui.painter();
    let cr = CornerRadius::same(12);
    let off = if hovered { Color32::from_rgba_unmultiplied(255, 255, 255, 44) } else { Color32::from_rgba_unmultiplied(255, 255, 255, 34) };
    focus_ring(p, &resp, 12);
    p.rect_filled(rect, cr, mix(off, primary(), t));
    sheen(p, rect.shrink(0.5), 11, 0.07 + 0.10 * t);
    p.rect_stroke(rect.shrink(0.5), cr, Stroke::new(1.0, mix(wa(0.14), alpha(mix(primary(), Color32::WHITE, 0.3), 0.55), t)), StrokeKind::Inside);
    let knob_x = egui::lerp((rect.left() + 12.0)..=(rect.right() - 12.0), t);
    let knob = egui::pos2(knob_x, rect.center().y);
    p.circle_filled(knob + Vec2::new(0.0, 1.2), 8.8, Color32::from_black_alpha((64.0 + 28.0 * t) as u8));
    p.circle_filled(knob, 8.4, if enabled { Color32::from_rgb(250, 250, 253) } else { Color32::from_rgb(198, 200, 214) });
    resp
}

pub fn progress_bar(ui: &mut Ui, frac: f32, color: Color32, height: f32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let p = ui.painter();
    let h = rect.height();
    let radius = CornerRadius::same((h * 0.5).round().clamp(1.0, 255.0) as u8);
    p.rect_filled(rect, radius, Color32::from_rgba_unmultiplied(255, 255, 255, 26));
    p.rect_stroke(rect, radius, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 12)), StrokeKind::Inside);
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        let w = (rect.width() * f).max(h).min(rect.width());
        let fill = Rect::from_min_size(rect.min, Vec2::new(w, h));
        p.rect_filled(fill, radius, color);
    }
}

pub fn icon_tile(ui: &mut Ui, glyph: &str, bg: Color32, fg: Color32, size: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let r = (size * 0.31).round().clamp(4.0, 255.0) as u8;
    let cr = CornerRadius::same(r);
    p.rect_filled(rect, cr, bg);
    sheen(p, rect.shrink(0.5), r.saturating_sub(1), 0.08);
    p.rect_stroke(rect.shrink(0.5), cr, Stroke::new(1.0, wa(0.16)), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::new(size * 0.48, egui::FontFamily::Name("phosphor".into())), fg);
    rect
}

pub fn icon_at(ui: &Ui, pos: Pos2, align: Align2, glyph: &str, size: f32, color: Color32) {
    ui.painter().text(pos, align, glyph, icon(size), color);
}

pub fn dot(p: &Painter, pos: Pos2, r: f32, color: Color32) {
    p.circle_filled(pos, r, color);
}

// ------------------------------------------------------------------ glow + aurora

pub fn radial_glow(p: &Painter, center: Pos2, radius: f32, color: Color32, max_alpha: f32) {
    if radius <= 1.0 || max_alpha <= 0.002 || !p.clip_rect().intersects(Rect::from_center_size(center, Vec2::splat(radius * 2.0))) {
        return;
    }
    let mut mesh = egui::Mesh::default();
    let steps = if radius > 48.0 { 12 } else { 5 };
    let sides = if radius > 48.0 { 40 } else { 16 };
    mesh.reserve_vertices((sides * steps + 1) as usize);
    mesh.reserve_triangles((sides * (2 * steps - 1)) as usize);
    mesh.colored_vertex(center, alpha(color, max_alpha));
    for j in 0..sides {
        let dir = Vec2::angled(std::f32::consts::TAU * j as f32 / sides as f32);
        let a = 1 + j * steps;
        let b = 1 + ((j + 1) % sides) * steps;
        mesh.add_triangle(0, a, b);
        for i in 0..steps {
            let t = (i + 1) as f32 / steps as f32;
            let opacity = max_alpha * (1.0 - t * t).powi(3);
            mesh.colored_vertex(center + dir * (radius * t), alpha(color, opacity));
            if i > 0 {
                mesh.add_triangle(a + i - 1, a + i, b + i - 1);
                mesh.add_triangle(b + i - 1, b + i, a + i);
            }
        }
    }
    p.add(Shape::mesh(mesh));
}

/// Calm gradient wallpaper rendered as one interpolated mesh (band-free): a deep indigo ink
/// base (#06060C to #0B0A16) plus three large, low-saturation gaussian blooms evaluated per
/// vertex, so the frosted glass panels stay the brightest, most saturated surfaces on screen.
pub fn background_glow(p: &Painter, rect: Rect) {
    let w = rect.width();
    let h = rect.height();
    if w < 40.0 || h < 40.0 {
        return;
    }
    struct Bloom {
        u: f32,
        v: f32,
        r: f32,
        c: [f32; 3],
        s: f32,
    }
    fn rgb(c: Color32) -> [f32; 3] {
        let [r, g, b, _] = c.to_srgba_unmultiplied();
        [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
    }
    let theme = active_theme();
    let blooms = [
        // Gentle violet-blue bloom, upper-left.
        Bloom { u: 0.18, v: 0.00, r: 0.79, c: rgb(theme.blooms[0]), s: 0.21 },
        // Cool teal bloom, lower-right.
        Bloom { u: 0.98, v: 0.78, r: 0.80, c: rgb(theme.blooms[1]), s: 0.13 },
        // Orchid light, upper-right.
        Bloom { u: 0.73, v: 0.00, r: 0.68, c: rgb(theme.blooms[2]), s: 0.12 },
    ];
    let base_top = rgb(base_bg());
    let base_bot = rgb(base_bottom());
    let min_side = w.min(h).max(300.0);
    let cols = 64usize;
    let rows = 40usize;
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices((cols + 1) * (rows + 1));
    mesh.reserve_triangles(cols * rows * 2);
    for j in 0..=rows {
        let v = j as f32 / rows as f32;
        for i in 0..=cols {
            let u = i as f32 / cols as f32;
            let mut c = [
                base_top[0] + (base_bot[0] - base_top[0]) * v,
                base_top[1] + (base_bot[1] - base_top[1]) * v,
                base_top[2] + (base_bot[2] - base_top[2]) * v,
            ];
            for b in &blooms {
                let dx = (u - b.u) * w / (b.r * min_side);
                let dy = (v - b.v) * h / (b.r * min_side);
                let d2 = dx * dx + dy * dy;
                if d2 > 9.0 {
                    continue;
                }
                let t = b.s * (-(d2 * 2.5)).exp();
                c[0] += (b.c[0] - c[0]) * t;
                c[1] += (b.c[1] - c[1]) * t;
                c[2] += (b.c[2] - c[2]) * t;
            }
            let col = Color32::from_rgb(
                (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            );
            mesh.colored_vertex(egui::pos2(rect.left() + u * w, rect.top() + v * h), col);
        }
    }
    let stride = (cols + 1) as u32;
    for j in 0..rows as u32 {
        for i in 0..cols as u32 {
            let a = j * stride + i;
            let b = a + 1;
            let c = a + stride;
            let d = c + 1;
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(b, d, c);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}

pub fn fill_under(p: &Painter, pts: &[Pos2], baseline: f32, top: Color32, bottom: Color32) {
    if pts.len() < 2 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for (i, pt) in pts.iter().enumerate() {
        let y = pt.y.min(baseline);
        mesh.colored_vertex(egui::pos2(pt.x, y), top);
        mesh.colored_vertex(egui::pos2(pt.x, baseline), bottom);
        if i > 0 {
            let b = (i * 2) as u32;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// Dashed polyline made of short segments from a to b, dash length `dash`, gap `gap`.
fn dashed_polyline(p: &Painter, pts: &[Pos2], dash: f32, gap: f32, stroke: Stroke) {
    let mut carry = 0.0_f32;
    let mut drawing = true;
    for seg in pts.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let d = b - a;
        let len = d.length();
        if len <= 0.0001 {
            continue;
        }
        let dir = d / len;
        let mut pos = 0.0_f32;
        while pos < len - 0.0001 {
            let cycle = if drawing { dash } else { gap };
            let remain = (cycle - carry).max(0.0001);
            let step = remain.min(len - pos);
            if drawing {
                p.line_segment([a + dir * pos, a + dir * (pos + step)], stroke);
            }
            pos += step;
            carry += step;
            if carry >= cycle - 0.0001 {
                carry = 0.0;
                drawing = !drawing;
            }
        }
    }
}

pub fn fmt_temp(f: f64) -> String {
    format!("{:.0}°F", f)
}

pub fn fmt_temp_c(f: f64) -> String {
    format!("{:.0}°C", (f - 32.0) * 5.0 / 9.0)
}

pub fn fmt_secs(s: f64) -> String {
    let s = s.max(0.0).round() as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn short_time(ts: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(ts) {
        Ok(d) => d.format("%b %d · %H:%M").to_string(),
        Err(_) => ts.chars().take(16).collect(),
    }
}

pub fn day_label(ts: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(ts) {
        Ok(d) => d.format("%b %d").to_string(),
        Err(_) => ts.chars().take(10).collect(),
    }
}

// ------------------------------------------------------------------ gauge

pub struct GaugeStyle {
    pub min_f: f64,
    pub max_f: f64,
    pub accent: Color32,
}

/// 270-degree chamber temperature gauge on a glass lens. Height suggestion: 300px.
pub fn paint_gauge(p: &Painter, rect: Rect, temp_f: f64, target_f: f64, active: bool, connected: bool) {
    let gs = GaugeStyle { min_f: 400.0, max_f: 640.0, accent: primary() };
    let w = rect.width();
    let h = rect.height();
    let center = egui::pos2(rect.center().x, rect.top() + h * 0.55);
    let radius = (w * 0.34).min(h * 0.45);
    let start_deg = 135.0_f32;
    let sweep_deg = 270.0_f32;
    let track_w = 9.0_f32;
    let half = track_w * 0.5;
    let ang = |t: f32| -> f32 { (start_deg + sweep_deg * t).to_radians() };
    let pos = |t: f32, r: f32| -> Pos2 { center + Vec2::new(ang(t).cos(), ang(t).sin()) * r };
    let frac = |v: f64| -> f32 { ((v - gs.min_f) / (gs.max_f - gs.min_f)).clamp(0.0, 1.0) as f32 };
    let temp_t = frac(temp_f);
    let target_t = frac(target_f);
    let live = connected && temp_f > 1.0;
    let temp_col = temp_color(temp_t);

    // Subtle thermal bloom, then an inset glass lens.
    if active && live {
        radial_glow(p, center, radius * 1.10, temp_col, 0.13);
    }
    let lens_r = radius - half - 19.0;
    p.circle_filled(center, lens_r, wa(0.032));
    sheen(p, Rect::from_center_size(center, Vec2::splat(lens_r * 2.0)), lens_r as u8, 0.05);
    p.circle_stroke(center, lens_r, Stroke::new(1.0, alpha(mix(gs.accent, Color32::WHITE, 0.55), 0.11)));

    let track_pts = |t0: f32, t1: f32, n: usize| -> Vec<Pos2> {
        (0..=n).map(|i| pos(t0 + (t1 - t0) * i as f32 / n as f32, radius)).collect()
    };
    let track_col = wa(0.15);
    p.line(track_pts(0.0, 1.0, 88), PathStroke::new(track_w, track_col));
    p.circle_filled(pos(0.0, radius), half, track_col);
    p.circle_filled(pos(1.0, radius), half, track_col);
    if live {
        if temp_t > 0.0 {
            let pts = track_pts(0.0, temp_t, (temp_t * 120.0).ceil() as usize);
            if active {
                p.line(pts.clone(), PathStroke::new(track_w + 7.0, alpha(temp_col, 0.12)));
            }
            p.line(pts, PathStroke::new_uv(track_w, move |_, point| {
                let angle = (point - center).angle().to_degrees();
                temp_color(((angle - 90.0).rem_euclid(360.0) - 45.0) / sweep_deg)
            }));
        }
        p.circle_filled(pos(0.0, radius), half, secondary());
        p.circle_filled(pos(temp_t, radius), half, temp_col);
    }

    for i in 0..=24 {
        let t = i as f32 / 24.0;
        let major = i % 4 == 0;
        let outer = radius - half - 5.0;
        let inner = outer - if major { 9.0 } else { 4.0 };
        let color = if live && t <= temp_t { alpha(temp_color(t), 0.78) } else { wa(if major { 0.65 } else { 0.28 }) };
        p.line_segment([pos(t, outer), pos(t, inner)], Stroke::new(if major { 1.6 } else { 1.0 }, color));
    }
    // End labels.
    p.text(pos(0.0, radius + 22.0) + Vec2::new(-4.0, 4.0), Align2::RIGHT_CENTER, "400°F", mono(11.0), MUTED);
    p.text(pos(1.0, radius + 22.0) + Vec2::new(4.0, 4.0), Align2::LEFT_CENTER, "640°F", mono(11.0), MUTED);

    // Target marker: white notch across the arc + small dot below it.
    if connected && target_f >= gs.min_f - 5.0 {
        let a = pos(target_t, radius - half - 6.0);
        let b = pos(target_t, radius + half + 6.0);
        p.line_segment([a, b], Stroke::new(4.2, Color32::from_black_alpha(80)));
        p.line_segment([a, b], Stroke::new(2.0, Color32::from_white_alpha(236)));
        let d = pos(target_t, radius + half + 10.5);
        radial_glow(p, d, 10.0, gs.accent, 0.24);
        p.circle_filled(d, 3.5, gs.accent);
    }

    // Needle: glowing dot on the arc.
    if live && temp_f >= 395.0 {
        let c = pos(temp_t, radius);
        let col = if active { temp_col } else { Color32::from_rgb(214, 222, 238) };
        radial_glow(p, c, 24.0, col, 0.50);
        p.circle_filled(c, 8.6, Color32::from_rgb(250, 251, 254));
        p.circle_filled(c, 4.4, col);
    }

    // Center readout.
    let shown = if live { format!("{:.0}", temp_f) } else { "--".to_string() };
    let big = mono_bold((radius * 0.48).min(56.0));
    let unit = mono_bold(19.0);
    let g_big = p.layout_no_wrap(shown, big, if live { TEXT } else { DIM });
    let g_unit = p.layout_no_wrap("°F".to_string(), unit, MUTED);
    let total_w = g_big.size().x + 6.0 + g_unit.size().x;
    let cy = center.y - 2.0;
    let x0 = center.x - total_w / 2.0;
    p.galley(egui::pos2(x0, cy - g_big.size().y / 2.0), g_big, if live { TEXT } else { DIM });
    p.galley(egui::pos2(x0 + total_w - g_unit.size().x, cy + 10.0 - g_unit.size().y / 2.0), g_unit, MUTED);
    p.text(center - Vec2::new(0.0, 44.0), Align2::CENTER_CENTER, "CHAMBER", inter_semi(11.5), MUTED);
    if connected {
        p.text(center + Vec2::new(0.0, 44.0), Align2::CENTER_CENTER, format!("Setpoint  {:.0}°F", target_f), mono(12.5), gs.accent);
    }
}

// ------------------------------------------------------------------ live chart

pub struct ChartCtx<'a> {
    pub trace: &'a [TracePoint],
    pub planned_s: f64,
    pub accent: Color32,
    pub fallback_target: Option<f64>,
    pub active: bool,
    pub y_min: f64,
    pub y_max: f64,
    pub show_target: bool,
}

pub fn paint_live_chart(p: &Painter, rect: Rect, c: &ChartCtx) {
    let pad_l = 42.0;
    let pad_r = 18.0;
    let pad_t = 16.0;
    let pad_b = 28.0;
    let plot = Rect::from_min_max(egui::pos2(rect.left() + pad_l, rect.top() + pad_t), egui::pos2(rect.right() - pad_r, rect.bottom() - pad_b));
    let x_max = {
        let last = c.trace.last().map(|t| t.t).unwrap_or(0.0);
        c.planned_s.max(last).max(20.0)
    };
    let y_of = |temp: f64| -> f32 {
        let t = ((temp - c.y_min) / (c.y_max - c.y_min)).clamp(0.0, 1.0) as f32;
        plot.bottom() - t * plot.height()
    };
    let x_of = |t: f64| -> f32 { plot.left() + (t / x_max).clamp(0.0, 1.0) as f32 * plot.width() };

    let grid_major = Color32::from_rgba_unmultiplied(255, 255, 255, 24);
    let grid_minor = Color32::from_rgba_unmultiplied(255, 255, 255, 12);

    // Horizontal grid + y labels.
    let y_step = 100.0;
    let mut temp = (c.y_min / y_step).ceil() * y_step;
    while temp <= c.y_max + 0.1 {
        let y = y_of(temp);
        p.line_segment([egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)], Stroke::new(1.0, grid_major));
        p.text(egui::pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{:.0}", temp), mono(11.0), DIM);
        temp += y_step;
    }
    // Vertical grid + x labels.
    let steps = [5.0, 10.0, 15.0, 20.0, 30.0, 40.0, 60.0];
    let step = steps.iter().cloned().find(|s| x_max / s <= 7.0).unwrap_or(60.0);
    let mut t = step;
    while t < x_max - 0.01 {
        let x = x_of(t);
        p.line_segment([egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())], Stroke::new(1.0, grid_minor));
        p.text(egui::pos2(x, plot.bottom() + 6.0), Align2::CENTER_TOP, format!("{:.0}s", t), mono(11.0), DIM);
        t += step;
    }
    p.text(egui::pos2(plot.left(), plot.bottom() + 6.0), Align2::CENTER_TOP, "0s", mono(11.0), DIM);

    let clipped = p.with_clip_rect(plot.expand(4.0));
    if c.trace.is_empty() {
        if let Some(tf) = c.fallback_target {
            if tf >= c.y_min && tf <= c.y_max {
                let y = y_of(tf);
                dashed_polyline(&clipped, &[egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)], 6.0, 4.0, Stroke::new(1.6, alpha(primary(), 0.83)));
                let label_y = if y - plot.top() < 24.0 { y + 13.0 } else { y - 13.0 };
                clipped.text(egui::pos2(plot.right() - 6.0, label_y), Align2::RIGHT_CENTER, format!("{:.0}°F profile target", tf), mono(11.0), primary());
            }
        } else {
            clipped.text(plot.center(), Align2::CENTER_CENTER, "No telemetry yet - start a session to see the heat curve", inter(12.5), DIM);
        }
        return;
    }

    if c.show_target {
        let tpts: Vec<Pos2> = c.trace.iter().map(|pt| egui::pos2(x_of(pt.t), y_of(pt.target_f))).collect();
        if tpts.len() >= 2 {
            dashed_polyline(&clipped, &tpts, 5.0, 4.0, Stroke::new(1.5, alpha(primary(), 0.83)));
        }
    }
    // Actual curve: soft under-fill, layered glow, accent stroke, end marker.
    let pts: Vec<Pos2> = c.trace.iter().map(|pt| egui::pos2(x_of(pt.t), y_of(pt.actual_f))).collect();
    if pts.len() >= 2 {
        fill_under(&clipped, &pts, plot.bottom(), alpha(c.accent, if c.active { 0.21 } else { 0.14 }), alpha(c.accent, 0.0));
        clipped.line(pts.clone(), PathStroke::new(6.0, alpha(c.accent, 0.10)));
        clipped.line(pts.clone(), PathStroke::new(2.5, c.accent));
    }
    if let Some(last) = pts.last() {
        if c.active {
            clipped.circle_filled(*last, 10.0, alpha(c.accent, 0.20));
            clipped.circle_filled(*last, 5.0, Color32::from_rgb(255, 252, 248));
            clipped.circle_filled(*last, 2.6, c.accent);
        } else {
            clipped.circle_filled(*last, 5.5, alpha(c.accent, 0.20));
            clipped.circle_filled(*last, 3.4, Color32::from_white_alpha(240));
            clipped.circle_filled(*last, 1.8, c.accent);
        }
    }
}

// ------------------------------------------------------------------ lantern orb

/// Glass lantern orb: layered atmospheric glow, translucent sphere with core bloom, rim light and specular highlights.
pub fn paint_orb(p: &Painter, rect: Rect, rgb: Color32, pulse: f32) {
    let c = rect.center() - Vec2::new(0.0, 16.0);
    let r = rect.width().min(rect.height()) * (0.226 + 0.014 * pulse);
    radial_glow(p, c, r * 2.1, rgb, 0.34 + 0.06 * pulse);
    p.circle_filled(c, r, mix(rgb, base_bg(), 0.30));
    radial_glow(p, c - Vec2::splat(r * 0.12), r * 1.14, rgb, 0.95);
    radial_glow(p, c - Vec2::new(r * 0.24, r * 0.32), r * 0.62, Color32::WHITE, 0.36);
    sheen(p, Rect::from_center_size(c, Vec2::splat(2.0 * r)), r as u8, 0.30);
    p.circle_stroke(c, r - 0.7, Stroke::new(1.4, alpha(mix(rgb, TEXT, 0.5), 0.72)));
    p.circle_stroke(c, r + 9.0, Stroke::new(1.0, alpha(rgb, 0.34)));
    p.circle_filled(c - Vec2::new(r * 0.34, r * 0.49), r * 0.075, wa(0.80));
}

// ------------------------------------------------------------------ small layout pieces

pub fn labeled_progress(ui: &mut Ui, label: &str, value_text: &str, frac: f32, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(inter(12.5)).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(value_text).font(mono(11.5)).color(TEXT));
        });
    });
    ui.add_space(2.0);
    progress_bar(ui, frac, color, 6.0);
    ui.add_space(6.0);
}

/// Hairline separator: 1px white at ~8% alpha.
pub fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0, glass_border_soft());
}

pub fn section_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).font(inter_semi(11.5)).color(MUTED));
}

/// Page heading: Inter SemiBold 24 with an Inter 13 subtitle.
pub fn heading(ui: &mut Ui, title: &str, subtitle: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = if subtitle.is_empty() { 0.0 } else { 5.0 };
        ui.label(RichText::new(title).font(inter_semi(24.0)).color(TEXT));
        if !subtitle.is_empty() {
            ui.label(RichText::new(subtitle).font(inter(13.0)).color(MUTED));
        }
    });
}
