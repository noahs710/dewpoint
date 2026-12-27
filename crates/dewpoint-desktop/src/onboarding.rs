//! First-launch onboarding question and repeat-until-connected pairing tutorial.
//!
//! Flow:
//! 1. Fresh install: a blocking glass sheet asks whether the user has paired a Puffco before.
//!    "Yes" records the experience and permanently skips the tutorial.
//!    "No" / "Not sure" records first-time and opens the tutorial right away.
//! 2. Tutorial: shown on every launch while (onboarding_done && !pairing_experienced && !pairing_tutorial_done).
//!    "Skip for now" hides it for this session only, so it returns next launch until a device connects.
//! 3. As soon as a device is connected while the tutorial is still pending (through the tutorial or
//!    anywhere else in the app) the tutorial is marked done and never shown again.

use crate::app::{backdrop, overlay_gloss, sheet_frame, short, DabApp};
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::engine::{Op, SettingsPatch};
use dewpoint_core::ble::ScannedDevice;
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Frame, Id, Label, Layout, Margin, Painter, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};
use egui_phosphor::fill as phf;
use egui_phosphor::regular as ph;

const STATE_ID: &str = "dewpoint_onboarding_state";
const WELCOME_W: f32 = 560.0;
const TUTORIAL_W: f32 = 640.0;
/// If the engine never echoes onboarding_done after an answer, let the question reappear.
const ECHO_TIMEOUT_S: f64 = 4.0;
const CONNECT_HINT: &str = "Turn Bluetooth off and on, move closer to your device, then scan again. If it still fails, hold the button until it blinks blue again and retry.";

#[derive(Clone, Default)]
struct ObState {
    /// The user answered the welcome question locally (hides it before the snapshot echo lands).
    answered: bool,
    /// Chosen branch: true = has used Puffco.app / Puffsn0w before.
    answered_yes: bool,
    answered_at: f64,
    /// Auto-scan fired once when the tutorial first appeared.
    scan_requested: bool,
    /// "Skip for now": hides the tutorial for this session only (never persisted).
    skipped: bool,
    /// Connection completion persisted (one-shot cmd and toast guard).
    done_sent: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Branch {
    Experienced,
    FirstTime,
}

#[allow(dead_code)]
pub fn show(app: &mut DabApp, ctx: &egui::Context) {
    let id = Id::unique(STATE_ID);
    let mut st: ObState = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let now = ctx.input(|i| i.time);

    let onboarding_done = app.snap.settings.onboarding_done;
    if st.answered && !onboarding_done && now - st.answered_at > ECHO_TIMEOUT_S {
        st.answered = false;
        st.answered_yes = false;
    }

    let show_question = !onboarding_done && !st.answered;
    // Pending on the snapshot, or locally right after "No" / "Not sure" while the settings write echoes.
    let tutorial_pending = if onboarding_done {
        !app.snap.settings.pairing_experienced && !app.snap.settings.pairing_tutorial_done
    } else {
        st.answered && !st.answered_yes
    };

    // Connected while the tutorial is still pending: the device is paired properly, mark it done.
    if tutorial_pending && !st.done_sent && app.connected() {
        st.done_sent = true;
        app.cmd(Op::UpdateSettings(Box::new(SettingsPatch { pairing_tutorial_done: Some(true), ..Default::default() })));
        if !st.skipped {
            let name = app.snap.device.as_ref().map(|d| short(&d.name, 28)).unwrap_or_else(|| "your Puffco".to_string());
            app.toast(format!("{}  Connected to {} - you're all set.", ph::CHECK_CIRCLE, name), GREEN);
        }
    }

    if show_question {
        // Step one owns the screen: keep the device picker from sitting open underneath it.
        app.show_connect = false;
        let mut choice: Option<Branch> = None;
        draw_question(ctx, &mut choice);
        if let Some(b) = choice {
            st.answered = true;
            st.answered_yes = b == Branch::Experienced;
            st.answered_at = now;
            let patch = match b {
                Branch::Experienced => SettingsPatch {
                    onboarding_done: Some(true),
                    pairing_experienced: Some(true),
                    pairing_tutorial_done: Some(true),
                    ..Default::default()
                },
                Branch::FirstTime => SettingsPatch {
                    onboarding_done: Some(true),
                    pairing_experienced: Some(false),
                    pairing_tutorial_done: Some(false),
                    ..Default::default()
                },
            };
            app.cmd(Op::UpdateSettings(Box::new(patch)));
        }
    } else if tutorial_pending && !st.skipped && !st.done_sent {
        if !st.scan_requested {
            st.scan_requested = true;
            if !app.snap.scan.scanning {
                app.cmd(Op::Scan);
            }
        }
        let snap = app.snap.clone();
        let mut skipped = false;
        let mut scan_clicked = false;
        let mut connect_id: Option<String> = None;
        draw_tutorial(ctx, &snap, &mut skipped, &mut scan_clicked, &mut connect_id);
        if skipped {
            st.skipped = true;
            app.toast("Pairing tutorial hidden for now - open Connect device from the sidebar anytime.", MUTED);
        }
        if scan_clicked {
            app.cmd(Op::Scan);
        }
        if let Some(dev_id) = connect_id {
            app.cmd(Op::Connect { id: dev_id });
        }
    }

    ctx.data_mut(|d| d.insert_temp(id, st));
}

// ------------------------------------------------------------------ sheets

fn max_sheet_scroll_h(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().height() - 100.0).max(200.0)
}

fn sheet_chrome(ui: &Ui, rect: Rect) {
    let p = ui.painter();
    p.rect_stroke(rect.expand(1.0), CornerRadius::same(29), Stroke::new(1.0, alpha(Color32::WHITE, 0.07)), StrokeKind::Outside);
    overlay_gloss(p, rect, 28);
}

fn draw_question(ctx: &egui::Context, choice: &mut Option<Branch>) {
    backdrop(ctx, "onboarding_dim", 196, 226, false);
    egui::Area::new(Id::unique("onboarding_welcome"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let out = sheet_frame(26).show(ui, |ui| {
                ui.set_width(WELCOME_W);
                ScrollArea::vertical()
                    .max_height(max_sheet_scroll_h(ctx))
                    .id_salt("onboarding_welcome_scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        welcome_body(ui, choice);
                    });
            });
            sheet_chrome(ui, out.response.rect);
        });
}

fn welcome_body(ui: &mut Ui, choice: &mut Option<Branch>) {
    ui.spacing_mut().item_spacing.y = 10.0;

    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        brand_mark(ui, 58.0);
        ui.add_space(4.0);
        ui.label(RichText::new("Welcome to Dewpoint").font(sg_bold(28.0)).color(TEXT));
        ui.label(RichText::new("One quick question before we start.").font(inter(13.5)).color(MUTED));
    });

    ui.add_space(6.0);

    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 12))
        .stroke(Stroke::new(1.0, alpha(Color32::WHITE, 0.10)))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
            ui.horizontal(|ui| {
                icon_tile(ui, ph::LIGHTBULB, alpha(primary(), 0.14), primary(), 34.0);
                ui.add(Label::new(RichText::new("Have you used Puffco.app or Puffsn0w with your device before?").font(inter_semi(16.0)).color(TEXT)).wrap());
            });
            ui.add(Label::new(RichText::new("This only decides whether we show the pairing tutorial. Dewpoint never connects to the internet.").font(inter(12.0)).color(MUTED)).wrap());
        });

    ui.add_space(2.0);
    let w = ui.available_width();
    if button_sized(ui, "Yes, I have", Btn::Primary, w, 44.0).clicked() {
        *choice = Some(Branch::Experienced);
    }
    if button_sized(ui, "No, this is my first time", Btn::Outline(secondary()), w, 44.0).clicked() {
        *choice = Some(Branch::FirstTime);
    }
    if button_sized(ui, "Not sure", Btn::Ghost, w, 32.0).clicked() {
        *choice = Some(Branch::FirstTime);
    }
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("Not sure? We'll show the pairing tutorial - you can skip it anytime.").font(inter(11.0)).color(DIM));
    });

    ui.add_space(2.0);
    divider(ui);
    ui.add_space(2.0);
    info_line(ui, ph::SHIELD_CHECK, secondary(), "Bluetooth only - nothing leaves your computer. You can change this later in Settings.", DIM);
}

fn draw_tutorial(ctx: &egui::Context, snap: &Snapshot, skipped: &mut bool, scan_clicked: &mut bool, connect_id: &mut Option<String>) {
    backdrop(ctx, "onboarding_dim", 196, 226, false);
    egui::Area::new(Id::unique("onboarding_tutorial"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let out = sheet_frame(26).show(ui, |ui| {
                ui.set_width(TUTORIAL_W);
                ScrollArea::vertical()
                    .max_height(max_sheet_scroll_h(ctx))
                    .id_salt("onboarding_tutorial_scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        tutorial_body(ui, snap, skipped, scan_clicked, connect_id);
                    });
            });
            sheet_chrome(ui, out.response.rect);
        });
}

// ------------------------------------------------------------------ brand mark

fn brand_mark(ui: &mut Ui, size: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let r = (size * 0.31).round().clamp(6.0, 255.0) as u8;
    p.rect_filled(rect.expand(5.0), CornerRadius::same(r.saturating_add(4)), alpha(primary(), 0.10));
    paint_gradient_squircle(p, rect, r as f32, primary_hi(), secondary());
    // Soft top gloss so the mark matches the glass buttons.
    let top = Rect::from_min_size(rect.min, Vec2::new(rect.width(), rect.height() * 0.46));
    p.rect_filled(top, CornerRadius { nw: r, ne: r, sw: r.min(3), se: r.min(3) }, alpha(Color32::WHITE, 0.20));
    p.rect_stroke(rect.shrink(0.5), CornerRadius::same(r), Stroke::new(1.0, alpha(Color32::WHITE, 0.38)), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, phf::FLAME, icon_fill(size * 0.50), INK);
    rect
}

/// Rounded-rect mesh with a smooth two-colour gradient (top-left to bottom-right).
fn paint_gradient_squircle(p: &Painter, rect: Rect, r: f32, c0: Color32, c1: Color32) {
    let color_at = |pos: Pos2| -> Color32 {
        let tx = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let ty = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        mix(c0, c1, (tx * 0.40 + ty * 0.60).clamp(0.0, 1.0))
    };
    const SEG: usize = 7;
    let corners = [
        (Pos2::new(rect.left() + r, rect.top() + r), 180.0_f32),
        (Pos2::new(rect.right() - r, rect.top() + r), 270.0),
        (Pos2::new(rect.right() - r, rect.bottom() - r), 0.0),
        (Pos2::new(rect.left() + r, rect.bottom() - r), 90.0),
    ];
    let mut rim: Vec<Pos2> = Vec::with_capacity(4 * (SEG + 1));
    for (c, start) in corners {
        for i in 0..=SEG {
            let ang = (start + 90.0 * i as f32 / SEG as f32).to_radians();
            rim.push(c + Vec2::new(ang.cos(), ang.sin()) * r);
        }
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), color_at(rect.center()));
    for pt in &rim {
        mesh.colored_vertex(*pt, color_at(*pt));
    }
    let n = rim.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(egui::Shape::mesh(mesh));
}

// ------------------------------------------------------------------ tutorial

fn tutorial_body(ui: &mut Ui, snap: &Snapshot, skipped: &mut bool, scan_clicked: &mut bool, connect_id: &mut Option<String>) {
    ui.spacing_mut().item_spacing.y = 10.0;

    let scanning = snap.scan.scanning;
    let connecting = snap.connection.status == ConnStatus::Connecting;
    let failed = snap.connection.status == ConnStatus::Error;
    let connected = snap.connection.status == ConnStatus::Connected && snap.device.is_some();
    let scanned_once = snap.scan.last_scan.is_some();
    let puffco: Vec<&ScannedDevice> = snap.scan.devices.iter().filter(|d| d.is_puffco).collect();
    let other_count = snap.scan.devices.len().saturating_sub(puffco.len());

    let step1_done = scanning || scanned_once;
    let step2_done = !puffco.is_empty();
    let step1_active = !scanning && !scanned_once;
    let step2_active = (scanning || scanned_once) && !step2_done && !connecting && !failed;
    let step3_active = step2_done || connecting || failed;

    // Header
    ui.horizontal(|ui| {
        icon_tile(ui, ph::BLUETOOTH, alpha(secondary(), 0.16), secondary(), 46.0);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new("Pair your Puffco").font(sg_bold(21.0)).color(TEXT));
            ui.label(RichText::new("For CARTA 2 / Sport preview, skip this guide and use the main device picker.").font(inter(12.0)).color(MUTED));
        });
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            if button_sized(ui, &format!("{}  Skip for now", ph::X), Btn::Ghost, 0.0, 30.0).clicked() {
                *skipped = true;
            }
        });
    });

    // Step 1
    step_frame(step1_active, primary()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        step_layout(ui, 1, step1_done, primary(), |ui| {
            ui.label(RichText::new("Put your device in pairing mode").font(inter_semi(15.0)).color(TEXT));
            ui.add(Label::new(RichText::new("Hold the button on your Puffco until it blinks blue.").font(inter(13.0)).color(MUTED)).wrap());
            tip_row(ui, "Make sure it's charged and not connected to another phone or tablet.");
        });
    });

    // Step 2
    step_frame(step2_active, primary()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        step_layout(ui, 2, step2_done, primary(), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Scan").font(inter_semi(15.0)).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_scan = !scanning && !connecting;
                    let label = if scanning {
                        format!("{}  Scanning...", ph::SPINNER)
                    } else {
                        format!("{}  Scan for devices", ph::MAGNIFYING_GLASS)
                    };
                    ui.add_enabled_ui(can_scan, |ui| {
                        if button_sized(ui, &label, Btn::Primary, 0.0, 34.0).clicked() {
                            *scan_clicked = true;
                        }
                    });
                });
            });
            ui.add(Label::new(RichText::new("Press scan to look for your Puffco, then pick it from the list below.").font(inter(13.0)).color(MUTED)).wrap());

            if scanning {
                status_card(ui, secondary(), ph::SPINNER, "Scanning for nearby Bluetooth devices...", None);
            } else if let Some(err) = &snap.scan.error {
                status_card(ui, RED, ph::WARNING, err, Some("Make sure Bluetooth is on, then press Scan for devices again."));
            } else if !snap.scan.bluetooth_on && scanned_once {
                status_card(ui, RED, ph::WARNING, "Bluetooth is off or no Bluetooth adapter was found.", Some("Turn Bluetooth on in Windows settings, then press Scan for devices again."));
            } else if puffco.is_empty() && scanned_once {
                let msg = if other_count > 0 {
                    format!("No Puffco devices yet. We saw {} other Bluetooth device{} nearby, but none looked like a Puffco.", other_count, if other_count == 1 { "" } else { "s" })
                } else {
                    "No devices found yet. Hold the button on your Puffco until it blinks blue, keep it close to your PC, then scan again.".to_string()
                };
                status_card(ui, GOLD, ph::INFO, &msg, None);
            }

            for dev in &puffco {
                device_row(ui, dev, connecting, connect_id);
            }
        });
    });

    // Step 3
    step_frame(step3_active, if failed { RED } else { secondary() }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        step_layout(ui, 3, connected, secondary(), |ui| {
            ui.label(RichText::new("Connect").font(inter_semi(15.0)).color(TEXT));
            ui.add(Label::new(RichText::new("Select your device above. Windows bonds automatically over Bluetooth LE, usually in 2-5 seconds.").font(inter(13.0)).color(MUTED)).wrap());
            connection_status(ui, snap, scanning, connecting, failed, puffco.len());
        });
    });

    // Footer
    ui.add_space(2.0);
    divider(ui);
    ui.add_space(2.0);
    info_line(ui, ph::SHIELD_CHECK, secondary(), "You can reopen the device picker anytime from the sidebar. Bluetooth only - nothing leaves your computer.", DIM);
}

fn step_frame(active: bool, accent: Color32) -> Frame {
    let base = Color32::from_rgba_unmultiplied(255, 255, 255, 12);
    let fill = if active { mix(base, alpha(accent, 0.10), 0.55) } else { base };
    let stroke = if active { alpha(accent, 0.30) } else { alpha(Color32::WHITE, 0.08) };
    Frame::new().fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(CornerRadius::same(20)).inner_margin(Margin::same(16))
}

/// Number badge on the left, step content on the right, top aligned.
fn step_layout(ui: &mut Ui, n: u8, done: bool, accent: Color32, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        step_badge(ui, n, done, accent);
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
            add(ui);
        });
    });
}

fn step_badge(ui: &mut Ui, n: u8, done: bool, accent: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    p.circle_filled(c, 14.0, alpha(accent, if done { 0.20 } else { 0.13 }));
    p.circle_stroke(c, 13.5, Stroke::new(1.0, alpha(accent, if done { 0.60 } else { 0.40 })));
    if done {
        p.text(c, Align2::CENTER_CENTER, phf::CHECK, icon_fill(14.0), accent);
    } else {
        p.text(c, Align2::CENTER_CENTER, n.to_string(), inter_semi(12.5), accent);
    }
}

fn tip_row(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(ph::LIGHTBULB).font(icon(13.0)).color(GOLD));
        ui.add(Label::new(RichText::new(text).font(inter(11.5)).color(MUTED)).wrap());
    });
}

fn info_line(ui: &mut Ui, glyph: &str, glyph_color: Color32, text: &str, text_color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).font(icon(14.0)).color(glyph_color));
        ui.add(Label::new(RichText::new(text).font(inter(11.5)).color(text_color)).wrap());
    });
}

/// Tinted status card with an optional hint line under the message.
fn status_card(ui: &mut Ui, color: Color32, glyph: &str, text: &str, hint: Option<&str>) {
    Frame::new()
        .fill(alpha(color, 0.09))
        .stroke(Stroke::new(1.0, alpha(color, 0.28)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).font(icon(15.0)).color(color));
                ui.add(Label::new(RichText::new(text).font(inter_med(12.5)).color(mix(color, TEXT, 0.55))).wrap());
            });
            if let Some(h) = hint {
                ui.add(Label::new(RichText::new(h).font(inter(11.5)).color(MUTED)).wrap());
            }
        });
}

fn device_row(ui: &mut Ui, dev: &ScannedDevice, connecting: bool, connect_id: &mut Option<String>) {
    let legacy = dev.hint == "legacy";
    let raw_name = if dev.name.trim().is_empty() { "(unnamed device)".to_string() } else { dev.name.clone() };
    let display_name = short(&raw_name, if legacy { 18 } else { 30 });
    let meta = match dev.rssi {
        Some(r) => format!("{}  ·  {} dBm", dev.address, r),
        None => format!("{}  ·  RSSI n/a", dev.address),
    };
    glass_tint(10, if legacy { RED } else { primary() }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(26.0, 34.0), Sense::hover());
            let col = if legacy { GOLD } else { primary() };
            ui.painter().text(r.center(), Align2::CENTER_CENTER, phf::FLAME, icon_fill(20.0), col);
            ui.add_space(2.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
                ui.label(RichText::new(display_name.as_str()).font(inter_med(13.5)).color(TEXT));
                ui.label(RichText::new(meta.as_str()).font(mono(10.0)).color(MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if legacy {
                    ui.add_enabled_ui(false, |ui| {
                        let _ = button_sized(ui, "Connect", Btn::Dark, 84.0, 32.0);
                    });
                    pill(ui, "Update with Puffco app first", RED, alpha(RED, 0.12));
                } else {
                    ui.add_enabled_ui(!connecting, |ui| {
                        if button_sized(ui, "Connect", Btn::Primary, 92.0, 32.0).clicked() {
                            *connect_id = Some(dev.id.clone());
                        }
                    });
                    pill(ui, "Puffco", primary(), alpha(primary(), 0.14));
                }
            });
        });
    });
}

fn connection_status(ui: &mut Ui, snap: &Snapshot, scanning: bool, connecting: bool, failed: bool, puffco_count: usize) {
    if connecting {
        let detail = if snap.connection.detail.trim().is_empty() { "Connecting..." } else { snap.connection.detail.as_str() };
        status_card(ui, primary(), ph::SPINNER, detail, None);
    } else if failed {
        let detail = if snap.connection.detail.trim().is_empty() { "Could not connect to the device." } else { snap.connection.detail.as_str() };
        status_card(ui, RED, ph::WARNING, detail, Some(CONNECT_HINT));
    } else if snap.connection.status == ConnStatus::Connected && snap.device.is_some() {
        status_card(ui, GREEN, ph::CHECK_CIRCLE, "Connected - you're all set.", None);
    } else if puffco_count > 0 {
        status_card(ui, secondary(), ph::PLUGS_CONNECTED, "Your Puffco is listed above - press Connect to pair.", None);
    } else if scanning {
        ui.label(RichText::new("Waiting for scan results...").font(inter(12.0)).color(DIM));
    } else {
        ui.label(RichText::new("Waiting for a device. Once your Puffco appears above, press Connect.").font(inter(12.0)).color(DIM));
    }
}
