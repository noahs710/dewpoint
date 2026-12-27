use crate::app::{short, DabApp, SessionFilter};
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::engine::Op;
use dewpoint_core::scoring::SessionKind;
use dewpoint_core::snapshot::SessionSummary;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};

const W_SOFT: Color32 = Color32::from_rgba_premultiplied(13, 13, 13, 13);
const W_HOVER: Color32 = Color32::from_rgba_premultiplied(23, 23, 23, 23);
const W_LINE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
const W_LINE_HI: Color32 = Color32::from_rgba_premultiplied(44, 44, 44, 44);
const W_LABEL: Color32 = MUTED;

fn well(radius: u8, fill_alpha: u8, line_alpha: u8, pad: i8) -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, fill_alpha))
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, line_alpha)))
        .corner_radius(CornerRadius::same(radius))
        .inner_margin(Margin::same(pad))
}

/// Translucent glass tile painted directly for exact column sizing.
fn paint_tile(p: &egui::Painter, rect: egui::Rect, fill: Color32, edge: Color32, stroke_w: f32) {
    p.rect_filled(rect, CornerRadius::same(18), fill);
    p.rect_stroke(rect, CornerRadius::same(18), Stroke::new(stroke_w, edge), StrokeKind::Inside);
    sheen(p, rect.shrink(1.0), 17, 0.042);
}

impl DabApp {
    pub(crate) fn page_sessions(&mut self, ui: &mut Ui) {
        let snap = self.snap.clone();
        ScrollArea::vertical().id_salt("page_sessions").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
            // Summary tiles
            let stats = &snap.stats;
            let tiles: [(&str, String, String, Color32); 6] = [
                (egui_phosphor::fill::FLAME, "Total Sessions".into(), format!("{}", stats.total_sessions), secondary()),
                (egui_phosphor::fill::TROPHY, "Best Score".into(), if stats.best_grade.is_empty() { "-".into() } else { format!("{:.1} · {}", stats.best_score, stats.best_grade) }, GOLD),
                (egui_phosphor::fill::TARGET, "Average Score".into(), format!("{:.1}", stats.avg_score), secondary()),
                (egui_phosphor::fill::TIMER, "Time Dabbled".into(), fmt_long(stats.total_time_s), secondary()),
                (egui_phosphor::fill::LIGHTNING, "Total XP".into(), format!("{}", stats.total_xp), iris()),
                (egui_phosphor::fill::CALENDAR, "Day streak".into(), format!("{} days", stats.streak_days), iris()),
            ];
            let tile_gap = 10.0;
            let tw = ((ui.available_width() - 5.0 * tile_gap) / 6.0).floor();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(tile_gap, tile_gap);
                for (glyph, label, value, col) in &tiles {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(tw, 76.0), Sense::hover());
                    let p = ui.painter();
                    paint_tile(p, rect, W_SOFT, W_LINE, 1.0);
                    let side = if tw < 160.0 { 28.0 } else { 36.0 };
                    let tr = egui::Rect::from_min_size(rect.left_center() + Vec2::new(10.0, -side * 0.5), Vec2::splat(side));
                    p.rect_filled(tr, CornerRadius::same(12), alpha(*col, 0.09));
                    p.rect_stroke(tr, CornerRadius::same(12), Stroke::new(1.0, alpha(*col, 0.17)), StrokeKind::Inside);
                    p.text(tr.center(), Align2::CENTER_CENTER, *glyph, icon_fill(18.0), *col);
                    p.text(rect.left_top() + Vec2::new(side + 20.0, 23.0), Align2::LEFT_CENTER, short(label, 16), inter_med(11.0), W_LABEL);
                    p.text(rect.left_top() + Vec2::new(side + 20.0, 47.0), Align2::LEFT_CENTER, short(value, 15), inter_semi(if tw < 160.0 { 14.0 } else { 15.5 }), TEXT);
                }
            });

            // Filters
            ui.horizontal(|ui| {
                if chip(ui, &format!("All  {}", snap.sessions.len()), self.session_filter == SessionFilter::All, primary()).clicked() {
                    self.session_filter = SessionFilter::All;
                }
                let n_prof = snap.sessions.iter().filter(|s| s.kind == SessionKind::Profile).count();
                let n_curve = snap.sessions.iter().filter(|s| s.kind == SessionKind::Curve).count();
                if chip(ui, &format!("Profiles  {}", n_prof), self.session_filter == SessionFilter::Profile, primary()).clicked() {
                    self.session_filter = SessionFilter::Profile;
                }
                if chip(ui, &format!("Heat curves  {}", n_curve), self.session_filter == SessionFilter::Curve, primary()).clicked() {
                    self.session_filter = SessionFilter::Curve;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new("Session scores use device telemetry. Draw consistency is estimated when the signal is clear.").font(inter(11.5)).color(DIM));
                });
            });

            let filtered: Vec<SessionSummary> = snap
                .sessions
                .iter()
                .filter(|s| match self.session_filter {
                    SessionFilter::All => true,
                    SessionFilter::Profile => s.kind == SessionKind::Profile,
                    SessionFilter::Curve => s.kind == SessionKind::Curve,
                })
                .cloned()
                .collect();

            if filtered.is_empty() {
                show_glass(ui, glass(22), |ui| {
                    ui.set_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        ui.add_space(16.0);
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                        let p = ui.painter();
                        radial_glow(p, rect.center(), 52.0, primary(), 0.20);
                        p.rect_filled(rect, CornerRadius::same(20), alpha(primary(), 0.14));
                        p.rect_stroke(rect, CornerRadius::same(20), Stroke::new(1.0, alpha(primary(), 0.30)), StrokeKind::Inside);
                        p.text(rect.center(), Align2::CENTER_CENTER, egui_phosphor::fill::CLOCK_COUNTER_CLOCKWISE, icon_fill(26.0), primary());
                        ui.add_space(12.0);
                        ui.allocate_ui_with_layout(Vec2::new(540.0, 0.0), Layout::top_down(Align::Center), |ui| {
                            ui.label(RichText::new("No sessions yet").font(inter_semi(21.0)).color(TEXT));
                            ui.add_space(4.0);
                            ui.label(RichText::new("Start a session from the Control Deck, or run a curve in Heat Curve Studio. When it ends, the trace and telemetry score are saved here.").font(inter(13.0)).color(MUTED));
                            ui.add_space(10.0);
                            if button(ui, &format!("{}  Go to Control Deck", egui_phosphor::regular::GAUGE), Btn::Primary, 200.0).clicked() {
                                self.tab = crate::app::Tab::Dashboard;
                            }
                        });
                        ui.add_space(16.0);
                    });
                });
                return;
            }

            let total_w = ui.available_width();
            let list_w = ((total_w * 0.44) - 6.0).clamp(380.0, 560.0);
            let detail_w = (total_w - list_w - 12.0).max(420.0);
            let mut pick: Option<String> = None;
            let mut delete: Option<String> = None;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                // List
                ui.allocate_ui_with_layout(Vec2::new(list_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(list_w);
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for s in filtered.iter().take(80) {
                        let selected = self.selected_session.as_deref() == Some(s.id.as_str());
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(list_w, 80.0), Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        if resp.clicked() {
                            pick = Some(s.id.clone());
                        }
                        let gcol = grade_color(&s.grade);
                        let p = ui.painter();
                        let hovered = resp.hovered();
                        let fill = if selected { alpha(primary(), 0.10) } else if hovered { W_HOVER } else { W_SOFT };
                        let edge = if selected { alpha(primary(), 0.62) } else if hovered { W_LINE_HI } else { W_LINE };
                        paint_tile(p, rect, fill, edge, if selected { 1.4 } else { 1.0 });
                        focus_ring(p, &resp, 18);
                        // grade badge
                        let gr = egui::Rect::from_min_size(rect.left_center() + Vec2::new(12.0, -23.0), Vec2::splat(46.0));
                        p.rect_filled(gr, CornerRadius::same(14), alpha(gcol, 0.15));
                        p.rect_stroke(gr, CornerRadius::same(14), Stroke::new(1.0, alpha(gcol, 0.36)), StrokeKind::Inside);
                        p.text(gr.center(), Align2::CENTER_CENTER, &s.grade, mono_bold(17.5), gcol);
                        // text
                        let kind_col = if s.kind == SessionKind::Curve { iris() } else { secondary() };
                        let x0 = rect.left() + 70.0;
                        // Keep the title clear of the right-hand score column.
                        let title_max = (((list_w - 70.0 - 14.0 - 84.0) / 8.2).floor() as usize).clamp(12, 34);
                        p.text(egui::pos2(x0, rect.top() + 20.0), Align2::LEFT_CENTER, short(&s.title, title_max), inter_semi(14.0), TEXT);
                        p.text(egui::pos2(x0, rect.top() + 40.0), Align2::LEFT_CENTER, format!("{} · {}", short_time(&s.started_at), fmt_secs(s.duration_s)), mono(10.5), DIM);
                        let mut x = x0;
                        let tags_limit_x = rect.right() - 14.0 - 88.0;
                        let mut shown_tags = 0usize;
                        for tag in s.tags.iter().take(2) {
                            let rem = tags_limit_x - x;
                            if rem < 44.0 {
                                break;
                            }
                            // short() adds "...", so reserve space for 3 extra characters plus chip padding.
                            let fit = (((rem - 16.0) / 5.6).floor() as usize).saturating_sub(2).min(18);
                            if fit < 4 {
                                break;
                            }
                            let txt = short(tag, fit);
                            let tw_tag = txt.chars().count() as f32 * 5.6 + 16.0;
                            if tw_tag > rem {
                                break;
                            }
                            let tr = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 55.0), Vec2::new(tw_tag, 17.0));
                            p.rect_filled(tr, CornerRadius::same(9), alpha(kind_col, 0.13));
                            p.text(tr.center(), Align2::CENTER_CENTER, txt, inter_med(10.0), mix(kind_col, Color32::WHITE, 0.25));
                            x += tw_tag + 5.0;
                            shown_tags += 1;
                        }
                        if s.tags.len() > shown_tags && tags_limit_x - x >= 24.0 {
                            p.text(egui::pos2(x + 2.0, rect.top() + 63.5), Align2::LEFT_CENTER, format!("+{}", s.tags.len() - shown_tags), mono(9.5), MUTED);
                        }
                        // right score
                        p.text(rect.right_top() + Vec2::new(-14.0, 27.0), Align2::RIGHT_CENTER, format!("{:.1}", s.total), mono_bold(18.0), gcol);
                        p.text(rect.right_top() + Vec2::new(-14.0, 50.0), Align2::RIGHT_CENTER, format!("{:.0}°F · +{} XP", s.target_temp_f, s.xp), mono(10.0), MUTED);
                    }
                });
                // Detail
                ui.allocate_ui_with_layout(Vec2::new(detail_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(detail_w);
                    let detail = self.session_detail.clone();
                    let Some(d) = detail else {
                        show_glass(ui, glass(18), |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                                let p = ui.painter();
                                p.rect_filled(r, CornerRadius::same(14), alpha(iris(), 0.14));
                                p.rect_stroke(r, CornerRadius::same(14), Stroke::new(1.0, alpha(iris(), 0.30)), StrokeKind::Inside);
                                p.text(r.center(), Align2::CENTER_CENTER, egui_phosphor::regular::CHART_LINE_UP, icon(19.0), iris());
                                ui.add_space(2.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 3.0);
                                    ui.label(RichText::new("Session detail").font(inter_med(14.0)).color(TEXT));
                                    ui.label(RichText::new("Select a session to inspect its trace and scoring breakdown.").font(inter(12.5)).color(MUTED));
                                });
                            });
                        });
                        return;
                    };
                    // Two-step delete: the first click arms the button for 4 seconds, the second click deletes.
                    let confirm_id = egui::Id::unique(("confirm_del_session", d.id.as_str()));
                    let now_t = ui.input(|i| i.time);
                    let armed_until = ui.ctx().data(|dat| dat.get_temp::<f64>(confirm_id));
                    let armed = armed_until.map(|t| t > now_t).unwrap_or(false);
                    if armed {
                        let left = (armed_until.unwrap_or(now_t) - now_t).max(0.01);
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left));
                    } else if armed_until.is_some() {
                        ui.ctx().data_mut(|dat| dat.remove::<f64>(confirm_id));
                    }
                    let gcol = grade_color(d.grade());
                    show_glass(ui, glass(18), |ui| {
                        let inner_w = ui.available_width();
                        ui.set_width(inner_w);
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let (rect, _) = ui.allocate_exact_size(Vec2::new(84.0, 84.0), Sense::hover());
                            let p = ui.painter();
                            radial_glow(p, rect.center(), 54.0, gcol, 0.22);
                            p.circle_filled(rect.center(), 38.0, alpha(gcol, 0.12));
                            p.circle_stroke(rect.center(), 35.0, Stroke::new(2.6, gcol));
                            p.circle_stroke(rect.center(), 29.0, Stroke::new(1.0, alpha(gcol, 0.28)));
                            p.text(rect.center(), Align2::CENTER_CENTER, d.grade(), mono_bold(28.0), gcol);
                            let right_w = 144.0;
                            let info_w = (ui.available_width() - right_w - 12.0).max(144.0);
                            ui.allocate_ui_with_layout(Vec2::new(info_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(info_w);
                                ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                                ui.add(egui::Label::new(RichText::new(d.display_title()).font(inter_semi(21.0)).color(TEXT)).truncate());
                                let kind_txt = if d.kind == SessionKind::Curve { "heat curve" } else if d.profile_slot.is_some() { "flash profile" } else { "profile" };
                                ui.add(egui::Label::new(RichText::new(format!("{} · {} · {}", short_time(&d.started_at), d.device_name, kind_txt)).font(inter(12.0)).color(MUTED)).truncate());
                                ui.add_space(2.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                                    for tag in d.tags() {
                                        pill(ui, tag, mix(primary(), Color32::WHITE, 0.3), alpha(primary(), 0.13));
                                    }
                                });
                            });
                            ui.allocate_ui_with_layout(Vec2::new(right_w, 84.0), Layout::top_down(Align::Max), |ui| {
                                ui.set_width(right_w);
                                ui.horizontal(|ui| {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(RichText::new("/ 100").font(mono(11.0)).color(DIM));
                                        ui.label(RichText::new(format!("{:.1}", d.total())).font(mono_bold(27.0)).color(TEXT));
                                    });
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(format!("+{} XP", d.xp())).font(mono(11.0)).color(MUTED));
                                });
                                ui.add_space(2.0);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let label = if armed {
                                        "Confirm delete".to_string()
                                    } else {
                                        format!("{}  Delete", egui_phosphor::regular::TRASH)
                                    };
                                    let tip = if armed {
                                        "Click again to permanently delete this session"
                                    } else {
                                        "Delete this session (asks to confirm)"
                                    };
                                    if button_sized(ui, &label, Btn::Danger, 0.0, 28.0).on_hover_text(tip).clicked() {
                                        if armed {
                                            delete = Some(d.id.clone());
                                            ui.ctx().data_mut(|dat| dat.remove::<f64>(confirm_id));
                                        } else {
                                            ui.ctx().data_mut(|dat| dat.insert_temp(confirm_id, now_t + 4.0));
                                        }
                                    }
                                });
                            });
                        });
                        // Chart in a translucent well
                        ui.add_space(2.0);
                        let w = ui.available_width();
                        let (well_rect, _) = ui.allocate_exact_size(Vec2::new(w, 226.0), Sense::hover());
                        {
                            let p = ui.painter();
                            p.rect_filled(well_rect, CornerRadius::same(16), field_fill());
                            p.rect_stroke(well_rect, CornerRadius::same(16), Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14)), StrokeKind::Inside);
                        }
                        let accent = secondary();
                        let ctx = ChartCtx {
                            trace: &d.trace,
                            planned_s: d.planned_duration_s.max(15.0),
                            accent,
                            fallback_target: None,
                            active: false,
                            y_min: 70.0,
                            y_max: 644.0,
                            show_target: true,
                        };
                        paint_live_chart(ui.painter(), well_rect.shrink2(Vec2::new(8.0, 6.0)), &ctx);
                        if let Some(sc) = &d.score {
                            ui.add_space(2.0);
                            ui.columns(2, |cols| {
                                cols[0].spacing_mut().item_spacing.y = 4.0;
                                cols[1].spacing_mut().item_spacing.y = 4.0;
                                crate::app::score_panel(&mut cols[0], [sc.stability, sc.precision, sc.extraction, sc.completion, sc.smoothness], sc.draw_estimate);
                                cols[1].add_space(4.0);
                                well(12, 8, 14, 10).show(&mut cols[1], |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                                    ui.label(RichText::new(format!("{:.0}°F avg · {:.0}°F peak", sc.metrics.avg_temp_f, sc.metrics.max_temp_f)).font(mono(11.0)).color(TEXT));
                                    ui.label(RichText::new(format!("{:.1}°F tracking error · {:.1}°F spread", sc.metrics.mean_abs_error_f, sc.metrics.stability_f)).font(mono(10.5)).color(MUTED));
                                });
                            });
                            ui.add_space(4.0);
                            well(14, 10, 16, 12).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(&sc.summary).font(inter(12.0)).color(mix(TEXT, MUTED, 0.35)));
                            });
                            ui.add_space(2.0);
                            let tiles: [(&str, String); 4] = [
                                ("AVG TEMP", format!("{:.0}°F", sc.metrics.avg_temp_f)),
                                ("EXTRACTION", format!("{:.0}%", sc.metrics.extraction_pct)),
                                ("DURATION", fmt_secs(sc.metrics.duration_s)),
                                ("SAMPLES", format!("{}", sc.metrics.samples)),
                            ];
                            let m_gap = 8.0;
                            let mtw = ((ui.available_width() - 3.0 * m_gap) / 4.0).floor();
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(m_gap, m_gap);
                                for (l, v) in &tiles {
                                    let (r, _) = ui.allocate_exact_size(Vec2::new(mtw, 56.0), Sense::hover());
                                    let p = ui.painter();
                                    p.rect_filled(r, CornerRadius::same(16), W_SOFT);
                                    p.rect_stroke(r, CornerRadius::same(16), Stroke::new(1.0, W_LINE), StrokeKind::Inside);
                                    p.text(r.left_top() + Vec2::new(12.0, 18.0), Align2::LEFT_CENTER, *l, inter_med(9.0), Color32::from_rgba_unmultiplied(255, 255, 255, 115));
                                    p.text(r.left_top() + Vec2::new(12.0, 38.0), Align2::LEFT_CENTER, v, mono_bold(14.0), TEXT);
                                }
                            });
                        }
                    });
                });
            });
            if let Some(id) = pick {
                self.selected_session = Some(id.clone());
                self.session_detail_for = Some(id.clone());
                self.session_detail = self.engine.session_detail(&id);
            }
            if let Some(id) = delete {
                self.cmd(Op::DeleteSession { id: id.clone() });
                // Fall back immediately if the deleted session was open in the detail pane.
                if self.selected_session.as_deref() == Some(id.as_str()) {
                    self.selected_session = None;
                    self.session_detail_for = None;
                    self.session_detail = None;
                }
            }
        });
    }
}

pub fn fmt_long(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}
