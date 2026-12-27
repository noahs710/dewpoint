use crate::app::{modal, short, CurveEditor, DabApp};
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::curve::{slug, summarize_temps, Curve, Interp, Keyframe};
use dewpoint_core::engine::Op;
use dewpoint_core::scoring::TracePoint;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};

/// Translucent white surface for hand-painted glass.
fn frost_fill(a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, a)
}

fn frost_line(a: u8) -> Stroke {
    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, a))
}

fn code_well() -> Frame {
    glass_tint(10, field_fill())
}

enum EdResult {
    Keep,
    Cancel,
    Save(Curve),
}

pub struct LiveOverlay<'a> {
    pub trace: &'a [TracePoint],
    pub elapsed_s: f64,
}

impl DabApp {
    pub(crate) fn page_curves(&mut self, ui: &mut Ui) {
        let snap = self.snap.clone();
        ScrollArea::vertical().id_salt("page_curves").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
            // Top toolbar
            ui.horizontal(|ui| {
                let s = &snap;
                if self.curve_editor.is_some() {
                    ui.label(RichText::new("CURVE EDITOR").font(inter_med(11.0)).color(primary()));
                    ui.label(RichText::new("Drag keyframes on the chart · double-click to add · right-click to remove").font(inter(12.0)).color(MUTED));
                } else {
                    ui.label(RichText::new(format!("{} curves · {} custom · {}", s.curves.len(), s.curves.iter().filter(|c| !c.builtin).count(), if s.curve_run.is_some() { "governor running" } else { "governor idle" })).font(inter(12.5)).color(MUTED));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.curve_editor.is_none() {
                        if button(ui, &format!("{}  Import code", egui_phosphor::regular::DOWNLOAD_SIMPLE), Btn::Dark, 0.0).clicked() {
                            self.show_import = true;
                            self.import_error.clear();
                        }
                        if button(ui, &format!("{}  New Curve", egui_phosphor::regular::PLUS), Btn::Primary, 0.0).clicked() {
                            let id = unique_id(&snap.curves, "new-curve");
                            let name = unique_name(&snap.curves, "New Curve", None);
                            let curve = Curve {
                                id,
                                name,
                                description: "Custom curve - drag the keyframes to taste.".into(),
                                keyframes: vec![Keyframe::new(0.0, 470.0, Interp::Smooth), Keyframe::new(20.0, 505.0, Interp::Linear)],
                                duration_s: 45.0,
                                tags: vec!["custom".into()],
                                builtin: false,
                                created_at: String::new(),
                            };
                            self.curve_editor = Some(CurveEditor { curve, selected_kf: 0, is_new: true });
                            self.curve_drag = None;
                        }
                    }
                });
            });

            let total_w = ui.available_width();
            let lib_w = 268.0_f32.min(total_w * 0.3);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                // Library
                ui.allocate_ui_with_layout(Vec2::new(lib_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(lib_w);
                    self.curve_library(ui, &snap);
                });
                ui.add_space(2.0);
                // Stage / editor
                let stage_w = (total_w - lib_w - 16.0).max(480.0);
                ui.allocate_ui_with_layout(Vec2::new(stage_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(stage_w);
                    if self.curve_editor.is_some() {
                        let mut ed = self.curve_editor.take().unwrap();
                        let res = self.curve_editor_ui(ui, &mut ed, &snap);
                        match res {
                            EdResult::Keep => self.curve_editor = Some(ed),
                            EdResult::Cancel => { self.curve_editor = None; self.curve_drag = None; }
                            EdResult::Save(c) => {
                                self.curve_editor = None;
                                self.curve_drag = None;
                                self.selected_curve = c.id.clone();
                                self.cmd(Op::SaveCurve { curve: c });
                            }
                        }
                    } else {
                        self.curve_viewer(ui, &snap);
                    }
                });
            });
        });
    }

    fn curve_library(&mut self, ui: &mut Ui, snap: &dewpoint_core::snapshot::Snapshot) {
        show_glass(ui, glass(12), |ui| {
            ui.set_width(ui.available_width());
            let mut clicked: Option<String> = None;
            let running_id = snap.curve_run.as_ref().map(|r| r.curve_id.clone());
            let builtins: Vec<&Curve> = snap.curves.iter().filter(|c| c.builtin).collect();
            let customs: Vec<&Curve> = snap.curves.iter().filter(|c| !c.builtin).collect();
            section_label(ui, "Built-in presets");
            ui.add_space(2.0);
            for c in builtins {
                if curve_list_item(ui, c, self.selected_curve == c.id && self.curve_editor.is_none(), running_id.as_deref() == Some(c.id.as_str())) {
                    clicked = Some(c.id.clone());
                }
            }
            ui.add_space(8.0);
            section_label(ui, &format!("My curves ({})", customs.len()));
            ui.add_space(2.0);
            if customs.is_empty() {
                Frame::new()
                    .fill(frost_fill(7))
                    .stroke(frost_line(16))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new("No custom curves yet. Hit New Curve or import a share code.").font(inter(11.5)).color(MUTED)).wrap());
                    });
            }
            for c in customs {
                if curve_list_item(ui, c, self.selected_curve == c.id && self.curve_editor.is_none(), running_id.as_deref() == Some(c.id.as_str())) {
                    clicked = Some(c.id.clone());
                }
            }
            if let Some(id) = clicked {
                self.selected_curve = id;
                if self.curve_editor.is_some() {
                    self.curve_editor = None;
                }
            }
        });
    }

    fn curve_viewer(&mut self, ui: &mut Ui, snap: &dewpoint_core::snapshot::Snapshot) {
        let running = snap.curve_run.as_ref();
        let shown_id = running.map(|r| r.curve_id.clone()).unwrap_or_else(|| self.selected_curve.clone());
        let Some(curve) = snap.curves.iter().find(|c| c.id == shown_id).cloned() else {
            show_glass(ui, glass(18), |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Select a curve from the library.").font(inter(14.0)).color(MUTED));
            });
            return;
        };
        let is_running = running.is_some();
        let mut action: Option<&'static str> = None;

        show_glass(ui, glass(18), |ui| {
            ui.set_width(ui.available_width());
            // Header
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 3.0);
                    ui.set_max_width((ui.available_width() - 320.0).max(140.0));
                    ui.label(RichText::new(&curve.name).font(inter_semi(22.0)).color(TEXT));
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    ui.horizontal(|ui| {
                        if is_running {
                            if let Some(r) = running {
                                pill(ui, &format!("{}  {}", egui_phosphor::regular::CIRCLE, r.phase.label().to_uppercase()), secondary(), alpha(secondary(), 0.15));
                                pill(ui, &format!("DRIVER · {}", r.driver.to_uppercase()), iris(), alpha(iris(), 0.17));
                            }
                        } else {
                            pill(ui, &format!("{:.0}S SESH", curve.duration_s), primary(), alpha(primary(), 0.14));
                            for tag in curve.tags.iter().take(2) {
                                pill(ui, tag, MUTED, frost_fill(14));
                            }
                            if curve.builtin {
                                pill(ui, "PRESET", iris_hi(), alpha(iris(), 0.15));
                            }
                        }
                    });
                });
            });
            ui.label(RichText::new(if curve.description.is_empty() { summarize_temps(&curve) } else { curve.description.clone() }).font(inter(12.5)).color(MUTED));
            let w = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 300.0), Sense::hover());
            let overlay = if let Some(r) = running {
                if r.phase == dewpoint_core::snapshot::CurvePhase::Running {
                    Some(LiveOverlay { trace: &snap.trace, elapsed_s: r.elapsed_s })
                } else {
                    None
                }
            } else {
                None
            };
            paint_curve_canvas(ui.painter(), rect, &curve, None, overlay.as_ref(), false, None);
            ui.add_space(2.0);
            // Legend
            ui.horizontal(|ui| {
                legend(ui, "Curve setpoint", primary());
                legend(ui, "Chamber actual", secondary());
                legend(ui, "Keyframe", Color32::from_white_alpha(235));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{} keyframes · {}", curve.keyframes.len(), summarize_temps(&curve))).font(mono(10.5)).color(DIM));
                });
            });
            ui.add_space(4.0);
            // Glass stat tiles
            let gap = 8.0;
            let tw = ((ui.available_width() - gap * 3.0) / 4.0).floor();
            let (elapsed, setpoint, actual, remaining) = if let Some(r) = running {
                (r.elapsed_s, r.setpoint_f, snap.live.temp_f, r.remaining_s)
            } else {
                (0.0, curve.sample(0.0), snap.live.temp_f, curve.duration_s)
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                stat_tile(ui, tw, "ELAPSED TIME", &fmt_secs(elapsed), TEXT);
                stat_tile(ui, tw, "CURVE SETPOINT", &format!("{:.0}°F", setpoint), primary_hi());
                stat_tile(ui, tw, if snap.live.heating || running.is_some() { "ACTUAL BOWL" } else { "CHAMBER" }, &format!("{:.0}°F", actual), secondary());
                stat_tile(ui, tw, if running.is_some() { "REMAINING" } else { "DURATION" }, &fmt_secs(remaining), TEXT);
            });
            ui.add_space(6.0);
            // Actions
            if is_running {
                if button(ui, &format!("{}  Abort Curve", egui_phosphor::fill::STOP), Btn::Danger, 200.0).clicked() {
                    action = Some("stop");
                }
                if let Some(r) = running {
                    if !r.message.is_empty() {
                        ui.add_space(2.0);
                        info_line(ui, egui_phosphor::regular::INFO, secondary(), &r.message, MUTED);
                    }
                }
            } else {
                let connected = snap.connection.status == dewpoint_core::snapshot::ConnStatus::Connected;
                let heating = snap.live.heating;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    ui.add_enabled_ui(connected && !heating, |ui| {
                        if button(ui, &format!("{}  Run Curve", egui_phosphor::fill::PLAY), Btn::Primary, 190.0).clicked() {
                            action = Some("run");
                        }
                    });
                    if button(ui, &format!("{}  Edit", egui_phosphor::regular::PENCIL_SIMPLE), Btn::Soft, 0.0).clicked() {
                        action = Some("edit");
                    }
                    if button(ui, &format!("{}  Duplicate", egui_phosphor::regular::COPY), Btn::Dark, 0.0).clicked() {
                        action = Some("dup");
                    }
                    if button(ui, &format!("{}  Share", egui_phosphor::regular::SHARE_NETWORK), Btn::Dark, 0.0).clicked() {
                        action = Some("share");
                    }
                    if !curve.builtin {
                        if button(ui, &format!("{}  Delete", egui_phosphor::regular::TRASH), Btn::Danger, 0.0).clicked() {
                            action = Some("delete");
                        }
                    }
                });
                ui.add_space(2.0);
                if !connected {
                    info_line(ui, egui_phosphor::regular::WARNING, GOLD, "Pair or connect a device first - the governor drives the live chamber setpoint.", MUTED);
                } else if heating {
                    info_line(ui, egui_phosphor::regular::WARNING, GOLD, "Stop the current session before starting a curve run.", MUTED);
                } else {
                    info_line(ui, egui_phosphor::regular::INFO, DIM, "Curve runs use slot 4 as a scratch profile and restore it afterwards.", MUTED);
                }
            }
            ui.add_space(4.0);
            divider(ui);
            ui.add_space(6.0);
            // Keyframe strip
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for (i, kf) in curve.sorted().iter().enumerate() {
                    let txt = format!("#{}  {:.0}s · {:.0}°F · {}", i + 1, kf.t, kf.temp_f, kf.interp.label());
                    glass_capsule(ui, &txt, mix(TEXT, MUTED, 0.2));
                }
            });
        });

        match action {
            Some("run") => self.cmd(Op::RunCurve { id: curve.id.clone() }),
            Some("stop") => self.cmd(Op::StopCurve),
            Some("edit") => {
                self.curve_editor = Some(CurveEditor { curve: curve.clone(), selected_kf: 0, is_new: false });
                self.curve_drag = None;
            }
            Some("dup") => {
                let snap_curves = &snap.curves;
                let mut c = curve.clone();
                c.builtin = false;
                c.name = unique_name(snap_curves, &format!("{} copy", curve.name), None);
                c.id = unique_id(snap_curves, &slug(&c.name));
                c.created_at = String::new();
                self.selected_curve = c.id.clone();
                self.cmd(Op::SaveCurve { curve: c });
            }
            Some("share") => {
                let code = curve.share_code();
                self.share_popup = Some((curve.id.clone(), code));
                self.cmd(Op::MarkCurveShared { id: curve.id.clone() });
            }
            Some("delete") => {
                self.cmd(Op::DeleteCurve { id: curve.id.clone() });
            }
            _ => {}
        }
    }

    fn curve_editor_ui(&mut self, ui: &mut Ui, ed: &mut CurveEditor, snap: &dewpoint_core::snapshot::Snapshot) -> EdResult {
        let mut result = EdResult::Keep;
        let mut add_kf = false;
        let mut remove_kf = false;
        let mut save_clicked = false;
        let mut cancel_clicked = false;
        show_glass(ui, glass_tint(18, iris()), |ui| {
            ui.set_width(ui.available_width());
            // Name + description
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
                    ui.add(egui::TextEdit::singleline(&mut ed.curve.name).font(inter_semi(21.0)).frame(Frame::NONE).desired_width(340.0).hint_text("Curve name").text_color(Color32::WHITE));
                    ui.add(egui::TextEdit::singleline(&mut ed.curve.description).font(inter(12.5)).frame(Frame::NONE).desired_width(440.0).hint_text("Description").text_color(mix(TEXT, MUTED, 0.3)));
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    ui.horizontal(|ui| {
                        pill(ui, &format!("{:.0}S SESH", ed.curve.duration_s), primary(), alpha(primary(), 0.14));
                        if ed.is_new {
                            pill(ui, "NEW CURVE", secondary(), alpha(secondary(), 0.15));
                        }
                    });
                });
            });
            ui.add_space(6.0);
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 300.0), Sense::click_and_drag());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            // Interaction: plot mapping must match paint_curve_canvas.
            let plot = canvas_plot(rect);
            let (t_min, t_max) = (0.0_f64, ed.curve.duration_s.max(15.0));
            let (y_min, y_max) = (350.0_f64, 600.0_f64);
            let to_px = |t: f64, temp: f64| -> egui::Pos2 {
                egui::pos2(
                    plot.left() + ((t - t_min) / (t_max - t_min)).clamp(0.0, 1.0) as f32 * plot.width(),
                    plot.bottom() - ((temp - y_min) / (y_max - y_min)).clamp(0.0, 1.0) as f32 * plot.height(),
                )
            };
            let from_px = |pos: egui::Pos2| -> (f64, f64) {
                let tx = ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64;
                let ty = ((plot.bottom() - pos.y) / plot.height()).clamp(0.0, 1.0) as f64;
                (t_min + tx * (t_max - t_min), y_min + ty * (y_max - y_min))
            };
            // Sort on entry to make indices stable while editing.
            if ed.curve.keyframes.len() > 1 && ed.curve.keyframes.windows(2).any(|w| w[1].t < w[0].t) {
                ed.curve.keyframes.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
            }
            if ed.selected_kf >= ed.curve.keyframes.len() {
                ed.selected_kf = ed.curve.keyframes.len().saturating_sub(1);
            }
            let kfs = &mut ed.curve.keyframes;
            let primary_down = ui.input(|i| i.pointer.primary_down());
            if resp.double_clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let (t, temp) = from_px(pos);
                    if kfs.len() < 24 {
                        // reject if too close to an existing keyframe
                        let too_close = kfs.iter().any(|k| (k.t - t).abs() < 0.6);
                        if !too_close && t >= 0.5 && t <= t_max - 0.5 {
                            let idx = kfs.iter().position(|k| k.t > t).unwrap_or(kfs.len());
                            // Inherit the interpolation of the segment being split, like the
                            // Add keyframe button, so inserting a keyframe never changes the shape.
                            let interp = if idx > 0 { kfs[idx - 1].interp } else { Interp::Smooth };
                            kfs.insert(idx, Keyframe::new((t * 10.0).round() / 10.0, (temp * 10.0).round() / 10.0, interp));
                            ed.selected_kf = idx;
                        }
                    }
                }
            } else if primary_down && (resp.drag_started() || resp.is_pointer_button_down_on()) {
                if let Some(pos) = resp.interact_pointer_pos() {
                    if self.curve_drag.is_none() {
                        if let Some((i, _)) = kfs.iter().enumerate().map(|(i, k)| (i, to_px(k.t, k.temp_f).distance(pos))).filter(|(_, d)| *d <= 18.0).min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)) {
                            self.curve_drag = Some(i);
                            ed.selected_kf = i;
                        }
                    }
                    if let Some(i) = self.curve_drag {
                        if i < kfs.len() {
                            let (t, mut temp) = from_px(pos);
                            // Keyframe 0 stays pinned at 0 s; others keep 0.5 s spacing when there is
                            // room, otherwise centre in the gap so ordering is never broken.
                            let t = if i == 0 { 0.0 } else { clamp_kf_time(kfs, i, t, t_max) };
                            temp = temp.clamp(350.0, 590.0);
                            kfs[i].t = t;
                            kfs[i].temp_f = (temp * 10.0).round() / 10.0;
                            ed.selected_kf = i;
                        }
                    }
                }
            }
            if resp.drag_stopped() || !primary_down {
                self.curve_drag = None;
            }
            if resp.secondary_clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    if let Some((i, _)) = kfs.iter().enumerate().map(|(i, k)| (i, to_px(k.t, k.temp_f).distance(pos))).filter(|(_, d)| *d <= 18.0).min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)) {
                        if kfs.len() > 2 && kfs[i].t > 0.0 {
                            kfs.remove(i);
                            ed.selected_kf = ed.selected_kf.min(kfs.len() - 1);
                        }
                    }
                }
            }
            paint_curve_canvas(ui.painter(), rect, &ed.curve, Some(ed.selected_kf), None, true, Some(resp.id));
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                legend(ui, "Drag keyframes", Color32::from_white_alpha(220));
                legend(ui, "Double-click chart: add keyframe", primary());
                legend(ui, "Right-click keyframe: remove", DIM);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{} keyframes", ed.curve.keyframes.len())).font(mono(10.5)).color(DIM));
                });
            });
            ui.add_space(6.0);

            // Selected keyframe panel (inner glass well)
            Frame::new()
                .fill(frost_fill(11))
                .stroke(frost_line(20))
                .corner_radius(CornerRadius::same(20))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        section_label(ui, &format!("Selected keyframe #{}", ed.selected_kf + 1));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button_sized(ui, &format!("{}  Remove", egui_phosphor::regular::TRASH), Btn::Ghost, 0.0, 28.0).clicked() {
                                remove_kf = true;
                            }
                            if button_sized(ui, &format!("{}  Add keyframe", egui_phosphor::regular::PLUS), Btn::Dark, 0.0, 28.0).clicked() {
                                add_kf = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    let len = ed.curve.keyframes.len();
                    let idx = ed.selected_kf.min(len.saturating_sub(1));
                    let slider_hi = ed.curve.duration_s.max(15.0);
                    let (lo_t, hi_t) = if len == 0 || idx == 0 {
                        (0.0, slider_hi)
                    } else {
                        let prev = ed.curve.keyframes[idx - 1].t;
                        let next = ed.curve.keyframes.get(idx + 1).map(|k| k.t).unwrap_or(slider_hi);
                        let soft_lo = prev + 0.5;
                        let soft_hi = if idx + 1 < len { next - 0.5 } else { next };
                        if soft_lo <= soft_hi {
                            (soft_lo, soft_hi)
                        } else {
                            // Tight keyframes (e.g. from an imported curve): stay between neighbours.
                            let mid = prev + (next - prev) * 0.5;
                            (mid, mid)
                        }
                    };
                    let kf = &mut ed.curve.keyframes[idx];
                    ui.columns(2, |cols| {
                        cols[0].horizontal(|ui| {
                            ui.label(RichText::new("Time").font(inter(12.0)).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("{:.1} s", kf.t)).font(mono(12.0)).color(secondary()));
                            });
                        });
                        slider_style(&mut cols[0], secondary());
                        cols[0].spacing_mut().slider_width = cols[0].available_width() - 8.0;
                        cols[0].add_enabled(idx > 0, egui::Slider::new(&mut kf.t, lo_t..=hi_t.max(lo_t)).show_value(false));
                        cols[1].horizontal(|ui| {
                            ui.label(RichText::new("Temperature").font(inter(12.0)).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("{:.0}°F", kf.temp_f)).font(mono(12.0)).color(primary_hi()));
                            });
                        });
                        slider_style(&mut cols[1], primary());
                        cols[1].spacing_mut().slider_width = cols[1].available_width() - 8.0;
                        cols[1].add(egui::Slider::new(&mut kf.temp_f, 350.0..=590.0).show_value(false));
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Segment leaves as").font(inter(12.0)).color(MUTED));
                        for interp in Interp::ALL {
                            if chip(ui, interp.label(), kf.interp == interp, primary()).clicked() {
                                kf.interp = interp;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    // Duration
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Session duration").font(inter(12.0)).color(MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.0} s", ed.curve.duration_s)).font(mono(12.0)).color(TEXT));
                        });
                    });
                    let last_t = ed.curve.keyframes.iter().map(|k| k.t).fold(0.0_f64, f64::max);
                    let min_dur = last_t.max(15.0).min(120.0);
                    slider_style(ui, secondary());
                    ui.spacing_mut().slider_width = ui.available_width() - 8.0;
                    ui.add(egui::Slider::new(&mut ed.curve.duration_s, min_dur..=120.0).show_value(false));
                    ui.add_space(8.0);
                    // Keyframe strip
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        let count = ed.curve.keyframes.len();
                        for i in 0..count {
                            let k = &ed.curve.keyframes[i];
                            let txt = format!("#{}  {:.1}s · {:.0}°F", i + 1, k.t, k.temp_f);
                            if chip(ui, &txt, i == ed.selected_kf, primary()).clicked() {
                                ed.selected_kf = i;
                            }
                        }
                    });
                });
            ui.add_space(6.0);
            divider(ui);
            ui.add_space(6.0);
            // Footer
            ui.horizontal(|ui| {
                if button(ui, "Cancel", Btn::Ghost, 0.0).clicked() {
                    cancel_clicked = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, &format!("{}  Save Curve", egui_phosphor::regular::CHECK), Btn::Primary, 180.0).clicked() {
                        save_clicked = true;
                    }
                    ui.label(RichText::new(format!("Runs on slot 4 · {} safe range 350-590°F", summarize_temps(&ed.curve))).font(inter(11.5)).color(DIM));
                });
            });
        });

        if add_kf && ed.curve.keyframes.len() < 24 {
            let idx = ed.selected_kf.min(ed.curve.keyframes.len().saturating_sub(1));
            let cur = ed.curve.keyframes[idx].clone();
            let next_t = ed.curve.keyframes.get(idx + 1).map(|k| k.t).unwrap_or(ed.curve.duration_s);
            if next_t - cur.t > 1.2 {
                let mut new_kf = Keyframe::new(((cur.t + next_t) * 0.5 * 10.0).round() / 10.0, cur.temp_f, self.new_kf_interp);
                new_kf.interp = cur.interp;
                ed.curve.keyframes.insert(idx + 1, new_kf);
                ed.selected_kf = idx + 1;
            } else {
                self.toast("Not enough room between keyframes - drag one or lengthen the session.", GOLD);
            }
        }
        if remove_kf {
            let idx = ed.selected_kf;
            if ed.curve.keyframes.len() > 2 && idx < ed.curve.keyframes.len() && !(idx == 0 && ed.curve.keyframes[idx].t <= 0.0) {
                ed.curve.keyframes.remove(idx);
                ed.selected_kf = ed.selected_kf.min(ed.curve.keyframes.len() - 1);
            } else if idx == 0 {
                let cur = ed.curve.keyframes.get(0).cloned();
                if let Some(mut k) = cur {
                    k.t = 0.0;
                    ed.curve.keyframes[0] = k;
                    self.toast("The first keyframe is pinned at 0s.", GOLD);
                }
            } else {
                self.toast("A curve needs at least 2 keyframes.", GOLD);
            }
        }
        if cancel_clicked {
            result = EdResult::Cancel;
        }
        if save_clicked {
            self.curve_drag = None;
            let mut c = ed.curve.clone();
            c.builtin = false;
            c.keyframes.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
            if c.keyframes.first().map(|k| k.t > 0.01).unwrap_or(false) {
                // keep first keyframe at its time; validation allows any first t within 0..120
            }
            let last_t = c.keyframes.iter().map(|k| k.t).fold(0.0_f64, f64::max);
            if c.duration_s < last_t {
                c.duration_s = last_t.ceil().min(120.0);
            }
            c.name = c.name.trim().to_string();
            let ignore = if c.id.is_empty() { None } else { Some(c.id.clone()) };
            c.name = unique_name(&snap.curves, &c.name, ignore.as_deref());
            if c.id.is_empty() {
                c.id = unique_id(&snap.curves, &slug(&c.name));
            }
            match c.clone().validate_and_fix() {
                Ok(fixed) => {
                    result = EdResult::Save(fixed);
                }
                Err(e) => {
                    let msg = format!("Curve not saved: {e}");
                    self.toast(msg, RED);
                }
            }
        }
        result
    }

    // ---------------------------------------------------------------- modals

    pub(crate) fn import_modal(&mut self, ctx: &egui::Context) {
        if !self.show_import {
            return;
        }
        let mut close = false;
        let mut do_import = false;
        let mut code = self.import_code.clone();
        let err = self.import_error.clone();
        let outside = modal(ctx, "import_modal", 500.0, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                    ui.label(RichText::new("Import a curve").font(inter_semi(21.0)).color(Color32::WHITE));
                    ui.label(RichText::new("Paste a DEW1- share code to add it to your library.").font(inter(12.5)).color(MUTED));
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    if button_sized(ui, egui_phosphor::regular::X, Btn::Ghost, 34.0, 32.0).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(8.0);
            code_well().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::TextEdit::multiline(&mut code)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .font(mono(12.0))
                        .text_color(TEXT)
                        .hint_text("DEW1-...")
                        .frame(Frame::NONE),
                );
            });
            ui.add_space(8.0);
            let parsed = Curve::from_share_code(&code).ok();
            if !err.is_empty() {
                info_line(ui, egui_phosphor::regular::WARNING, RED, &err, RED);
            } else if let Some(c) = &parsed {
                let line = format!("Detected: {} · {} · {:.0}s", c.name, summarize_temps(c), c.duration_s);
                info_line(ui, egui_phosphor::regular::CHECK, GREEN, &line, GREEN);
            } else {
                info_line(ui, egui_phosphor::regular::INFO, DIM, "Share codes start with DEW1- and carry a checksum.", MUTED);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if button(ui, &format!("{}  Import", egui_phosphor::regular::DOWNLOAD_SIMPLE), Btn::Primary, 150.0).clicked() {
                    do_import = true;
                }
                if button(ui, "Cancel", Btn::Ghost, 0.0).clicked() {
                    close = true;
                }
            });
        });
        self.import_code = code;
        if do_import {
            let raw_code = self.import_code.clone();
            match Curve::from_share_code(&raw_code) {
                Ok(c) => {
                    let snap_curves = &self.snap.curves;
                    let mut c = c;
                    c.builtin = false;
                    c.id.clear();
                    let base = slug(&c.name);
                    let id = unique_id(snap_curves, &base);
                    c.id = id.clone();
                    c.name = unique_name(snap_curves, &c.name, None);
                    c.created_at = String::new();
                    self.cmd(Op::ImportCurve { code: raw_code });
                    self.selected_curve = id;
                    self.show_import = false;
                    self.import_code.clear();
                    self.import_error.clear();
                }
                Err(e) => {
                    self.import_error = format!("{e}");
                }
            }
        }
        if close || outside {
            self.show_import = false;
            self.import_error.clear();
        }
    }

    pub(crate) fn share_modal(&mut self, ctx: &egui::Context) {
        let Some((id, code)) = self.share_popup.clone() else { return };
        let name = self.snap.curves.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_else(|| "Curve".into());
        let mut close = false;
        let mut copied = false;
        let mut import_this = false;
        let outside = modal(ctx, "share_modal", 520.0, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                    ui.label(RichText::new(format!("Share '{}'", name)).font(inter_semi(21.0)).color(Color32::WHITE));
                    ui.label(RichText::new("Anyone using Dewpoint can import this code from Heat Curve Studio > Import code.").font(inter(12.5)).color(MUTED));
                });
                ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                    if button_sized(ui, egui_phosphor::regular::X, Btn::Ghost, 34.0, 32.0).clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(8.0);
            section_label(ui, "Share code");
            ui.add_space(2.0);
            code_well().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(&code).font(mono(12.0)).color(TEXT)).wrap());
            });
            ui.add_space(8.0);
            info_line(ui, egui_phosphor::regular::INFO, DIM, "The code contains the curve keyframes, interpolation modes, name and description with a checksum.", DIM);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if button(ui, &format!("{}  Copy code", egui_phosphor::regular::COPY), Btn::Primary, 160.0).clicked() {
                    ui.ctx().copy_text(code.clone());
                    copied = true;
                }
                if button(ui, "Close", Btn::Dark, 0.0).clicked() {
                    close = true;
                }
                if button(ui, "Import as copy", Btn::Ghost, 0.0).clicked() {
                    import_this = true;
                }
            });
        });
        if copied {
            self.toast("Curve share code copied to clipboard.", GREEN);
        }
        if import_this {
            self.show_import = true;
            self.import_code = code;
            self.import_error.clear();
            self.share_popup = None;
            return;
        }
        if close || outside {
            self.share_popup = None;
        }
    }
}

/// Final time for keyframe `i` dragged to raw time `t`: rounded to 0.1 s, at least 0.5 s from
/// its neighbours when there is room, otherwise centred in the gap, and always strictly between
/// the neighbouring keyframes and within 0..=t_max. Keyframe 0 is pinned at 0 s by the caller.
fn clamp_kf_time(kfs: &[Keyframe], i: usize, t: f64, t_max: f64) -> f64 {
    let len = kfs.len();
    if i == 0 || i >= len {
        return 0.0;
    }
    let prev = kfs[i - 1].t;
    let last = i + 1 >= len;
    let next = if last { t_max } else { kfs[i + 1].t };
    if !(next > prev) {
        return kfs[i].t.clamp(0.0, t_max);
    }
    let soft_lo = prev + 0.5;
    let soft_hi = if last { t_max } else { next - 0.5 };
    if soft_lo <= soft_hi {
        let rounded = (t.clamp(soft_lo, soft_hi) * 10.0).round() / 10.0;
        let margin = ((next - prev) * 0.25).min(0.05);
        let lo = prev + margin;
        let hi = if last { t_max } else { next - margin };
        rounded.clamp(lo, hi.max(lo))
    } else {
        prev + (next - prev) * 0.5
    }
}

pub fn unique_id(curves: &[Curve], base: &str) -> String {
    let base = if base.is_empty() { "curve" } else { base };
    let taken = |id: &str| curves.iter().any(|c| c.id == id) || Curve::builtin_presets().iter().any(|c| c.id == id);
    if !taken(base) {
        return base.to_string();
    }
    for n in 2..1000 {
        let cand = format!("{base}-{n}");
        if !taken(&cand) {
            return cand;
        }
    }
    format!("{base}-x")
}

pub fn unique_name(curves: &[Curve], wanted: &str, ignore_id: Option<&str>) -> String {
    let wanted = wanted.trim();
    let base: String = if wanted.is_empty() { "Untitled Curve".to_string() } else { wanted.chars().take(48).collect() };
    let taken = |name: &str| curves.iter().any(|c| Some(c.id.as_str()) != ignore_id && c.name.eq_ignore_ascii_case(name));
    if !taken(&base) {
        return base;
    }
    for n in 2..1000 {
        let cand = format!("{} {}", base.chars().take(44).collect::<String>(), n);
        if !taken(&cand) {
            return cand;
        }
    }
    base
}

fn legend(ui: &mut Ui, label: &str, col: Color32) {
    let galley = ui.painter().layout_no_wrap(label.to_owned(), inter(11.5), MUTED);
    let w = 20.0 + galley.size().x;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
    let p = ui.painter();
    let c = egui::pos2(rect.left() + 5.0, rect.center().y);
    p.circle_filled(c, 6.0, alpha(col, 0.16));
    p.circle_filled(c, 3.4, col);
    p.galley(egui::pos2(rect.left() + 16.0, rect.center().y - galley.size().y * 0.5), galley, MUTED);
}

fn info_line(ui: &mut Ui, glyph: &str, glyph_col: Color32, text: &str, text_col: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).font(icon(12.5)).color(glyph_col));
        ui.add(egui::Label::new(RichText::new(text).font(inter(11.5)).color(text_col)).wrap());
    });
}

fn glass_capsule(ui: &mut Ui, text: &str, fg: Color32) -> Response {
    let font = inter_med(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let size = Vec2::new(galley.size().x + 22.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(13), frost_fill(13));
    p.rect_stroke(rect, CornerRadius::same(13), frost_line(20), StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2.0, galley, fg);
    resp
}

fn curve_list_item(ui: &mut Ui, c: &Curve, selected: bool, running: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let hovered = resp.hovered();
    let r = CornerRadius::same(18);
    if selected {
        p.rect_filled(rect, r, alpha(primary(), 0.11));
        p.rect_stroke(rect, r, Stroke::new(1.0, alpha(primary(), 0.48)), StrokeKind::Inside);
    } else if hovered {
        p.rect_filled(rect, r, frost_fill(13));
        p.rect_stroke(rect, r, frost_line(22), StrokeKind::Inside);
    }
    focus_ring(p, &resp, 18);
    let name_col = if selected { primary_hi() } else if running { secondary() } else if hovered { TEXT } else { mix(TEXT, MUTED, 0.35) };
    p.text(rect.left_top() + Vec2::new(14.0, 17.0), Align2::LEFT_CENTER, short(&c.name, ((w - 52.0) / 7.2).max(10.0) as usize), inter_med(13.0), name_col);
    p.text(rect.left_top() + Vec2::new(14.0, 36.0), Align2::LEFT_CENTER, format!("{} · {:.0}s", short(&summarize_temps(c), 18), c.duration_s), mono(10.0), MUTED);
    let dot = egui::pos2(rect.right() - 16.0, rect.center().y);
    if running {
        let t = ui.input(|i| i.time) as f32;
        let pulse = 0.55 + 0.45 * (t * 5.0).sin();
        p.circle_filled(dot, 7.5, alpha(secondary(), 0.16 * pulse));
        p.circle_filled(dot, 4.0, alpha(secondary(), 0.55 + 0.45 * pulse));
    } else if !c.builtin {
        p.circle_filled(dot, 3.0, alpha(primary(), 0.88));
        p.circle_stroke(dot, 5.0, Stroke::new(1.0, alpha(primary(), 0.24)));
    }
    resp.clicked()
}

fn stat_tile(ui: &mut Ui, width: f32, label: &str, value: &str, value_col: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 68.0), Sense::hover());
    let p = ui.painter();
    let r = CornerRadius::same(14);
    p.rect_filled(rect, r, frost_fill(10));
    p.rect_stroke(rect, r, frost_line(24), StrokeKind::Inside);
    p.text(rect.left_top() + Vec2::new(14.0, 21.0), Align2::LEFT_CENTER, label, inter_semi(10.5), DIM);
    p.text(rect.left_top() + Vec2::new(14.0, 44.0), Align2::LEFT_CENTER, value, mono_bold(19.0), value_col);
}

pub fn canvas_plot(rect: Rect) -> Rect {
    Rect::from_min_max(egui::pos2(rect.left() + 44.0, rect.top() + 14.0), egui::pos2(rect.right() - 20.0, rect.bottom() - 30.0))
}

/// Paint the curve editor / stage canvas. Y range 350..600°F, X range 0..duration.
pub fn paint_curve_canvas(p: &egui::Painter, rect: Rect, curve: &Curve, selected_kf: Option<usize>, live: Option<&LiveOverlay>, editable: bool, _hover_id: Option<egui::Id>) {
    let plot = canvas_plot(rect);
    // glass plot well
    let well = rect;
    let well_r = CornerRadius::same(16);
    p.rect_filled(well, well_r, field_fill());
    p.rect_stroke(well, well_r, frost_line(24), StrokeKind::Inside);
    let (y_min, y_max) = (350.0_f64, 600.0_f64);
    let dur = curve.duration_s.max(15.0);
    let y_of = |temp: f64| -> f32 { plot.bottom() - ((temp - y_min) / (y_max - y_min)).clamp(0.0, 1.0) as f32 * plot.height() };
    let x_of = |t: f64| -> f32 { plot.left() + (t / dur).clamp(0.0, 1.0) as f32 * plot.width() };
    // horizontal grid
    let mut temp = 350.0;
    while temp <= 600.0 + 0.1 {
        let y = y_of(temp);
        p.line_segment([egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)], Stroke::new(1.0, frost_fill(18)));
        p.text(egui::pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, format!("{:.0}", temp), mono(11.0), DIM);
        temp += 50.0;
    }
    // vertical grid
    let steps = [2.0, 5.0, 10.0, 15.0, 20.0, 30.0, 40.0];
    let step = steps.iter().cloned().find(|s| dur / s <= 8.0).unwrap_or(40.0);
    let mut t = 0.0;
    while t <= dur + 0.01 {
        let x = x_of(t);
        p.line_segment([egui::pos2(x, plot.top()), egui::pos2(x, plot.bottom())], Stroke::new(1.0, frost_fill(if t == 0.0 { 24 } else { 13 })));
        p.text(egui::pos2(x, plot.bottom() + 7.0), Align2::CENTER_TOP, format!("{:.0}s", t), mono(11.0), DIM);
        t += step;
    }
    let clipped = p.with_clip_rect(plot.expand(2.0));
    // curve samples
    let samples = 110usize;
    let pts: Vec<egui::Pos2> = (0..=samples).map(|i| { let tt = dur * i as f64 / samples as f64; egui::pos2(x_of(tt), y_of(curve.sample(tt))) }).collect();
    fill_under(&clipped, &pts, plot.bottom(), alpha(primary(), 0.12), alpha(primary(), 0.0));
    clipped.line(pts.clone(), egui::epaint::PathStroke::new(7.0, alpha(primary(), 0.08)));
    clipped.line(pts, egui::epaint::PathStroke::new(2.8, primary()));
    // live overlay
    if let Some(lv) = live {
        if let Some(last) = lv.trace.last() {
            let offset = last.t - lv.elapsed_s;
            let lpts: Vec<egui::Pos2> = lv.trace.iter().filter_map(|pt| {
                let x_t = pt.t - offset;
                if x_t < 0.0 || x_t > dur + 0.5 { None } else { Some(egui::pos2(x_of(x_t), y_of(pt.actual_f))) }
            }).collect();
            if lpts.len() >= 2 {
                clipped.line(lpts.clone(), egui::epaint::PathStroke::new(9.0, alpha(secondary(), 0.08)));
                clipped.line(lpts.clone(), egui::epaint::PathStroke::new(2.6, secondary()));
                if let Some(lp) = lpts.last() {
                    clipped.circle_filled(*lp, 11.0, alpha(secondary(), 0.20));
                    clipped.circle_filled(*lp, 5.5, alpha(secondary(), 0.32));
                    clipped.circle_filled(*lp, 4.5, Color32::WHITE);
                    clipped.circle_filled(*lp, 2.2, secondary());
                }
            }
        }
        // dashed glass cursor at elapsed time
        let cx = x_of(lv.elapsed_s);
        let mut y = plot.top();
        while y < plot.bottom() {
            let y2 = (y + 7.0).min(plot.bottom());
            p.line_segment([egui::pos2(cx, y), egui::pos2(cx, y2)], Stroke::new(1.4, alpha(Color32::WHITE, 0.62)));
            y += 12.0;
        }
        let galley = p.layout_no_wrap(format!("{:.0}s", lv.elapsed_s), mono_bold(10.0), INK);
        let csize = Vec2::new((galley.size().x + 16.0).max(40.0), 20.0);
        let cx_center = cx.clamp(plot.left() + csize.x * 0.5 + 2.0, plot.right() - csize.x * 0.5 - 2.0);
        let cr = Rect::from_center_size(egui::pos2(cx_center, plot.top() + 12.0), csize);
        p.rect_filled(cr, CornerRadius::same(10), secondary());
        p.galley(cr.center() - galley.size() / 2.0, galley, INK);
    }
    // keyframes
    let sorted = curve.sorted();
    for (i, kf) in sorted.iter().enumerate() {
        let pos = egui::pos2(x_of(kf.t), y_of(kf.temp_f));
        let sel = selected_kf == Some(i);
        if sel {
            p.circle_filled(pos, 16.0, alpha(primary(), 0.16));
            p.circle_stroke(pos, 16.0, Stroke::new(1.0, alpha(primary(), 0.32)));
        } else {
            p.circle_filled(pos, 9.5, Color32::from_rgba_unmultiplied(8, 6, 16, 80));
        }
        let rad = if sel { 8.0 } else { 6.0 };
        p.circle_filled(pos, rad, if sel { primary() } else { Color32::from_rgba_unmultiplied(18, 16, 32, 235) });
        p.circle_stroke(pos, rad, Stroke::new(2.0, if sel { primary() } else { TEXT }));
        if sel {
            p.circle_filled(egui::pos2(pos.x - 2.4, pos.y - 2.6), 1.8, alpha(Color32::WHITE, 0.55));
        }
        if sel || editable {
            // label capsule
            let label = format!("{:.1}s · {:.0}°F", kf.t, kf.temp_f);
            let txt_col = if sel { INK } else { alpha(Color32::WHITE, 0.86) };
            let galley = p.layout_no_wrap(label, mono(if sel { 10.5 } else { 10.0 }), txt_col);
            let size = galley.size() + Vec2::new(14.0, 6.0);
            let mut lpos = pos + Vec2::new(14.0, -30.0);
            lpos.x = lpos.x.min(plot.right() - size.x - 2.0).max(plot.left() + 2.0);
            lpos.y = lpos.y.max(plot.top() + 2.0).max(rect.top() + 2.0);
            let lrect = Rect::from_min_size(lpos, size);
            if sel {
                p.rect_filled(lrect, CornerRadius::same(9), primary());
                p.rect_stroke(lrect, CornerRadius::same(9), Stroke::new(1.0, alpha(Color32::WHITE, 0.55)), StrokeKind::Inside);
            } else {
                p.rect_filled(lrect, CornerRadius::same(9), Color32::from_rgba_unmultiplied(15, 13, 26, 225));
                p.rect_stroke(lrect, CornerRadius::same(9), frost_line(34), StrokeKind::Inside);
            }
            p.galley(lrect.center() - galley.size() / 2.0, galley, txt_col);
        }
    }
}
