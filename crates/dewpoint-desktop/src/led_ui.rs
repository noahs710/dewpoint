// Shared LED preview and colour picker widgets.
// Used by the Mood Lights page, the dashboard LED card and the profile colour picker.

use crate::theme::{self, alpha, mix, secondary, DIM, primary, MUTED, TEXT};
use crate::widgets;
use dewpoint_core::codec::Rgb;
use dewpoint_core::lantern::{self, LanternFrame, LanternKind, LedParams};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Mesh, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use std::time::Duration;

const SEED: u64 = 0x5EED_DAB1;
const FRAME_MS: u64 = 33;
const STAGGER_MS: u64 = 70;
const WHEEL_SEGMENTS: usize = 64;

/// Everything a preview widget needs to mirror the LED state on the device.
#[derive(Clone)]
pub(crate) struct LedPreviewSpec {
    pub kind: LanternKind,
    pub color: Rgb,
    pub params: LedParams,
    pub active: bool,
    pub lit: bool,
    pub brightness: u8,
    pub family_label: String,
    pub remaining_s: Option<f64>,
}

// ------------------------------------------------------------------ pure helpers

/// Parse "#rrggbb", "rrggbb", "#rgb" or "rgb" (case-insensitive, trimmed) into an opaque colour.
pub(crate) fn parse_hex_color(s: &str) -> Option<Color32> {
    let h = s.trim();
    let h = h.strip_prefix('#').unwrap_or(h);
    let b = h.as_bytes();
    let d = |c: u8| (c as char).to_digit(16);
    match b.len() {
        3 => {
            let r = d(b[0])? as u8 * 17;
            let g = d(b[1])? as u8 * 17;
            let bl = d(b[2])? as u8 * 17;
            Some(Color32::from_rgb(r, g, bl))
        }
        6 => {
            let r = (d(b[0])? * 16 + d(b[1])?) as u8;
            let g = (d(b[2])? * 16 + d(b[3])?) as u8;
            let bl = (d(b[4])? * 16 + d(b[5])?) as u8;
            Some(Color32::from_rgb(r, g, bl))
        }
        _ => None,
    }
}

/// Uppercase "#RRGGBB" readout for an LED colour.
pub(crate) fn rgb_to_hex(rgb: &Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb.r, rgb.g, rgb.b)
}

/// RGB (0..=255) to HSV with hue in degrees (0..360), saturation and value in 0..=1.
pub(crate) fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let h = if d <= 1e-6 {
        0.0
    } else if max == rf {
        60.0 * (((gf - bf) / d) % 6.0)
    } else if max == gf {
        60.0 * ((bf - rf) / d + 2.0)
    } else {
        60.0 * ((rf - gf) / d + 4.0)
    };
    let s = if max <= 1e-6 { 0.0 } else { (d / max).clamp(0.0, 1.0) };
    (h.rem_euclid(360.0), s, max.clamp(0.0, 1.0))
}

/// HSV (hue degrees, saturation 0..=1, value 0..=1) to an opaque colour.
pub(crate) fn hsv_color32(h: f32, s: f32, v: f32) -> Color32 {
    let h = if h.is_finite() { h.rem_euclid(360.0) / 60.0 } else { 0.0 };
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let to = |u: f32| ((u + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(to(r), to(g), to(b))
}

/// Point on the colour wheel for hue (degrees, 0 = right, clockwise) and saturation (0 = centre).
pub(crate) fn wheel_xy(center: Pos2, radius: f32, hue_deg: f32, sat: f32) -> Pos2 {
    let a = hue_deg.to_radians();
    let r = radius * sat.clamp(0.0, 1.0);
    center + Vec2::new(a.cos() * r, a.sin() * r)
}

/// Inverse of wheel_xy: pointer position to (hue degrees, saturation clamped to the disc).
pub(crate) fn wheel_hs(pos: Pos2, center: Pos2, radius: f32) -> (f32, f32) {
    let d = pos - center;
    let hue = d.y.atan2(d.x).to_degrees().rem_euclid(360.0);
    let sat = if radius <= 0.0 { 0.0 } else { (d.length() / radius).clamp(0.0, 1.0) };
    (hue, sat)
}

/// Colour along an evenly spaced multi-stop gradient at t in 0..=1.
pub(crate) fn gradient_stop_color(stops: &[Color32], t: f32) -> Color32 {
    if stops.is_empty() {
        return Color32::TRANSPARENT;
    }
    if stops.len() == 1 {
        return stops[0];
    }
    let t = t.clamp(0.0, 1.0);
    let pos = t * (stops.len() - 1) as f32;
    let i = (pos.floor() as usize).min(stops.len() - 2);
    mix(stops[i], stops[i + 1], pos - i as f32)
}

fn gradient_stops(colors: &[String]) -> Vec<Color32> {
    let stops: Vec<Color32> = colors.iter().filter_map(|s| parse_hex_color(s)).collect();
    if stops.is_empty() {
        vec![Color32::from_rgb(34, 38, 56), Color32::from_rgb(72, 82, 112)]
    } else {
        stops
    }
}

fn is_dynamic(kind: LanternKind) -> bool {
    kind != LanternKind::Static
}

fn frame_color(f: &LanternFrame) -> Color32 {
    Color32::from_rgb(f.rgb.r, f.rgb.g, f.rgb.b)
}

/// Effective preview intensity: device brightness times any effect-level dimming.
fn frame_power(f: &LanternFrame, brightness: u8) -> f32 {
    let device = (brightness as f32 / 255.0).clamp(0.0, 1.0);
    let dim = f.brightness.map(|b| b as f32 / 255.0).unwrap_or(1.0).clamp(0.0, 1.0);
    (device * dim).clamp(0.0, 1.0)
}

fn scale_color(c: Color32, k: f32) -> Color32 {
    let k = k.max(0.0);
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let f = |v: u8| (v as f32 * k).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(f(r), f(g), f(b), a)
}

fn desaturate(c: Color32, amount: f32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let l = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
    let t = amount.clamp(0.0, 1.0);
    let f = |v: u8| (v as f32 + (l - v as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(f(r), f(g), f(b), a)
}

fn fmt_remaining(secs: f64) -> String {
    let s = secs.max(0.0).ceil() as u64;
    if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

fn fnv1a(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hash_unit(seed: u64, n: u64) -> f32 {
    let mut x = seed ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / 16_777_216.0
}

// ------------------------------------------------------------------ painted building blocks

/// Rounded-pill mesh with a smooth multi-stop gradient, lightened by a white mix.
fn gradient_pill_mesh(rect: Rect, stops: &[Color32], lighten: f32) -> Mesh {
    let mut mesh = Mesh::default();
    let w = rect.width();
    let h = rect.height();
    if !rect.is_finite() || w <= 0.5 || h <= 0.5 || stops.is_empty() {
        return mesh;
    }
    let r = (h * 0.5).min(w * 0.5);
    let lighten = lighten.clamp(0.0, 1.0);
    let mut xs: Vec<f32> = Vec::with_capacity(40);
    const ARC: usize = 9;
    for i in 1..=ARC {
        let a = (i as f32 / ARC as f32) * std::f32::consts::FRAC_PI_2;
        let off = r * (1.0 - a.cos());
        xs.push(rect.left() + off);
        xs.push(rect.right() - off);
    }
    let lo = rect.left() + r;
    let hi = rect.right() - r;
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let n = stops.len();
    for k in 0..n {
        let u = if n == 1 { 0.5 } else { k as f32 / (n - 1) as f32 };
        xs.push((rect.left() + u * w).clamp(lo, hi));
    }
    xs.push(lo);
    xs.push(hi);
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let mut cols: Vec<(f32, f32)> = Vec::with_capacity(xs.len());
    for x in xs {
        if let Some(&(lx, _)) = cols.last() {
            if (x - lx).abs() < 0.3 {
                continue;
            }
        }
        cols.push((x, pill_half_height(rect, r, x)));
    }
    let cy = rect.center().y;
    for &(x, half) in &cols {
        let t = ((x - rect.left()) / w).clamp(0.0, 1.0);
        let c = mix(gradient_stop_color(stops, t), Color32::WHITE, lighten);
        mesh.colored_vertex(Pos2::new(x, cy - half), c);
        mesh.colored_vertex(Pos2::new(x, cy + half), c);
    }
    for i in 0..cols.len().saturating_sub(1) {
        let a = (i * 2) as u32;
        let b = a + 1;
        let c = a + 2;
        let d = a + 3;
        mesh.add_triangle(a, b, c);
        mesh.add_triangle(b, d, c);
    }
    mesh
}

fn pill_half_height(rect: Rect, radius: f32, x: f32) -> f32 {
    let dx = if x < rect.left() + radius {
        rect.left() + radius - x
    } else if x > rect.right() - radius {
        x - (rect.right() - radius)
    } else {
        0.0
    };
    (radius * radius - dx * dx).max(0.0).sqrt()
}

/// Sphere-like emissive mesh: hot spot slightly up-left of centre, mid ring, saturated rim.
fn emissive_dome_mesh(center: Pos2, radius: f32, base: Color32, gain: f32) -> Mesh {
    const SEG: usize = 44;
    let mut mesh = Mesh::default();
    if !radius.is_finite() || radius <= 0.5 {
        return mesh;
    }
    let g = gain.clamp(0.0, 1.4);
    let hot_pos = center + Vec2::new(-radius * 0.16, -radius * 0.20);
    let hot = scale_color(mix(base, Color32::WHITE, 0.58), g);
    let mid = scale_color(mix(base, Color32::WHITE, 0.24), g * 0.94);
    let rim = scale_color(base, g * 0.50);
    let body = scale_color(base, g * 0.80);
    let light = Vec2::new(-0.45, -0.55).normalized();
    mesh.colored_vertex(hot_pos, hot);
    for i in 0..SEG {
        let a = i as f32 / SEG as f32 * std::f32::consts::TAU;
        let dir = Vec2::angled(a);
        let facing = dir.dot(light);
        let inner = mix(mid, body, 0.30 * (0.5 - 0.5 * facing));
        let outer = mix(rim, body, 0.45 * (0.5 + 0.5 * facing));
        mesh.colored_vertex(center + dir * (radius * 0.52), inner);
        mesh.colored_vertex(center + dir * radius, outer);
    }
    for i in 0..SEG {
        let inner = 1 + (i * 2) as u32;
        let outer = inner + 1;
        let ni = (i + 1) % SEG;
        let inner_next = 1 + (ni * 2) as u32;
        let outer_next = inner_next + 1;
        mesh.add_triangle(0, inner, inner_next);
        mesh.add_triangle(inner, outer, inner_next);
        mesh.add_triangle(outer, outer_next, inner_next);
    }
    mesh
}

fn highlight_arc(p: &Painter, center: Pos2, radius: f32, start_deg: f32, sweep_deg: f32, width: f32, color: Color32, steps: usize) {
    let steps = steps.max(1);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = (start_deg + sweep_deg * i as f32 / steps as f32).to_radians();
        pts.push(center + Vec2::angled(a) * radius);
    }
    p.add(Shape::line(pts, Stroke::new(width, color)));
}

fn paint_sparkles(p: &Painter, center: Pos2, radius: f32, t_ms: u64, speed: f32, k: f32, kind: LanternKind) {
    let seed = fnv1a(kind.id());
    let sp = speed.clamp(0.25, 3.0);
    let time = t_ms as f32 * 0.001;
    for i in 0..3u64 {
        let ang = hash_unit(seed, i * 3) * std::f32::consts::TAU;
        let rad = radius * (0.20 + 0.38 * hash_unit(seed, i * 3 + 1));
        let pos = center + Vec2::angled(ang) * rad;
        let phase = hash_unit(seed, i * 3 + 2) * std::f32::consts::TAU;
        let wave = 0.5 + 0.5 * (time * 2.2 * sp + phase).sin();
        let tw = wave * wave * wave;
        let a = (tw * (60.0 + 170.0 * k)) as u8;
        if a < 10 {
            continue;
        }
        let len = (1.2 + 2.4 * tw) * (radius / 30.0).clamp(0.6, 1.8);
        let col = Color32::from_white_alpha(a);
        p.add(Shape::line(vec![pos - Vec2::new(len, 0.0), pos + Vec2::new(len, 0.0)], Stroke::new(0.9, col)));
        p.add(Shape::line(vec![pos - Vec2::new(0.0, len), pos + Vec2::new(0.0, len)], Stroke::new(0.9, col)));
        p.circle_filled(pos, 0.9, col);
    }
}

fn led_tooltip(resp: Response, spec: &LedPreviewSpec) -> Response {
    let title = spec.kind.name().to_string();
    let family = spec.family_label.trim().to_string();
    let state = if spec.lit {
        if spec.active { "Live on device" } else { "Preview, lit" }
    } else if spec.active {
        "Selected, LEDs off"
    } else {
        "Standby"
    };
    let head = if family.is_empty() { state.to_string() } else { format!("{family} · {state}") };
    let params = &spec.params;
    let line_params = format!(
        "Speed {:.2}x · Intensity {:.0}% · Effect {:.0}%",
        params.speed,
        params.intensity.clamp(0.0, 1.0) * 100.0,
        params.brightness.clamp(0.0, 1.0) * 100.0
    );
    let line_color = format!("{} · Device {:.0}%", rgb_to_hex(&spec.color), spec.brightness as f32 / 255.0 * 100.0);
    let line_palette = params.palette.as_ref().map(|p| format!("Palette: {p}"));
    let line_secondary = params.secondary.map(|c| format!("Secondary {}", rgb_to_hex(&c)));
    let line_remaining = spec.remaining_s.map(|s| format!("Show ends in {}", fmt_remaining(s)));
    resp.on_hover_ui(move |ui| {
        ui.set_max_width(280.0);
        ui.label(egui::RichText::new(title).font(theme::inter_semi(13.0)).color(TEXT));
        ui.label(egui::RichText::new(head).font(theme::inter(11.0)).color(MUTED));
        ui.label(egui::RichText::new(line_params).font(theme::mono(11.0)).color(MUTED));
        ui.label(egui::RichText::new(line_color).font(theme::mono(11.0)).color(MUTED));
        if let Some(p) = line_palette {
            ui.label(egui::RichText::new(p).font(theme::mono(11.0)).color(MUTED));
        }
        if let Some(s) = line_secondary {
            ui.label(egui::RichText::new(s).font(theme::mono(11.0)).color(MUTED));
        }
        if let Some(r) = line_remaining {
            ui.label(egui::RichText::new(r).font(theme::inter_med(11.5)).color(theme::GOLD));
        }
    })
}

// ------------------------------------------------------------------ LED orb

/// Animated glass LED dome. Samples the effect frame from the context clock and shows a
/// dim, desaturated standby ring when unlit.
pub(crate) fn paint_led_orb(ui: &mut Ui, spec: &LedPreviewSpec, diameter: f32) -> Response {
    let d = diameter.max(24.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(d), Sense::hover());
    if spec.lit || is_dynamic(spec.kind) {
        ui.ctx().request_repaint_after(Duration::from_millis(FRAME_MS));
    }
    let t_ms = (ui.ctx().input(|i| i.time) * 1000.0).max(0.0) as u64;
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        let c = rect.center();
        let r = d * 0.5;
        let housing_r = r * 0.86;
        let sphere_r = r * 0.70;
        let hovered = resp.hovered();
        let hover = if hovered { 1.0 } else { 0.0 };
        let base = Color32::from_rgb(spec.color.r, spec.color.g, spec.color.b);
        let frame = lantern::frame_with(spec.kind, spec.color, t_ms, SEED, &spec.params);
        let frame_col = frame_color(&frame);
        let k = frame_power(&frame, spec.brightness);
        if spec.lit {
            let e = (0.10 + 0.90 * k) * (1.0 + 0.05 * hover);
            let boost = if spec.active { 1.15 } else { 1.0 };
            // layered soft glow, clipped to the allocated bounds by painter_at
            widgets::radial_glow(&p, c, r, frame_col, (0.05 + 0.53 * k + 0.06 * hover) * boost);
            widgets::radial_glow(&p, c, r * 0.84, mix(frame_col, Color32::WHITE, 0.24), (0.04 + 0.42 * k) * boost);
            // dark glass housing with highlight arcs
            p.circle_filled(c, housing_r, Color32::from_rgb(12, 13, 22));
            p.circle_stroke(c, housing_r - 0.8, Stroke::new(1.6, Color32::from_rgba_unmultiplied(255, 255, 255, 30)));
            p.circle_stroke(c, housing_r - 2.6, Stroke::new(1.0, Color32::from_black_alpha(130)));
            highlight_arc(&p, c, housing_r - 1.7, 198.0, 92.0, 1.7, Color32::from_rgba_unmultiplied(255, 255, 255, 78), 20);
            highlight_arc(&p, c, housing_r - 1.7, 306.0, 26.0, 1.3, Color32::from_rgba_unmultiplied(255, 255, 255, 34), 8);
            // recessed seat and light leaking around the dome
            p.circle_filled(c, sphere_r + 3.2, Color32::from_rgb(3, 4, 9));
            widgets::radial_glow(&p, c, sphere_r + 6.0, frame_col, (0.05 + 0.37 * k) * boost);
            p.circle_stroke(c, sphere_r + 3.2, Stroke::new(1.0, alpha(mix(frame_col, Color32::WHITE, 0.3), 0.14 + 0.34 * k)));
            // inner emissive sphere: bright centre to saturated rim
            p.add(Shape::mesh(emissive_dome_mesh(c, sphere_r, frame_col, e)));
            p.circle_stroke(c, sphere_r, Stroke::new(1.0, alpha(mix(frame_col, Color32::WHITE, 0.45), 0.28 + 0.25 * k)));
            // specular highlight and bounce light
            let spec_pos = c + Vec2::new(-sphere_r * 0.36, -sphere_r * 0.43);
            widgets::radial_glow(&p, spec_pos, sphere_r * 0.34, Color32::WHITE, 0.26 + 0.10 * hover);
            p.circle_filled(spec_pos, (sphere_r * 0.095).max(1.1), Color32::from_rgba_unmultiplied(255, 255, 255, 150));
            highlight_arc(&p, c, sphere_r * 0.72, 35.0, 40.0, 1.2, alpha(mix(frame_col, Color32::WHITE, 0.55), 0.16 + 0.16 * k), 10);
            // subtle deterministic sparkles
            paint_sparkles(&p, c, sphere_r, t_ms, spec.params.speed, k, spec.kind);
        } else {
            let grey = desaturate(base, 0.92);
            p.circle_filled(c, housing_r, Color32::from_rgb(10, 11, 18));
            p.circle_stroke(c, housing_r - 0.8, Stroke::new(1.6, Color32::from_rgba_unmultiplied(255, 255, 255, 22)));
            p.circle_stroke(c, housing_r - 2.6, Stroke::new(1.0, Color32::from_black_alpha(120)));
            highlight_arc(&p, c, housing_r - 1.7, 198.0, 92.0, 1.7, Color32::from_rgba_unmultiplied(255, 255, 255, 46), 20);
            p.circle_filled(c, sphere_r + 3.2, Color32::from_rgb(3, 4, 8));
            let idle = mix(Color32::from_rgb(18, 20, 31), grey, 0.18);
            p.add(Shape::mesh(emissive_dome_mesh(c, sphere_r, idle, 0.58)));
            // dim desaturated standby ring
            p.circle_stroke(c, sphere_r, Stroke::new(1.5, alpha(desaturate(base, 0.6), if hovered { 0.44 } else { 0.28 })));
            p.circle_stroke(c, sphere_r + 3.2, Stroke::new(1.0, alpha(DIM, 0.18)));
            let spec_pos = c + Vec2::new(-sphere_r * 0.36, -sphere_r * 0.43);
            p.circle_filled(spec_pos, (sphere_r * 0.08).max(1.0), Color32::from_rgba_unmultiplied(255, 255, 255, 42));
        }
    }
    led_tooltip(resp, spec)
}

// ------------------------------------------------------------------ LED strip

/// Recessed dark rail holding N rounded LED segments. LED i samples the effect at
/// t_ms + i * 70ms so waves travel along the strip.
pub(crate) fn paint_led_strip(ui: &mut Ui, spec: &LedPreviewSpec, leds: usize, height: f32) -> Response {
    let n = leds.clamp(1, 128);
    let h = height.max(10.0);
    let avail = ui.available_width();
    let w = if avail.is_finite() && avail > 0.0 { avail } else { n as f32 * h * 1.25 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    if spec.lit || is_dynamic(spec.kind) {
        ui.ctx().request_repaint_after(Duration::from_millis(FRAME_MS));
    }
    let t_ms = (ui.ctx().input(|i| i.time) * 1000.0).max(0.0) as u64;
    if ui.is_rect_visible(rect) && rect.width() > 2.0 {
        let p = ui.painter_at(rect);
        let hover = ui.ctx().animate_bool(resp.id.with("hover"), resp.hovered());
        let rail_r = (h * 0.30).round().clamp(2.0, 255.0) as u8;
        let cr = CornerRadius::same(rail_r);
        // recessed rail: dark well, inner top shadow, glass edge
        p.rect_filled(rect, cr, Color32::from_rgb(5, 6, 12));
        let pad_x = (h * 0.22).clamp(3.0, 10.0).min(rect.width() * 0.1);
        p.add(Shape::line(
            vec![Pos2::new(rect.left() + rail_r as f32, rect.top() + 1.6), Pos2::new(rect.right() - rail_r as f32, rect.top() + 1.6)],
            Stroke::new(2.0, Color32::from_black_alpha(95)),
        ));
        p.rect_stroke(rect, cr, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, (18.0 + 22.0 * hover) as u8)), StrokeKind::Inside);
        let pad_y = (h * 0.20).clamp(2.0, 8.0);
        let inner = Rect::from_min_max(rect.min + Vec2::new(pad_x, pad_y), rect.max - Vec2::new(pad_x, pad_y));
        if inner.width() > 2.0 && inner.height() > 2.0 {
            let gap = (h * 0.12).clamp(2.0, 6.0);
            let seg_w = ((inner.width() - gap * (n - 1) as f32) / n as f32).max(1.0);
            let seg_h = inner.height();
            let seg_r = (seg_h * 0.32).round().clamp(1.0, 255.0) as u8;
            let seg_cr = CornerRadius::same(seg_r);
            let mut items: Vec<(Rect, Color32, f32)> = Vec::with_capacity(n);
            for i in 0..n {
                let x0 = inner.left() + i as f32 * (seg_w + gap);
                let sr = Rect::from_min_size(Pos2::new(x0, inner.top()), Vec2::new(seg_w, seg_h));
                let f = lantern::frame_with(spec.kind, spec.color, t_ms.wrapping_add(i as u64 * STAGGER_MS), SEED, &spec.params);
                items.push((sr, frame_color(&f), frame_power(&f, spec.brightness)));
            }
            // short bloom first so it sits behind every emissive core
            if spec.lit {
                for (sr, fc, k) in &items {
                    widgets::radial_glow(&p, sr.center(), seg_h * 1.12, *fc, (0.04 + 0.42 * k).min(0.55));
                }
            }
            for (sr, fc, k) in &items {
                if spec.lit {
                    let e = (0.15 + 0.85 * k).max(0.12);
                    let core = scale_color(mix(*fc, Color32::WHITE, 0.14), e);
                    p.rect_filled(*sr, seg_cr, core);
                    widgets::sheen(&p, *sr, seg_r, 0.30 * e + 0.04);
                    widgets::radial_glow(&p, sr.center(), seg_h * 0.44, Color32::WHITE, 0.28 * k);
                    p.rect_stroke(*sr, seg_cr, Stroke::new(1.0, alpha(mix(*fc, Color32::WHITE, 0.5), 0.12 + 0.42 * k)), StrokeKind::Inside);
                } else {
                    // unlit: dim ~15% tint of the effect colour
                    let dim = mix(Color32::from_rgb(17, 19, 31), *fc, 0.15);
                    p.rect_filled(*sr, seg_cr, dim);
                    widgets::sheen(&p, *sr, seg_r, 0.05);
                    p.rect_stroke(*sr, seg_cr, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14)), StrokeKind::Inside);
                }
            }
        }
    }
    led_tooltip(resp, spec)
}

// ------------------------------------------------------------------ colour wheel

/// HSV colour wheel (hue by angle, saturation by radius) with a value slider bar and hex
/// readout beside it. Drag either control to edit `color`; the `anim` byte is left untouched.
/// Returns true on the frames where the colour changed.
pub(crate) fn color_wheel(ui: &mut Ui, color: &mut Rgb, diameter: f32) -> bool {
    let d = diameter.max(96.0);
    let gap = 14.0;
    let side_w = (ui.available_width() - d - gap).clamp(112.0, 210.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(d + gap + side_w, d), Sense::click_and_drag());
    let mut resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let outer_r = d * 0.5;
    let disc_r = (outer_r - 8.0).max(8.0);
    let center = Pos2::new(rect.left() + outer_r, rect.center().y);
    let side = Rect::from_min_max(Pos2::new(rect.left() + d + gap, rect.top()), Pos2::new(rect.right(), rect.bottom()));
    let top = side.center().y - 48.0;
    let bar_rect = Rect::from_min_size(Pos2::new(side.left(), top + 24.0), Vec2::new(side.width(), 16.0));
    let bar_track = bar_rect.shrink2(Vec2::new(7.0, 0.0));
    let bar_hit = bar_rect.expand2(Vec2::new(8.0, 10.0));

    // Derive HSV, keeping the last hue/saturation for black/grey colours where they are undefined.
    let (r0, g0, b0) = (color.r, color.g, color.b);
    let (mut h, mut s, v0) = rgb_to_hsv(r0, g0, b0);
    let mut v = v0;
    let hs_key = resp.id.with("hs");
    if s <= 0.001 || v <= 0.001 {
        if let Some(((lr, lg, lb), sh, ss)) = ui.ctx().data(|dm| dm.get_temp::<((u8, u8, u8), f32, f32)>(hs_key)) {
            if (lr, lg, lb) == (r0, g0, b0) && sh.is_finite() && ss.is_finite() {
                h = sh.rem_euclid(360.0);
                s = ss.clamp(0.0, 1.0);
            }
        }
    }

    let mut changed = false;
    let mut touched = false;
    let wheel_hit = |pos: Pos2| pos.distance(center) <= outer_r + 2.0;
    if resp.is_pointer_button_down_on() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            if wheel_hit(origin) {
                let (nh, ns) = wheel_hs(pos, center, disc_r);
                h = nh;
                s = ns;
                touched = true;
                let [nr, ng, nb, _] = hsv_color32(h, s, v).to_srgba_unmultiplied();
                if (nr, ng, nb) != (color.r, color.g, color.b) {
                    color.r = nr;
                    color.g = ng;
                    color.b = nb;
                    changed = true;
                }
            } else if bar_hit.contains(origin) {
                let nv = ((pos.x - bar_track.left()) / bar_track.width().max(1.0)).clamp(0.0, 1.0);
                if (nv - v).abs() > 0.0005 {
                    v = nv;
                    touched = true;
                    let [nr, ng, nb, _] = hsv_color32(h, s, v).to_srgba_unmultiplied();
                    if (nr, ng, nb) != (color.r, color.g, color.b) {
                        color.r = nr;
                        color.g = ng;
                        color.b = nb;
                        changed = true;
                    }
                }
            }
        }
    }
    if touched {
        ui.ctx().data_mut(|dm| dm.insert_temp(hs_key, ((color.r, color.g, color.b), h, s)));
    }

    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        let hovered = resp.hovered();
        // glass bezel
        p.circle_filled(center, outer_r - 1.0, Color32::from_rgb(9, 10, 18));
        p.circle_stroke(center, outer_r - 2.0, Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 26)));
        p.circle_stroke(center, disc_r + 1.6, Stroke::new(1.0, Color32::from_black_alpha(140)));
        // hue/saturation disc: fan from white centre to full-saturation hue ring
        let mut mesh = Mesh::default();
        mesh.colored_vertex(center, hsv_color32(0.0, 0.0, 1.0));
        for i in 0..WHEEL_SEGMENTS {
            let ang = i as f32 / WHEEL_SEGMENTS as f32 * std::f32::consts::TAU;
            let hue = ang.to_degrees().rem_euclid(360.0);
            mesh.colored_vertex(center + Vec2::angled(ang) * disc_r, hsv_color32(hue, 1.0, 1.0));
        }
        for i in 0..WHEEL_SEGMENTS {
            let a = 1 + i as u32;
            let b = 1 + ((i + 1) % WHEEL_SEGMENTS) as u32;
            mesh.add_triangle(0, a, b);
        }
        p.add(Shape::mesh(mesh));
        p.circle_stroke(center, disc_r - 0.5, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 64)));
        if hovered {
            p.circle_stroke(center, outer_r - 2.0, Stroke::new(1.5, alpha(secondary(), 0.34)));
        }
        // selector
        let sel = wheel_xy(center, disc_r, h, s);
        p.circle_filled(sel + Vec2::new(0.0, 1.5), 9.0, Color32::from_black_alpha(90));
        p.circle_filled(sel, 7.4, hsv_color32(h, s, v.max(0.35)));
        p.circle_stroke(sel, 8.2, Stroke::new(3.0, Color32::from_rgba_unmultiplied(6, 8, 16, 195)));
        p.circle_stroke(sel, 7.2, Stroke::new(2.0, Color32::WHITE));

        // value bar: black to full-value hue
        let full = hsv_color32(h, s, 1.0);
        let bar_stops = [Color32::from_rgb(4, 5, 10), full];
        p.add(Shape::mesh(gradient_pill_mesh(bar_rect, &bar_stops, 0.0)));
        let bar_hover = ui.input(|i| i.pointer.hover_pos()).map(|pos| bar_hit.contains(pos)).unwrap_or(false);
        let bar_edge = if bar_hover { 78 } else { 34 };
        p.rect_stroke(bar_rect, CornerRadius::same(8), Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, bar_edge)), StrokeKind::Inside);
        let kx = egui::lerp(bar_track.left()..=bar_track.right(), v.clamp(0.0, 1.0));
        let knob = Pos2::new(kx, bar_rect.center().y);
        p.circle_filled(knob + Vec2::new(0.0, 1.5), 9.2, Color32::from_black_alpha(110));
        p.circle_filled(knob, 7.8, hsv_color32(h, s, v));
        p.circle_stroke(knob, 7.8, Stroke::new(2.0, Color32::WHITE));

        // labels and hex readout
        p.text(Pos2::new(side.left(), top), Align2::LEFT_TOP, "VALUE", theme::inter_med(10.5), DIM);
        p.text(Pos2::new(side.right(), top + 1.0), Align2::RIGHT_TOP, format!("{:.0}%", v * 100.0), theme::mono(11.0), MUTED);
        let dot = Pos2::new(side.left() + 7.0, top + 60.0);
        p.circle_filled(dot, 5.5, hsv_color32(h, s, v));
        p.circle_stroke(dot, 5.5, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 96)));
        p.text(Pos2::new(side.left() + 20.0, dot.y), Align2::LEFT_CENTER, rgb_to_hex(color), theme::mono_bold(14.5), TEXT);
        p.text(Pos2::new(side.left(), top + 78.0), Align2::LEFT_TOP, format!("RGB {} {} {}", color.r, color.g, color.b), theme::mono(10.5), DIM);
    }

    if changed {
        resp.mark_changed();
    }
    let _ = resp.on_hover_text("Drag the wheel for hue and saturation, or the bar for value");
    changed
}

// ------------------------------------------------------------------ palette strip

/// Rounded pill filled with a smooth multi-stop gradient from "#rrggbb" strings.
/// Selected shows a bright lime border with a soft glow; hover brightens the gradient.
pub(crate) fn palette_strip(ui: &mut Ui, colors: &[String], selected: bool, height: f32) -> Response {
    let h = height.max(8.0);
    let avail = ui.available_width();
    let w = if avail.is_finite() && avail > 0.0 { avail } else { 160.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let mut resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool(resp.id.with("hover"), resp.hovered());
    let stops = gradient_stops(colors);
    let rad = (h * 0.5).round().clamp(1.0, 255.0) as u8;
    if ui.is_rect_visible(rect) {
        if selected {
            let glow = egui::Shadow { offset: [0, 0], blur: 14, spread: 1, color: alpha(primary(), 0.42 + 0.10 * hover) };
            ui.painter().add(glow.as_shape(rect, rad));
        }
        let p = ui.painter_at(rect);
        let lighten = 0.10 * hover + if selected { 0.04 } else { 0.0 };
        p.add(Shape::mesh(gradient_pill_mesh(rect, &stops, lighten)));
        widgets::sheen(&p, rect.shrink(1.0), rad.saturating_sub(1), 0.10);
        if selected {
            p.rect_stroke(rect, rad, Stroke::new(2.0, primary()), StrokeKind::Inside);
        } else {
            p.rect_stroke(rect, rad, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, (34.0 + 52.0 * hover) as u8)), StrokeKind::Inside);
        }
        widgets::focus_ring(ui.painter(), &resp, rad.min(200));
    }
    if resp.clicked() {
        resp.mark_changed();
    }
    if colors.is_empty() {
        resp
    } else {
        resp.on_hover_text(colors.join(" "))
    }
}

// ------------------------------------------------------------------ swatch

/// Circular glass colour swatch with a lime selection ring and soft glow when selected.
pub(crate) fn swatch_button(ui: &mut Ui, color: Color32, selected: bool, size: f32) -> Response {
    let d = size.max(16.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(d), Sense::click());
    let mut resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool(resp.id.with("hover"), resp.hovered());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        let c = rect.center();
        let r = d * 0.5;
        if selected {
            widgets::radial_glow(&p, c, r, primary(), 0.34 + 0.10 * hover);
        }
        let sw_r = if selected { r - 5.0 } else { r - 2.5 };
        // dark glass housing
        p.circle_filled(c, sw_r + 1.6, Color32::from_rgb(11, 12, 21));
        // fill with hover lift
        let fill = mix(color, Color32::WHITE, 0.14 * hover);
        p.circle_filled(c, sw_r, fill);
        // glass sheen kept inside the swatch
        widgets::radial_glow(&p, c + Vec2::new(-sw_r * 0.26, -sw_r * 0.30), sw_r * 0.50, Color32::WHITE, 0.20 + 0.10 * hover);
        widgets::radial_glow(&p, c + Vec2::new(sw_r * 0.28, sw_r * 0.34), sw_r * 0.46, Color32::from_rgb(3, 4, 10), 0.26);
        p.circle_stroke(c, sw_r - 0.5, Stroke::new(1.0, alpha(mix(color, Color32::WHITE, 0.5), 0.42 + 0.22 * hover)));
        p.circle_filled(c + Vec2::new(-sw_r * 0.32, -sw_r * 0.36), (sw_r * 0.14).max(1.2), Color32::from_rgba_unmultiplied(255, 255, 255, (120.0 + 60.0 * hover) as u8));
        // glass rim / selection ring
        if selected {
            p.circle_stroke(c, r - 1.8, Stroke::new(2.2, primary()));
        } else {
            p.circle_stroke(c, sw_r + 1.0, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, (28.0 + 60.0 * hover) as u8)));
            if hover > 0.01 {
                p.circle_stroke(c, r - 1.5, Stroke::new(1.2, Color32::from_rgba_unmultiplied(255, 255, 255, (90.0 * hover) as u8)));
            }
        }
        widgets::focus_ring(ui.painter(), &resp, r.min(200.0) as u8);
    }
    if resp.clicked() {
        resp.mark_changed();
    }
    resp.on_hover_text(theme::hex(color))
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn hex_parse_accepts_forms_and_rejects_junk() {
        assert_eq!(parse_hex_color("#ff8800"), Some(Color32::from_rgb(255, 136, 0)));
        assert_eq!(parse_hex_color("FF8800"), Some(Color32::from_rgb(255, 136, 0)));
        assert_eq!(parse_hex_color("  #00ff7f "), Some(Color32::from_rgb(0, 255, 127)));
        assert_eq!(parse_hex_color("#f80"), Some(Color32::from_rgb(255, 136, 0)));
        assert_eq!(parse_hex_color("abc"), Some(Color32::from_rgb(170, 187, 204)));
        for bad in ["", "#", "#ff88", "#ff88001", "#gggggg", "rgb(1,2,3)", "#-12345", "12345"] {
            assert_eq!(parse_hex_color(bad), None, "should reject {bad:?}");
        }
    }

    #[test]
    fn rgb_to_hex_is_uppercase_rrggbb() {
        let c = Rgb::steady(200, 242, 107);
        assert_eq!(rgb_to_hex(&c), "#C8F26B");
        let d = Rgb { r: 0, g: 10, b: 255, anim: 3 };
        assert_eq!(rgb_to_hex(&d), "#000AFF");
    }

    #[test]
    fn rgb_hsv_round_trip_and_primaries() {
        assert_eq!(rgb_to_hsv(255, 0, 0), (0.0, 1.0, 1.0));
        let (h, s, v) = rgb_to_hsv(0, 255, 0);
        assert!(approx(h, 120.0, 0.01) && approx(s, 1.0, 1e-4) && approx(v, 1.0, 1e-4));
        let (h, s, v) = rgb_to_hsv(0, 0, 255);
        assert!(approx(h, 240.0, 0.01) && approx(s, 1.0, 1e-4) && approx(v, 1.0, 1e-4));
        let (h, s, v) = rgb_to_hsv(128, 128, 128);
        assert!(approx(h, 0.0, 1e-4) && approx(s, 0.0, 1e-4) && approx(v, 128.0 / 255.0, 1e-3));
        assert_eq!(rgb_to_hsv(0, 0, 0), (0.0, 0.0, 0.0));
        let (h, s, v) = rgb_to_hsv(200, 242, 107);
        assert_eq!(hsv_color32(h, s, v), Color32::from_rgb(200, 242, 107));
        for (r, g, b) in [(198, 130, 255), (111, 231, 224), (255, 92, 176), (95, 230, 160), (230, 160, 116), (13, 17, 29)] {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            let [br, bg, bb, _] = hsv_color32(h, s, v).to_srgba_unmultiplied();
            assert!(
                (br as i32 - r as i32).abs() <= 1 && (bg as i32 - g as i32).abs() <= 1 && (bb as i32 - b as i32).abs() <= 1,
                "round trip {r},{g},{b} -> {br},{bg},{bb}"
            );
        }
        assert_eq!(hsv_color32(360.0, 1.0, 1.0), hsv_color32(0.0, 1.0, 1.0));
        assert_eq!(hsv_color32(-120.0, 1.0, 1.0), Color32::from_rgb(0, 0, 255));
        assert_eq!(hsv_color32(90.0, 0.0, 0.5).to_srgba_unmultiplied()[0], 128);
    }

    #[test]
    fn wheel_maps_angle_to_hue_and_radius_to_sat() {
        let c = Pos2::new(100.0, 100.0);
        let r = 50.0;
        let (h, s) = wheel_hs(c + Vec2::new(r, 0.0), c, r);
        assert!(approx(h, 0.0, 0.01) && approx(s, 1.0, 1e-4));
        let (h, s) = wheel_hs(c + Vec2::new(0.0, r), c, r);
        assert!(approx(h, 90.0, 0.01) && approx(s, 1.0, 1e-4));
        let (h, s) = wheel_hs(c + Vec2::new(-r, 0.0), c, r);
        assert!(approx(h, 180.0, 0.01) && approx(s, 1.0, 1e-4));
        let (h, s) = wheel_hs(c + Vec2::new(0.0, -r), c, r);
        assert!(approx(h, 270.0, 0.01) && approx(s, 1.0, 1e-4));
        let (h, s) = wheel_hs(c + Vec2::new(200.0, 0.0), c, r);
        assert!(approx(h, 0.0, 0.01) && approx(s, 1.0, 1e-4));
        assert_eq!(wheel_hs(c, c, r), (0.0, 0.0));
        for hue in [0.0f32, 15.0, 60.0, 133.0, 210.0, 299.5, 359.0] {
            for sat in [0.0f32, 0.25, 0.5, 0.77, 1.0] {
                let p = wheel_xy(c, r, hue, sat);
                let (h2, s2) = wheel_hs(p, c, r);
                if sat > 0.0 {
                    let dh = (h2 - hue).rem_euclid(360.0);
                    let dh = dh.min(360.0 - dh);
                    assert!(dh < 0.05, "hue {hue} -> {h2}");
                }
                assert!((s2 - sat).abs() < 1e-4, "sat {sat} -> {s2}");
            }
        }
        assert_eq!(wheel_xy(c, r, 45.0, 2.0), wheel_xy(c, r, 45.0, 1.0));
    }

    #[test]
    fn gradient_stops_interpolate_and_clamp() {
        let red = Color32::from_rgb(255, 0, 0);
        let green = Color32::from_rgb(0, 255, 0);
        let blue = Color32::from_rgb(0, 0, 255);
        assert_eq!(gradient_stop_color(&[], 0.5), Color32::TRANSPARENT);
        assert_eq!(gradient_stop_color(&[red], 0.9), red);
        let two = [red, blue];
        assert_eq!(gradient_stop_color(&two, 0.0), red);
        assert_eq!(gradient_stop_color(&two, 1.0), blue);
        assert_eq!(gradient_stop_color(&two, 0.5), Color32::from_rgb(128, 0, 128));
        assert_eq!(gradient_stop_color(&two, -2.0), red);
        assert_eq!(gradient_stop_color(&two, 7.0), blue);
        let three = [red, green, blue];
        assert_eq!(gradient_stop_color(&three, 0.5), green);
        assert_eq!(gradient_stop_color(&three, 0.25), Color32::from_rgb(128, 128, 0));
        assert_eq!(gradient_stop_color(&three, 0.75), Color32::from_rgb(0, 128, 128));
        assert_eq!(gradient_stop_color(&three, 1.0 / 3.0), mix(red, green, 2.0 / 3.0));
    }

    #[test]
    fn gradient_stops_parse_hex_and_fallback() {
        let s = gradient_stops(&["#ff0000".into(), "nope".into(), "#0000ff".into()]);
        assert_eq!(s, vec![Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 0, 255)]);
        assert_eq!(gradient_stops(&[]).len(), 2);
        assert_eq!(gradient_stops(&["zzz".into()]).len(), 2);
        assert_eq!(gradient_stops(&["#12".into()]), vec![Color32::from_rgb(34, 38, 56), Color32::from_rgb(72, 82, 112)]);
        assert_eq!(gradient_stops(&["#abc".into()]), vec![Color32::from_rgb(170, 187, 204)]);
    }

    #[test]
    fn gradient_pill_mesh_stays_inside_rect_and_follows_stops() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(120.0, 24.0));
        let stops = [Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 255, 0), Color32::from_rgb(0, 0, 255)];
        let mesh = gradient_pill_mesh(rect, &stops, 0.0);
        assert!(mesh.vertices.len() >= 6);
        assert_eq!(mesh.indices.len() % 3, 0);
        assert!(!mesh.indices.is_empty());
        for v in &mesh.vertices {
            assert!(v.pos.x >= rect.left() - 0.01 && v.pos.x <= rect.right() + 0.01, "x out of rect: {}", v.pos.x);
            assert!(v.pos.y >= rect.top() - 0.01 && v.pos.y <= rect.bottom() + 0.01, "y out of rect: {}", v.pos.y);
        }
        for idx in &mesh.indices {
            assert!((*idx as usize) < mesh.vertices.len());
        }
        // pill caps cut the corners: no vertex sits at the top-left corner
        assert!(mesh.vertices.iter().all(|v| v.pos.distance(rect.left_top()) > 1.0));
        let left_x = mesh.vertices.iter().map(|v| v.pos.x).fold(f32::INFINITY, f32::min);
        let right_x = mesh.vertices.iter().map(|v| v.pos.x).fold(f32::NEG_INFINITY, f32::max);
        assert!(left_x > rect.left() && right_x < rect.right());
        for v in mesh.vertices.iter().filter(|v| (v.pos.x - left_x).abs() < 0.01) {
            let [r, g, b, _] = v.color.to_srgba_unmultiplied();
            assert!(r > 200 && g < 40 && b < 40, "left stop should be red-dominant: {r},{g},{b}");
        }
        for v in mesh.vertices.iter().filter(|v| (v.pos.x - right_x).abs() < 0.01) {
            let [r, g, b, _] = v.color.to_srgba_unmultiplied();
            assert!(b > 200 && r == 0 && g < 60, "right stop should be blue-dominant: {r},{g},{b}");
        }
        assert!(mesh.vertices.iter().any(|v| v.color == stops[1]), "middle stop colour should appear exactly");
        // lighten pulls every colour towards white
        let lit = gradient_pill_mesh(rect, &stops, 0.5);
        assert!(lit.vertices.iter().all(|v| v.color != stops[1]));
        assert!(lit.vertices.iter().any(|v| v.color == mix(stops[1], Color32::WHITE, 0.5)));
        // degenerate inputs produce an empty mesh without panicking
        assert!(gradient_pill_mesh(Rect::from_min_size(Pos2::ZERO, Vec2::new(0.0, 10.0)), &stops, 0.0).vertices.is_empty());
        assert!(gradient_pill_mesh(rect, &[], 0.0).vertices.is_empty());
        // single stop still paints a pill
        let one = gradient_pill_mesh(rect, &[stops[0]], 0.0);
        assert!(one.vertices.len() >= 4 && one.vertices.iter().all(|v| v.color == stops[0]));
    }

    #[test]
    fn frame_power_multiplies_device_and_effect_dim() {
        let mut f = lantern::frame(LanternKind::Static, Rgb::steady(10, 20, 30), 0, SEED);
        assert_eq!(frame_power(&f, 255), 1.0);
        assert!(approx(frame_power(&f, 128), 128.0 / 255.0, 1e-5));
        f.brightness = Some(64);
        assert!(approx(frame_power(&f, 255), 64.0 / 255.0, 1e-5));
        f.brightness = Some(0);
        assert_eq!(frame_power(&f, 255), 0.0);
        assert_eq!(frame_power(&f, 0), 0.0);
    }

    #[test]
    fn remaining_time_formats_short_and_long() {
        assert_eq!(fmt_remaining(0.0), "0s");
        assert_eq!(fmt_remaining(0.4), "1s");
        assert_eq!(fmt_remaining(-3.0), "0s");
        assert_eq!(fmt_remaining(12.1), "13s");
        assert_eq!(fmt_remaining(58.2), "59s");
        assert_eq!(fmt_remaining(59.2), "1m 00s");
        assert_eq!(fmt_remaining(60.0), "1m 00s");
        assert_eq!(fmt_remaining(65.4), "1m 06s");
    }
}
