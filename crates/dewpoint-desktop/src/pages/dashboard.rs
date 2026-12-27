use crate::app::{short, DabApp, Tab};
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::codec::Rgb;
use dewpoint_core::engine::Op;
use dewpoint_core::fields::OpState;
use dewpoint_core::lantern::{LanternKind, LedParams};
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, CursorIcon, Layout, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2};

impl DabApp {
    pub(crate) fn page_dashboard(&mut self, ui: &mut Ui) {
        let snap = self.snap.clone();
        ScrollArea::vertical().id_salt("page_dashboard").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
            if let Some(carta) = &snap.carta {
                self.dashboard_carta_preview(ui, carta);
                if snap.daily.completed || snap.daily.dismissed {
                    if let Some(op) = daily_card(ui, &snap) { self.cmd(op); }
                }
                return;
            }
            if !self.connected() {
                self.dashboard_disconnected(ui, &snap);
                // Earned and hidden challenges remain manageable from recorded history,
                // without connecting or starting a device session.
                if snap.daily.completed || snap.daily.dismissed {
                    if let Some(op) = daily_card(ui, &snap) { self.cmd(op); }
                }
                return;
            }
            let gap = 12.0;
            let total_w = ui.available_width();
            let left_w = ((total_w - gap) * 0.56).floor().max(470.0);
            let right_w = (total_w - left_w - gap).max(360.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(left_w);
                    self.dash_telemetry(ui, &snap);
                    if let Some(op) = daily_card(ui, &snap) { self.cmd(op); }
                    self.dash_chart(ui, &snap);
                    self.dash_activity(ui, &snap);
                });
                ui.allocate_ui_with_layout(Vec2::new(right_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(right_w);
                    self.dash_profiles(ui, &snap);
                    if snap.session.active && snap.settings.live_scoring && snap.live_score.is_some() {
                        self.live_overlay(&ui.ctx().clone(), Some(ui));
                    } else {
                        self.dash_setpoint(ui, &snap);
                    }
                    self.dash_hardware(ui, &snap);
                    self.dash_lantern(ui, &snap);
                });
            });
        });
    }

    // ------------------------------------------------------------------ no device: glass onboarding

    fn dashboard_disconnected(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let connecting = snap.connection.status == ConnStatus::Connecting;
        let scanning = snap.scan.scanning;
        if connecting || scanning {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        show_glass(ui, glass(24), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 10.0);
            let inner_w = ui.available_width();
            let steps_w = (inner_w * 0.42).clamp(310.0, 460.0);
            let left_w = (inner_w - steps_w - 26.0).max(280.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(26.0, 10.0);
                ui.allocate_ui_with_layout(Vec2::new(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(left_w);
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                    // Brand squircle
                    let (tr, _) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::hover());
                    {
                        let p = ui.painter();
                        radial_glow(p, tr.center(), 96.0, primary(), 0.16);
                        let tile = tr.shrink(4.0);
                        p.rect_filled(tile, CornerRadius::same(25), primary());
                        sheen(p, tile.shrink(1.0), 24, 0.22);
                        p.rect_stroke(tile, CornerRadius::same(25), Stroke::new(1.0, alpha(Color32::WHITE, 0.35)), StrokeKind::Inside);
                        p.text(tile.center(), Align2::CENTER_CENTER, egui_phosphor::fill::FLAME, icon_fill(38.0), INK);
                    }
                    ui.label(RichText::new("Connect your device").font(inter_semi(30.0)).color(TEXT));
                    ui.label(RichText::new("Connect your Puffco over Bluetooth LE, or select a CARTA 2 / Sport for read-only telemetry preview.").font(inter(13.5)).color(MUTED));
                    match snap.connection.status {
                        ConnStatus::Connecting => {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                                spinner(ui, primary(), 16.0);
                                let msg = if snap.connection.detail.trim().is_empty() { "Connecting over Bluetooth LE...".to_string() } else { snap.connection.detail.clone() };
                                ui.label(RichText::new(msg).font(inter(12.5)).color(primary()));
                            });
                        }
                        ConnStatus::Error => {
                            let msg = if snap.connection.detail.trim().is_empty() { "The device could not be reached.".to_string() } else { snap.connection.detail.clone() };
                            notice(ui, RED, "Connection failed", &format!("{msg} Put your Puffco back in pairing mode (blinking blue) and try again."));
                        }
                        _ => {}
                    }
                    if let Some(err) = &snap.scan.error {
                        let sep = if err.trim_end().chars().last().map(|c| matches!(c, '.' | '!' | '?')).unwrap_or(false) { " " } else { ". " };
                        let body = format!("{err}{sep}Check that Bluetooth is on, then press Scan again.");
                        notice(ui, RED, "Scan issue", &body);
                    }
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        ui.add_enabled_ui(!connecting && !scanning, |ui| {
                            let label = if scanning {
                                "Scanning...".to_string()
                            } else if snap.scan.error.is_some() {
                                format!("{}  Scan again", egui_phosphor::regular::MAGNIFYING_GLASS)
                            } else {
                                format!("{}  Scan for devices", egui_phosphor::regular::MAGNIFYING_GLASS)
                            };
                            if button_sized(ui, &label, Btn::Primary, 200.0, 44.0).clicked() {
                                self.cmd(Op::Scan);
                            }
                        });
                        if scanning {
                            spinner(ui, primary(), 18.0);
                            ui.label(RichText::new("Looking for nearby Bluetooth LE devices...").font(inter(12.5)).color(MUTED));
                        } else if snap.scan.devices.is_empty() {
                            ui.label(RichText::new("Bluetooth LE · no cable needed").font(inter(11.5)).color(DIM));
                        }
                    });
                });
                // Numbered setup steps
                ui.allocate_ui_with_layout(Vec2::new(steps_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(steps_w);
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    ui.label(RichText::new("PAIR IN 3 STEPS").font(inter_med(10.5)).color(DIM));
                    let steps: [(Color32, &str, bool); 3] = [
                        (primary(), "Hold the button on your Puffco until it blinks blue (pairing mode).", true),
                        (secondary(), "Press Scan and pick your device from the list.", false),
                        (iris(), "Connect; Windows bonds automatically over Bluetooth LE.", false),
                    ];
                    for (i, (col, text, primary)) in steps.iter().enumerate() {
                        let tw = ui.available_width();
                        let font = if *primary { inter_semi(14.0) } else { inter(12.5) };
                        let body_col = if *primary { TEXT } else { mix(TEXT, MUTED, 0.30) };
                        let pad_x = if *primary { 52.0 } else { 50.0 };
                        let g = ui.painter().layout(text.to_string(), font, body_col, (tw - pad_x - 24.0).max(120.0));
                        let v_pad = if *primary { 30.0 } else { 22.0 };
                        let min_h = if *primary { 62.0 } else { 52.0 };
                        let h = (g.size().y + v_pad).max(min_h);
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(tw, h), Sense::hover());
                        let p = ui.painter();
                        if *primary {
                            p.rect_filled(rect, CornerRadius::same(16), alpha(*col, 0.13));
                            p.rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.3, alpha(*col, 0.55)), StrokeKind::Inside);
                        } else {
                            p.rect_filled(rect, CornerRadius::same(16), white(8));
                            p.rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.0, white(16)), StrokeKind::Inside);
                        }
                        let nc = egui::pos2(rect.left() + 26.0, rect.center().y);
                        if *primary {
                            p.circle_filled(nc, 15.0, *col);
                            p.text(nc, Align2::CENTER_CENTER, format!("{}", i + 1), inter_semi(14.0), INK);
                        } else {
                            p.circle_filled(nc, 13.0, alpha(*col, 0.16));
                            p.circle_stroke(nc, 13.0, Stroke::new(1.0, alpha(*col, 0.45)));
                            p.text(nc, Align2::CENTER_CENTER, format!("{}", i + 1), inter_med(12.5), *col);
                        }
                        p.galley(egui::pos2(rect.left() + pad_x, rect.center().y - g.size().y / 2.0), g, body_col);
                    }
                });
            });
            // Compact scan results
            if !snap.scan.devices.is_empty() {
                ui.add_space(2.0);
                divider(ui);
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("NEARBY DEVICES ({})", snap.scan.devices.len())).font(inter_med(10.5)).color(DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if snap.scan.devices.len() > 4 {
                            if button_sized(ui, &format!("Show all {} devices", snap.scan.devices.len()), Btn::Ghost, 0.0, 26.0).clicked() {
                                self.show_connect = true;
                            }
                        }
                    });
                });
                for dev in snap.scan.devices.iter().take(4) {
                    let dev_col = if dev.is_puffco { primary() } else { MUTED };
                    egui::Frame::new()
                        .fill(if dev.is_puffco { white(12) } else { white(8) })
                        .stroke(Stroke::new(1.0, if dev.is_puffco { alpha(primary(), 0.35) } else { white(18) }))
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                                let (ir, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                                let p = ui.painter();
                                p.rect_filled(ir, CornerRadius::same(11), alpha(dev_col, 0.14));
                                p.text(ir.center(), Align2::CENTER_CENTER, if dev.is_puffco { egui_phosphor::fill::FLAME } else { egui_phosphor::regular::BLUETOOTH }, icon_fill(18.0), dev_col);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 1.0);
                                    ui.label(RichText::new(if dev.name.is_empty() { "(unnamed device)" } else { dev.name.as_str() }).font(inter_med(13.5)).color(TEXT));
                                    ui.label(RichText::new(format!("{} · {} · {}", dev.address, dev.rssi.map(|r| format!("{r} dBm")).unwrap_or_else(|| "RSSI n/a".into()), hint_label(&dev.hint))).font(mono(10.5)).color(MUTED));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if dev.hint == "legacy" {
                                        pill(ui, "Legacy firmware - update first", RED, alpha(RED, 0.12));
                                    } else {
                                        ui.add_enabled_ui(!connecting, |ui| {
                                            if button_sized(ui, if dev.hint == "carta" { "Preview" } else { "Connect" }, if dev.is_puffco || dev.hint == "carta" { Btn::Primary } else { Btn::Dark }, 96.0, 32.0).clicked() {
                                                self.cmd(Op::Connect { id: dev.id.clone() });
                                            }
                                        });
                                    }
                                });
                            });
                        });
                }
            }
        });

        ui.add_space(2.0);
        section_label(ui, "What you get");
        let total_w = ui.available_width();
        let gap = 14.0;
        let cw = ((total_w - gap * 3.0) / 4.0).floor();
        let ch = 196.0;
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, ch), Sense::hover());
        let mut go_tab: Option<Tab> = None;
        let feats: [(&str, &str, &str, Color32, &str, Tab); 4] = [
            (egui_phosphor::fill::GAUGE, "Live telemetry", "Live telemetry while heating: temperature, target, time left, boost and battery level.", primary(), "CONTROL", Tab::Dashboard),
            (egui_phosphor::fill::CHART_LINE_UP, "Heat Curve Studio", "Dynamic curves with linear, smooth and hold segments, driven live and restored afterwards.", iris(), "CURVES", Tab::Curves),
            (egui_phosphor::fill::TROPHY, "Dab scoring & XP", "See how your temperature trace and estimated draw consistency shape your score.", GOLD, "SESSIONS", Tab::Sessions),
            (egui_phosphor::fill::LIGHTBULB, "Lantern & mood lights", "Fifteen ambient effects from candle flicker to aurora, plus palettes, scenes and shows.", PINK, "LANTERN", Tab::Lantern),
        ];
        for (i, (glyph, title, desc, col, tabname, tab)) in feats.into_iter().enumerate() {
            let rect = Rect::from_min_size(row_rect.min + Vec2::new(i as f32 * (cw + gap), 0.0), Vec2::new(cw, ch));
            let resp = ui.interact(rect, ui.scope_id().with(("feature", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if resp.clicked() {
                go_tab = Some(tab);
            }
            let hovered = resp.hovered();
            let p = ui.painter();
            if hovered {
                radial_glow(p, rect.left_top() + Vec2::new(38.0, 38.0), 64.0, col, 0.20);
            }
            p.rect_filled(rect, CornerRadius::same(20), if hovered { white(20) } else { white(10) });
            p.rect_stroke(rect, CornerRadius::same(20), Stroke::new(1.0, if hovered { alpha(col, 0.55) } else { white(20) }), StrokeKind::Inside);
            p.line_segment([rect.left_top() + Vec2::new(20.0, 1.0), rect.right_top() + Vec2::new(-20.0, 1.0)], Stroke::new(1.0, white(24)));
            let ir = Rect::from_min_size(rect.left_top() + Vec2::new(16.0, 16.0), Vec2::splat(42.0));
            p.rect_filled(ir, CornerRadius::same(14), alpha(col, 0.16));
            p.rect_stroke(ir, CornerRadius::same(14), Stroke::new(1.0, alpha(col, 0.32)), StrokeKind::Inside);
            p.text(ir.center(), Align2::CENTER_CENTER, glyph, icon_fill(20.0), col);
            p.text(rect.left_top() + Vec2::new(16.0, 80.0), Align2::LEFT_CENTER, title, inter_semi(15.5), TEXT);
            let galley = p.layout(desc.to_string(), inter(12.0), MUTED, (cw - 32.0).max(80.0));
            let clip = p.with_clip_rect(Rect::from_min_max(rect.left_top() + Vec2::new(14.0, 92.0), rect.left_top() + Vec2::new(cw - 4.0, 156.0)));
            clip.galley(rect.left_top() + Vec2::new(16.0, 96.0), galley, MUTED);
            p.text(rect.left_bottom() + Vec2::new(16.0, -18.0), Align2::LEFT_CENTER, format!("{}  >", tabname), inter_med(10.0), mix(col, TEXT, 0.25));
        }
        if let Some(tab) = go_tab {
            self.tab = tab;
        }
    }

    // ------------------------------------------------------------------ live telemetry

    fn dashboard_carta_preview(&mut self, ui: &mut Ui, carta: &dewpoint_core::snapshot::CartaPreviewInfo) {
        show_glass(ui, glass_tint(18, secondary()), |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                icon_tile(ui, egui_phosphor::regular::BLUETOOTH, alpha(secondary(), 0.15), secondary(), 50.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&carta.name).font(sg_bold(24.0)).color(TEXT));
                    ui.label(RichText::new(format!("CARTA 2 / Sport interoperability preview{}", carta.model_hint.as_ref().map(|m| format!(" · reported model {m}")).unwrap_or_default())).font(inter(12.5)).color(MUTED));
                    pill(ui, "READ ONLY · EXPERIMENTAL", secondary(), alpha(secondary(), 0.13));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, "Close preview", Btn::Ghost, 0.0).clicked() { self.cmd(Op::Disconnect); }
                });
            });
            ui.add_space(8.0);
            if let Some(status) = &carta.sample {
                let temp = status.current_temp_f.map(|v| format!("{v:.1} °F")).unwrap_or_else(|| "--".into());
                ui.label(RichText::new(temp).font(sg_bold(42.0)).color(primary()));
                ui.label(RichText::new("Reported temperature · not a control or safety reading").font(inter(12.0)).color(MUTED));
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    pill(ui, &format!("BATTERY {}%{}", status.battery_percent, if status.charging { " · CHARGING" } else { "" }), GREEN, alpha(GREEN, 0.12));
                    pill(ui, &format!("STATUS AGE {} ms", status.age_ms), secondary(), alpha(secondary(), 0.12));
                    if let Some(slot) = status.preset { pill(ui, &format!("REPORTED PRESET {slot}"), iris(), alpha(iris(), 0.12)); }
                    pill(ui, if status.atomizer_present { "ATOMIZER PRESENT" } else { "NO ATOMIZER" }, MUTED, alpha(MUTED, 0.10));
                });
            } else {
                let text = if carta.connected { "Waiting for a fresh validated status packet. Some firmware may require a protocol handshake that is not enabled in this preview." }
                    else { "The CARTA preview disconnected. Scan again to reconnect." };
                ui.label(RichText::new(text).font(inter(14.0)).color(MUTED));
            }
            ui.separator();
            ui.label(RichText::new("No heat, session, flash, clock, firmware or LED commands are sent to CARTA in this beta. Physical device validation is still required.").font(inter(11.5)).color(DIM));
        });
    }

    fn dash_telemetry(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let live = &snap.live;
        let heating = live.heating;
        let stale = live.stale;
        // Gauge only: the snapshot still owns heating state, target and actions.
        let shown_temp = self.display_temperature_f();
        show_glass(ui, glass(18), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
            let w = ui.available_width();
            let state_txt = if stale {
                "TELEMETRY STALE".to_string()
            } else {
                match live.state {
                    OpState::Idle => "READY TO INHALE".to_string(),
                    OpState::Preheat => "PREHEATING".to_string(),
                    OpState::Active | OpState::Heating => "ACTIVE SESSION".to_string(),
                    OpState::Fade => "FADING OUT".to_string(),
                    OpState::Sleep => "SLEEPING".to_string(),
                    OpState::Off => "POWERED OFF".to_string(),
                    OpState::CoolDown => "COOLING DOWN".to_string(),
                    OpState::TempSelect => "SELECTING PROFILE".to_string(),
                    _ => "CONNECTED".to_string(),
                }
            };
            let state_col = if stale { RED } else { state_color(live.state, heating) };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                pill(ui, &format!("{}  {}", if stale { egui_phosphor::regular::WARNING } else { egui_phosphor::regular::CIRCLE }, state_txt), state_col, alpha(state_col, 0.14));
                if live.elapsed_s > 0.0 && heating {
                    pill(ui, &format!("{}  {:.0}s REMAINING", egui_phosphor::regular::TIMER, live.remaining_s.max(0.0)), primary(), alpha(primary(), 0.15));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if snap.curve_run.is_some() {
                        pill(ui, "CURVE GOVERNOR ACTIVE", secondary(), alpha(secondary(), 0.14));
                    } else {
                        let (label, tooltip) = temperature_cadence_caption(live);
                        let response = ui.label(RichText::new(label).font(inter_med(10.0)).color(DIM));
                        if let Some(tooltip) = tooltip { response.on_hover_text(tooltip); }
                    }
                });
            });
            // Gauge in a soft glass well
            let (well, _) = ui.allocate_exact_size(Vec2::new(w, 256.0), Sense::hover());
            {
                let p = ui.painter();
                p.rect_filled(well, CornerRadius::same(20), field_fill());
                p.rect_stroke(well, CornerRadius::same(20), Stroke::new(1.0, white(16)), StrokeKind::Inside);
                let dial = Rect::from_min_size(well.min + Vec2::new(8.0, 0.0), Vec2::new(well.width() - 16.0, 250.0));
                let gc = egui::pos2(dial.center().x, dial.top() + dial.height() * 0.55);
                let glow = shown_temp.filter(|_| heating).map(|t| temp_color(((t.clamp(400.0, 644.0) - 400.0) / 244.0) as f32)).unwrap_or(state_col);
                radial_glow(p, gc, 154.0, glow, if heating { 0.08 } else { 0.07 });
                // In paint_gauge, a missing/zero sample renders "--", while
                // the unchanged snapshot target marker remains visible.
                paint_gauge(p, dial, shown_temp.unwrap_or(0.0), live.target_f, heating, true);
            }
            if heating && snap.session.planned_s > 1.0 {
                let frac = (live.elapsed_s / snap.session.planned_s).clamp(0.0, 1.0) as f32;
                ui.horizontal(|ui| {
                    ui.label(RichText::new("SESSION PROGRESS").font(inter_med(10.5)).color(DIM));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}s / {:.0}s", live.elapsed_s, snap.session.planned_s)).font(mono(11.0)).color(MUTED));
                    });
                });
                progress_bar(ui, frac, primary(), 6.0);
            }
            // Session controls
            let gap = 8.0;
            let bw = ((w - gap * 2.0) / 3.0).floor();
            let slot = snap.active_slot.unwrap_or(0) as usize;
            let prof = snap.profiles.get(slot).cloned().unwrap_or_else(|| dewpoint_core::profile::Profile::default_slot(slot as u8));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(gap, 8.0);
                ui.add_enabled_ui(!heating, |ui| {
                    if button(ui, &format!("{}  Start Session", egui_phosphor::fill::PLAY), Btn::Primary, bw).clicked() {
                        self.cmd(Op::Start { slot: Some(slot as u8) });
                    }
                });
                ui.add_enabled_ui(heating, |ui| {
                    if button_sized(ui, &format!("{}  Boost +{:.0}°F", egui_phosphor::regular::LIGHTNING, prof.boost_temp_f), Btn::Violet, bw, 40.0).clicked() {
                        self.cmd(Op::Boost);
                    }
                });
                ui.add_enabled_ui(heating, |ui| {
                    if button(ui, &format!("{}  Stop", egui_phosphor::fill::STOP), Btn::Danger, bw).clicked() {
                        self.cmd(Op::Stop);
                    }
                });
            });
            if heating {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    ui.label(RichText::new("Fine tune").font(inter(12.0)).color(DIM));
                    ui.add_space(2.0);
                    if button_sized(ui, "-10°F", Btn::Dark, 0.0, 28.0).clicked() { self.cmd(Op::AddTemp { delta_f: -10.0 }); }
                    if button_sized(ui, "+10°F", Btn::Dark, 0.0, 28.0).clicked() { self.cmd(Op::AddTemp { delta_f: 10.0 }); }
                    if button_sized(ui, "-10s", Btn::Dark, 0.0, 28.0).clicked() { self.cmd(Op::AddTime { delta_s: -10.0 }); }
                    if button_sized(ui, "+10s", Btn::Dark, 0.0, 28.0).clicked() { self.cmd(Op::AddTime { delta_s: 10.0 }); }
                });
            } else {
                let (strip, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
                let p = ui.painter();
                p.rect_filled(strip, CornerRadius::same(12), white(8));
                p.rect_stroke(strip, CornerRadius::same(12), Stroke::new(1.0, white(14)), StrokeKind::Inside);
                let pc = Color32::from_rgb(prof.color.r, prof.color.g, prof.color.b);
                p.circle_filled(egui::pos2(strip.left() + 14.0, strip.center().y), 4.0, pc);
                p.text(
                    egui::pos2(strip.left() + 26.0, strip.center().y),
                    Align2::LEFT_CENTER,
                    format!("Active profile: {} · {:.0}°F for {:.0}s", short(&prof.name, 26), prof.temp_f, prof.duration_s),
                    inter(12.0),
                    MUTED,
                );
            }
        });
    }

    // ------------------------------------------------------------------ session heat curve

    fn dash_chart(&mut self, ui: &mut Ui, snap: &Snapshot) {
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let w = ui.available_width();
            ui.horizontal(|ui| {
                ui.label(RichText::new("SESSION HEAT CURVE").font(inter_semi(11.5)).color(MUTED));
                if snap.session.active {
                    pill(ui, "LIVE", primary(), alpha(primary(), 0.15));
                } else if snap.last_result.is_some() {
                    pill(ui, "LAST SESSION", MUTED, white(16));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
                        legend_dot(ui, "Target", primary());
                        legend_dot(ui, "Chamber", secondary());
                    });
                });
            });
            let planned = if snap.session.active {
                snap.session.planned_s.max(15.0)
            } else if let Some(lr) = &snap.last_result {
                lr.planned_duration_s.max(15.0)
            } else {
                snap.profiles.get(snap.active_slot.unwrap_or(0) as usize).map(|p| p.duration_s).unwrap_or(45.0)
            };
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 190.0), Sense::hover());
            let fallback = if snap.trace.is_empty() && !snap.session.active { Some(snap.live.target_f) } else { None };
            let ctx = ChartCtx {
                trace: &snap.trace,
                planned_s: planned,
                accent: secondary(),
                fallback_target: fallback,
                active: snap.session.active,
                y_min: 70.0,
                y_max: 644.0,
                show_target: true,
            };
            {
                let p = ui.painter();
                p.rect_filled(rect, CornerRadius::same(16), field_fill());
                p.rect_stroke(rect, CornerRadius::same(16), Stroke::new(1.0, white(13)), StrokeKind::Inside);
                paint_live_chart(p, rect, &ctx);
            }
            ui.horizontal(|ui| {
                mini_stat(ui, "PLANNED", &fmt_secs(planned));
                mini_stat(ui, "ELAPSED", &fmt_secs(if snap.session.active { snap.live.elapsed_s } else { snap.last_result.as_ref().map(|r| r.duration_s()).unwrap_or(0.0) }));
                mini_stat(ui, "SAMPLES", &format!("{}", snap.trace.len()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let note = if snap.session.active {
                        format!("Target {:.0}°F · Actual {:.0}°F", snap.live.target_f, snap.live.temp_f)
                    } else if let Some(lr) = &snap.last_result {
                        format!("{} scored {} · {:.0}°F avg", lr.display_title(), lr.grade(), lr.score.as_ref().map(|s| s.metrics.avg_temp_f).unwrap_or(0.0))
                    } else {
                        format!("Ready at {:.0}°F", snap.live.target_f)
                    };
                    let max_chars = (((w - 270.0).max(90.0)) / 6.6) as usize;
                    ui.label(RichText::new(short(&note, max_chars.clamp(14, 46))).font(mono(11.0)).color(MUTED));
                });
            });
        });
    }

    // ------------------------------------------------------------------ recent activity

    fn dash_activity(&mut self, ui: &mut Ui, snap: &Snapshot) {
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            let w = ui.available_width();
            ui.horizontal(|ui| {
                ui.label(RichText::new("RECENT ACTIVITY").font(inter_semi(11.5)).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let n = snap.activity.len();
                    ui.label(RichText::new(format!("{n} event{}", if n == 1 { "" } else { "s" })).font(inter(11.0)).color(DIM));
                });
            });
            if snap.activity.is_empty() {
                ui.label(RichText::new("Nothing yet. Start a session and your activity shows up here.").font(inter(12.5)).color(DIM));
            }
            for entry in snap.activity.iter().take(6) {
                let col = match entry.kind.as_str() {
                    "error" => RED,
                    "achievement" => GOLD,
                    "curve" => iris(),
                    "session" => primary(),
                    "lantern" => PINK,
                    "profile" => secondary(),
                    "device" => GREEN,
                    _ => MUTED,
                };
                let msg_col = if entry.kind == "error" { mix(RED, Color32::WHITE, 0.25) } else { mix(TEXT, MUTED, 0.22) };
                let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
                let time_g = ui.painter().layout_no_wrap(short_time(&entry.at), mono(10.0), DIM);
                let time_w = time_g.size().x;
                let msg_rect = Rect::from_min_max(
                    egui::pos2(rect.left() + 26.0, rect.top() + 1.0),
                    egui::pos2(rect.right() - 10.0 - time_w - 8.0, rect.bottom() - 1.0),
                );
                {
                    let p = ui.painter();
                    p.rect_filled(rect, CornerRadius::same(10), white(7));
                    p.rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, white(13)), StrokeKind::Inside);
                    let dc = egui::pos2(rect.left() + 14.0, rect.center().y);
                    p.circle_filled(dc, 6.0, alpha(col, 0.20));
                    p.circle_filled(dc, 2.8, col);
                    p.galley(egui::pos2(rect.right() - 10.0 - time_w, rect.center().y - time_g.size().y / 2.0), time_g, DIM);
                }
                ui.scope_builder(UiBuilder::new().max_rect(msg_rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                    ui.add(egui::Label::new(RichText::new(&entry.message).font(inter(12.0)).color(msg_col)).truncate());
                });
            }
        });
    }

    // ------------------------------------------------------------------ flash profiles (right column)

    fn dash_profiles(&mut self, ui: &mut Ui, snap: &Snapshot) {
        show_glass(ui, glass(14), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("FLASH PROFILES").font(inter_semi(11.5)).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_sized(ui, &format!("{}  Edit", egui_phosphor::regular::PENCIL_SIMPLE), Btn::Ghost, 0.0, 26.0).clicked() {
                        self.tab = Tab::Profiles;
                    }
                });
            });
            let w = ui.available_width();
            let gap = 8.0;
            let cw = ((w - gap) / 2.0).floor();
            let active = snap.active_slot;
            for row in 0..2 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for col in 0..2 {
                        let slot = (row * 2 + col) as u8;
                        let Some(p) = snap.profiles.get(slot as usize) else { continue };
                        let is_active = active == Some(slot);
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(cw, 86.0), Sense::click());
                        let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                        if resp.clicked() && snap.curve_run.is_none() {
                            if is_active && snap.live.heating {
                                self.toast("Session already running on this profile.", GOLD);
                            } else {
                                self.cmd(Op::SelectSlot { slot });
                            }
                        }
                        let hovered = resp.hovered();
                        let paint = ui.painter();
                        let fill = if is_active { alpha(primary(), 0.09) } else if hovered { white(20) } else { white(8) };
                        let edge = if is_active { alpha(primary(), 0.70) } else if hovered { white(38) } else { white(16) };
                        paint.rect_filled(rect, CornerRadius::same(16), fill);
                        paint.rect_stroke(rect, CornerRadius::same(16), Stroke::new(if is_active { 1.4 } else { 1.0 }, edge), StrokeKind::Inside);
                        focus_ring(paint, &resp, 16);
                        let pc = Color32::from_rgb(p.color.r, p.color.g, p.color.b);
                        let dc = egui::pos2(rect.right() - 16.0, rect.top() + 17.0);
                        paint.circle_filled(dc, 8.0, alpha(pc, 0.20));
                        paint.circle_filled(dc, 4.5, pc);
                        paint.text(rect.left_top() + Vec2::new(14.0, 11.0), Align2::LEFT_TOP, format!("SLOT {}", slot + 1), inter_semi(10.5), DIM);
                        paint.text(
                            rect.left_top() + Vec2::new(14.0, 37.0),
                            Align2::LEFT_CENTER,
                            short(&p.name, ((cw - 46.0) / 7.4).max(8.0) as usize),
                            inter_semi(14.0),
                            TEXT,
                        );
                        let temp_col = if is_active { primary_hi() } else { TEXT };
                        let tg = paint.layout_no_wrap(format!("{:.0}°F", p.temp_f), mono_bold(17.0), temp_col);
                        let tx = rect.left() + 14.0;
                        let ty = rect.bottom() - 20.0;
                        let tw = tg.size().x;
                        paint.galley(egui::pos2(tx, ty - tg.size().y / 2.0), tg, temp_col);
                        paint.text(egui::pos2(tx + tw + 5.0, ty), Align2::LEFT_CENTER, format!("· {:.0}s", p.duration_s), mono(11.5), MUTED);
                        if is_active {
                            let tag = Rect::from_min_size(egui::pos2(rect.left() + 62.0, rect.top() + 8.0), Vec2::new(46.0, 18.0));
                            paint.rect_filled(tag, CornerRadius::same(9), alpha(primary(), 0.18));
                            paint.rect_stroke(tag, CornerRadius::same(9), Stroke::new(1.0, alpha(primary(), 0.40)), StrokeKind::Inside);
                            paint.text(tag.center(), Align2::CENTER_CENTER, "ACTIVE", inter_semi(9.5), primary_hi());
                        }
                    }
                });
            }
        });
    }

    // ------------------------------------------------------------------ target setpoint (right column)

    fn dash_setpoint(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let heating = snap.live.heating;
        let slot = snap.active_slot.unwrap_or(0) as usize;
        let prof = snap.profiles.get(slot).cloned().unwrap_or_else(|| dewpoint_core::profile::Profile::default_slot(slot as u8));
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("TARGET SETPOINT").font(inter_semi(11.5)).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(short(&prof.name, 18)).font(inter(11.5)).color(DIM));
                });
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                ui.label(RichText::new(format!("{:.0}", self.dash_temp)).font(mono_bold(34.0)).color(if heating { MUTED } else { TEXT }));
                ui.label(RichText::new("°F").font(mono_bold(15.0)).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                    ui.add_enabled_ui(!heating, |ui| {
                        if button_sized(ui, "+5", Btn::Dark, 0.0, 28.0).clicked() { self.dash_temp = (self.dash_temp + 5.0).min(644.0); }
                        if button_sized(ui, "-5", Btn::Dark, 0.0, 28.0).clicked() { self.dash_temp = (self.dash_temp - 5.0).max(400.0); }
                    });
                    let c = ((self.dash_temp - 32.0) * 5.0 / 9.0).round();
                    ui.label(RichText::new(format!("{c:.0}°C")).font(mono(11.5)).color(DIM));
                });
            });
            ui.add_enabled_ui(!heating, |ui| {
                slider_style(ui, primary());
                ui.spacing_mut().slider_width = ui.available_width();
                ui.add(egui::Slider::new(&mut self.dash_temp, 400.0..=644.0).show_value(false));
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for (label, temp) in [("450 · Terps", 450.0), ("485 · Balanced", 485.0), ("520 · Vapor", 520.0), ("550 · Heavy", 550.0)] {
                    let sel = (self.dash_temp - temp).abs() < 1.0;
                    let resp = if heating {
                        // Quick temp presets are locked while heating: dim the chip and ignore clicks.
                        let r = ui.add_enabled_ui(false, |ui| chip(ui, label, sel, primary())).inner;
                        ui.painter().rect_filled(r.rect, CornerRadius::same(15), alpha(Color32::from_rgb(8, 8, 16), 0.45));
                        r
                    } else {
                        chip(ui, label, sel, primary())
                    };
                    if !heating && resp.clicked() {
                        self.dash_temp = temp;
                    }
                }
            });
            ui.add_enabled_ui(!heating, |ui| {
                if button(ui, &format!("{}  Apply to active profile", egui_phosphor::regular::CHECK), Btn::Primary, ui.available_width()).clicked() {
                    self.cmd(Op::QuickTemp { temp_f: self.dash_temp });
                }
            });
            if heating {
                ui.label(RichText::new("Heating - stop the session to change the setpoint. Use Boost or fine tune while heating.").font(inter(11.5)).color(MUTED));
            } else {
                ui.label(RichText::new(format!("Writes the setpoint to slot {} on the device.", slot + 1)).font(inter(11.5)).color(DIM));
            }
        });
    }

    // ------------------------------------------------------------------ hardware & battery (right column)

    fn dash_hardware(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let Some(dev) = &snap.device else { return };
        let live = &snap.live;
        show_glass(ui, glass(16), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("HARDWARE & BATTERY").font(inter_semi(11.5)).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_sized(ui, egui_phosphor::regular::ARROWS_CLOCKWISE, Btn::Ghost, 28.0, 24.0).on_hover_text("Refresh device info").clicked() {
                        self.cmd(Op::RefreshAll);
                    }
                });
            });
            let w = ui.available_width();
            let gap = 8.0;
            let tw = ((w - gap) / 2.0).floor();
            let tiles: [(&str, String, String, Color32); 4] = [
                (egui_phosphor::fill::THERMOMETER_HOT, "Chamber".into(), dev.chamber.label().to_string(), secondary()),
                (egui_phosphor::fill::CIRCLES_FOUR, "Lifetime dabs".into(), format!("{}", dev.dabs_total), secondary()),
                (egui_phosphor::fill::GAUGE, "Odometer".into(), format!("{} cycles", dev.odom_cycles), secondary()),
                (egui_phosphor::fill::CPU, "Firmware".into(), format!("v{}", dev.fw), secondary()),
            ];
            for row in 0..2 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for col in 0..2 {
                        let (glyph, label, value, colr) = &tiles[row * 2 + col];
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(tw, 58.0), Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(rect, CornerRadius::same(14), white(8));
                        p.rect_stroke(rect, CornerRadius::same(14), Stroke::new(1.0, white(16)), StrokeKind::Inside);
                        let tr = Rect::from_min_size(rect.left_center() + Vec2::new(10.0, -15.0), Vec2::splat(30.0));
                        p.rect_filled(tr, CornerRadius::same(10), alpha(*colr, 0.15));
                        p.rect_stroke(tr, CornerRadius::same(10), Stroke::new(1.0, alpha(*colr, 0.22)), StrokeKind::Inside);
                        p.text(tr.center(), Align2::CENTER_CENTER, *glyph, icon_fill(16.0), *colr);
                        p.text(rect.left_top() + Vec2::new(48.0, 17.0), Align2::LEFT_CENTER, short(label, 18), inter(10.5), MUTED);
                        p.text(rect.left_top() + Vec2::new(48.0, 37.0), Align2::LEFT_CENTER, short(value, 15), inter_med(14.0), TEXT);
                    }
                });
            }
            // Battery
            ui.add_space(2.0);
            let pct = live.battery_pct.clamp(0.0, 100.0) as f32;
            let charging = live.charging();
            let bcol = if charging { secondary() } else if pct > 35.0 { GREEN } else if pct > 15.0 { GOLD } else { RED };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                ui.label(RichText::new(if charging { egui_phosphor::regular::BATTERY_CHARGING } else { egui_phosphor::regular::BATTERY_HIGH }).font(icon(14.0)).color(bcol));
                ui.label(RichText::new("Battery level").font(inter(12.0)).color(MUTED)).on_hover_text("Live charge level reported by the device");
                let status = if live.charge_source == 3 {
                    "On battery".to_string()
                } else {
                    format!("{} · {}", live.charge_label(), live.charge_source_label())
                };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{:.0}% · {}", pct, status)).font(mono(10.5)).color(bcol));
                });
            });
            progress_bar(ui, pct / 100.0, bcol, 7.0);
            if dev.max_soc > 0 && dev.max_soc < 100 {
                ui.label(RichText::new(format!("Charge limit set to {}%", dev.max_soc)).font(inter(11.0)).color(DIM));
            }
            ui.add_space(2.0);
            let meta = format!(
                "{} · {} · hw {} · {} · uptime {}",
                dev.model,
                if dev.serial.is_empty() { "no serial" } else { &dev.serial },
                dev.hardware,
                dev.mac,
                fmt_uptime(dev.uptime_s),
            );
            ui.add(egui::Label::new(RichText::new(meta).font(mono(10.0)).color(DIM)).truncate());
        });
    }

    // ------------------------------------------------------------------ mood lights (right column)

    fn dash_lantern(&mut self, ui: &mut Ui, snap: &Snapshot) {
        let led = &snap.led;
        let active = snap.lantern.active;
        if active {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        }
        let t_ms = (ui.input(|i| i.time) * 1000.0) as u64;
        let live_rgb = if active { snap.lantern.frame_rgb.unwrap_or(led.color) } else { led.color };
        let live_col = Color32::from_rgb(live_rgb.r, live_rgb.g, live_rgb.b);
        let base_col = Color32::from_rgb(led.color.r, led.color.g, led.color.b);
        let kind = led.kind.or(snap.lantern.kind).unwrap_or(LanternKind::Static);
        let params = led.params.clone();
        let auto_session = led.auto_session_led;
        let mut op: Option<Op> = None;
        let mut open = false;

        show_glass(ui, glass(12), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);

            // Header: title, session-glow indicator, open link.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                ui.label(RichText::new("MOOD LIGHTS").font(inter_semi(11.5)).color(MUTED));
                if auto_session {
                    let (dr, _) = ui.allocate_exact_size(Vec2::new(7.0, 20.0), Sense::hover());
                    ui.painter().circle_filled(dr.center(), 3.0, primary());
                    ui.label(RichText::new("SESSION GLOW").font(inter_med(10.0)).color(primary()))
                        .on_hover_text("Lights up automatically when a session starts");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button_sized(ui, "Open Mood Lights  >", Btn::Ghost, 0.0, 24.0).clicked() {
                        open = true;
                    }
                });
            });

            // Live LED strip preview (shared widget mirrors the hardware effect).
            let spec = crate::led_ui::LedPreviewSpec {
                kind,
                color: led.color,
                params: params.clone(),
                active,
                lit: active,
                brightness: led.brightness,
                family_label: led.capabilities.family.clone(),
                remaining_s: if active && snap.live.lantern_remaining_s > 0.0 {
                    Some(snap.live.lantern_remaining_s)
                } else {
                    None
                },
            };
            crate::led_ui::paint_led_strip(ui, &spec, 26, 16.0);

            // Effect name + on/off status, Start/Stop.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                let (dr, _) = ui.allocate_exact_size(Vec2::new(10.0, 26.0), Sense::hover());
                let c = dr.center();
                let p = ui.painter();
                if active {
                    let pulse = 0.65 + 0.35 * (((t_ms as f32) * 0.004).sin() * 0.5 + 0.5);
                    p.circle_filled(c, 6.0, alpha(live_col, 0.20 * pulse));
                    p.circle_filled(c, 3.5, mix(live_col, Color32::WHITE, 0.15));
                } else {
                    p.circle_stroke(c, 3.2, Stroke::new(1.4, alpha(base_col, 0.70)));
                }
                ui.label(RichText::new(kind.name()).font(inter_med(14.0)).color(TEXT));
                ui.label(
                    RichText::new(format!("· {}", if active { "ON" } else { "OFF" }))
                        .font(inter_med(10.5))
                        .color(if active { mix(live_col, Color32::WHITE, 0.25) } else { DIM }),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (label, btn) = if active {
                        (format!("{}  Stop", egui_phosphor::fill::STOP), Btn::Danger)
                    } else {
                        (format!("{}  Start", egui_phosphor::fill::PLAY), Btn::Primary)
                    };
                    if button_sized(ui, &label, btn, 86.0, 26.0).clicked() {
                        op = Some(if active {
                            Op::LanternStop
                        } else {
                            Op::LanternStartWith { kind, color: led.color, params: params.clone() }
                        });
                    }
                });
            });

            // Quick effect cycle chips: prev, first five effects, next.
            let all = LanternKind::ALL;
            let cur = all.iter().position(|k| *k == kind).unwrap_or(0);
            let prev = all[(cur + all.len() - 1) % all.len()];
            let next = all[(cur + 1) % all.len()];
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                if mood_arrow(ui, egui_phosphor::regular::CARET_LEFT, prev.name()).clicked() {
                    op = Some(lantern_effect_op(prev, active, led.color, &params));
                }
                for k in all.iter().take(5) {
                    let selected = *k == kind;
                    let accent = if selected { live_col } else { base_col };
                    let resp = mood_chip(ui, k.name(), selected, mix(accent, Color32::WHITE, 0.14));
                    if resp.clicked() && !selected {
                        op = Some(lantern_effect_op(*k, active, led.color, &params));
                    }
                    let resp = resp.on_hover_text(k.description());
                    let _ = resp;
                }
                if mood_arrow(ui, egui_phosphor::regular::CARET_RIGHT, next.name()).clicked() {
                    op = Some(lantern_effect_op(next, active, led.color, &params));
                }
            });

            // Quick scene chips: first four scenes.
            let scenes: Vec<_> = led.scenes.iter().take(4).collect();
            if !scenes.is_empty() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    ui.label(RichText::new("SCENES").font(inter_med(9.5)).color(DIM));
                    let avail = ui.available_width();
                    let n = scenes.len() as f32;
                    let per_chip = ((avail - (n - 1.0) * 4.0) / n).max(40.0);
                    let max_chars = ((per_chip - 20.0) / 6.4).clamp(5.0, 16.0) as usize;
                    for s in &scenes {
                        let sel = active
                            && kind == s.kind
                            && s.color.r == live_rgb.r
                            && s.color.g == live_rgb.g
                            && s.color.b == live_rgb.b;
                        let sc = Color32::from_rgb(s.color.r, s.color.g, s.color.b);
                        let tip = if s.description.trim().is_empty() { s.name.clone() } else { s.description.clone() };
                        let resp = mood_chip(ui, &short(&s.name, max_chars), sel, sc).on_hover_text(tip);
                        if resp.clicked() {
                            op = Some(Op::LanternStartWith { kind: s.kind, color: s.color, params: s.params.clone() });
                        }
                    }
                });
            }
        });

        if open {
            self.tab = Tab::Lantern;
        }
        if let Some(o) = op {
            self.cmd(o);
        }
    }
}

// ---------------------------------------------------------------------- daily challenge

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DailyControls {
    Hidden,
    Pending,
    Completed { can_reroll: bool },
}

fn daily_controls(d: &dewpoint_core::daily::DailyInfo) -> DailyControls {
    if d.dismissed { DailyControls::Hidden }
    else if d.completed { DailyControls::Completed { can_reroll: d.can_reroll } }
    else { DailyControls::Pending }
}

fn daily_round_summary(d: &dewpoint_core::daily::DailyInfo) -> String {
    format!("Round {}  ·  {} XP earned today", d.round.max(1), d.earned_xp_today)
}

fn daily_button(ui: &mut Ui, text: &str, kind: Btn, enabled: bool, tooltip: &str) -> egui::Response {
    let response = ui.add_enabled_ui(enabled, |ui| {
        let response = button_sized(ui, text, kind, 0.0, 30.0);
        // The glass controls are custom-painted; supply an actual accessible button label.
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
        response
    }).inner;
    if enabled { response.on_hover_text(tooltip) } else { response.on_disabled_hover_text(tooltip) }
}

fn daily_card(ui: &mut Ui, snap: &Snapshot) -> Option<Op> {
    let d = &snap.daily;
    let controls = daily_controls(d);
    let accent = daily_accent(&d.icon);
    let tint = if d.completed { GREEN } else { accent };
    let frac = if d.goal > 0.0 { (d.progress / d.goal).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let mut action = None;
    if controls == DailyControls::Hidden {
        show_glass(ui, glass(12), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            ui.horizontal_wrapped(|ui| {
                icon_tile(ui, egui_phosphor::regular::TROPHY, alpha(tint, 0.14), tint, 30.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new("DAILY CHALLENGE HIDDEN").font(inter_semi(10.5)).color(MUTED));
                    ui.label(RichText::new(daily_round_summary(d)).font(inter(11.0)).color(DIM));
                });
                if daily_button(ui, "Show challenge", Btn::Soft, true, "Restore the card without changing your earned XP.").clicked() {
                    action = Some(Op::ShowDaily);
                }
            });
        });
        return action;
    }
    show_glass(ui, glass_tint(16, tint), |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::new(10.0, 6.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 6.0);
            icon_tile(ui, crate::app::glyph_for(&d.icon), alpha(tint, 0.14), tint, 44.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 3.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("DAILY CHALLENGE").font(inter_semi(11.5)).color(tint));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if d.streak > 0 {
                            pill(ui, &format!("{}  {} day streak", egui_phosphor::regular::FIRE, d.streak), GOLD, alpha(GOLD, 0.14));
                        }
                    });
                });
                ui.label(RichText::new(daily_round_summary(d)).font(inter(10.5)).color(DIM));
                ui.add(egui::Label::new(RichText::new(&d.title).font(inter_semi(16.0)).color(TEXT)).truncate());
                ui.label(RichText::new(&d.description).font(inter(12.0)).color(MUTED));
                ui.add_space(2.0);
                progress_bar(ui, frac, tint, 5.0);
                ui.add_space(1.0);
                ui.horizontal(|ui| {
                    let unit = if d.unit.is_empty() { String::new() } else { format!(" {}", d.unit) };
                    ui.label(RichText::new(format!("{} / {}{}", fmt_num(d.progress), fmt_num(d.goal), unit)).font(mono(11.0)).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if d.completed {
                            pill(ui, &format!("{}  COMPLETED", egui_phosphor::regular::CHECK), GREEN, alpha(GREEN, 0.16));
                        } else {
                            ui.label(RichText::new(format!("{}  {} XP if completed", egui_phosphor::regular::LIGHTNING, d.reward_xp)).font(inter_med(11.0)).color(GOLD));
                        }
                    });
                });
                if let DailyControls::Completed { can_reroll } = controls {
                    ui.add_space(3.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(7.0, 5.0);
                        let tip = if can_reroll { "Choose another completed challenge from today's recorded history. No additional session is needed." }
                            else { "No other unclaimed challenge matches today's recorded history." };
                        if daily_button(ui, "Reroll from history", Btn::Soft, can_reroll, tip).clicked() {
                            action = Some(Op::RerollDaily);
                        }
                        if daily_button(ui, "Dismiss", Btn::Ghost, true, "Hide the card for today. Earned XP and the challenge remain recorded.").clicked() {
                            action = Some(Op::DismissDaily);
                        }
                    });
                    let note = if can_reroll { "Rerolls review already-recorded history only." }
                        else { "No other unclaimed challenge matches today's recorded history." };
                    ui.add(egui::Label::new(RichText::new(note).font(inter(10.5)).color(MUTED)).wrap());
                }
            });
        });
    });
    action
}

#[cfg(test)]
mod daily_control_tests {
    use super::*;
    use dewpoint_core::daily::DailyInfo;
    #[test]
    fn actions_are_completed_only_and_hidden_always_offers_restore() {
        let mut d = DailyInfo::default();
        d.can_reroll = true;
        assert_eq!(daily_controls(&d), DailyControls::Pending);
        d.completed = true;
        assert_eq!(daily_controls(&d), DailyControls::Completed { can_reroll: true });
        d.can_reroll = false;
        assert_eq!(daily_controls(&d), DailyControls::Completed { can_reroll: false });
        d.dismissed = true;
        assert_eq!(daily_controls(&d), DailyControls::Hidden);
    }
    #[test]
    fn round_summary_shows_accrued_awards_not_current_reward() {
        let mut d = DailyInfo::default();
        d.round = 3;
        d.reward_xp = 70;
        d.earned_xp_today = 100;
        assert_eq!(daily_round_summary(&d), "Round 3  ·  100 XP earned today");
        d.round = 0;
        assert_eq!(daily_round_summary(&d), "Round 1  ·  100 XP earned today");
    }
}

// ---------------------------------------------------------------------- mood lights helpers

/// Selecting an effect keeps a running light live (start-with-params), otherwise just selects it.
fn lantern_effect_op(kind: LanternKind, active: bool, color: Rgb, params: &LedParams) -> Op {
    if active {
        Op::LanternStartWith { kind, color, params: params.clone() }
    } else {
        Op::LanternSelect { kind, color }
    }
}

fn mood_chip(ui: &mut Ui, label: &str, selected: bool, accent: Color32) -> egui::Response {
    let font = inter_med(11.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT);
    let size = Vec2::new(galley.size().x + 18.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = resp.hovered();
    let p = ui.painter();
    let cr = CornerRadius::same(11);
    focus_ring(p, &resp, 11);
    let (bg, fg, stroke) = if selected {
        (
            alpha(accent, if hovered { 0.26 } else { 0.16 }),
            mix(accent, Color32::WHITE, 0.45),
            alpha(accent, if hovered { 0.88 } else { 0.58 }),
        )
    } else if hovered {
        (white(28), TEXT, white(46))
    } else {
        (white(12), MUTED, white(24))
    };
    p.rect_filled(rect, cr, bg);
    p.rect_stroke(rect.shrink(0.5), cr, Stroke::new(1.0, stroke), StrokeKind::Inside);
    let g = p.layout_no_wrap(label.to_string(), font, fg);
    p.galley(rect.center() - g.size() / 2.0, g, fg);
    resp
}

/// Round caret chip for cycling effects.
fn mood_arrow(ui: &mut Ui, glyph: &str, name: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("Switch to {name}"));
    let hovered = resp.hovered();
    let p = ui.painter();
    let cr = CornerRadius::same(11);
    focus_ring(p, &resp, 11);
    p.rect_filled(rect, cr, if hovered { white(28) } else { white(12) });
    p.rect_stroke(rect.shrink(0.5), cr, Stroke::new(1.0, if hovered { white(46) } else { white(24) }), StrokeKind::Inside);
    p.text(rect.center(), Align2::CENTER_CENTER, glyph, icon(11.0), if hovered { TEXT } else { MUTED });
    resp
}

fn hint_label(hint: &str) -> &'static str {
    match hint {
        "lorax" => "Puffco Lorax",
        "proxy" => "Puffco Proxy",
        "legacy" => "Legacy Peak Pro",
        "puffco" => "Puffco device",
        "carta" => "CARTA read-only preview",
        _ => "Other BLE device",
    }
}

fn daily_accent(icon: &str) -> Color32 {
    match icon {
        "LEAF" | "CLOUD" | "CHART_LINE" | "WAVE_SINE" | "MOON" => secondary(),
        "FLAME" | "FIRE" | "LIGHTNING" | "GAUGE" => primary(),
        _ => GOLD,
    }
}

// ---------------------------------------------------------------------- small helpers

/// Translucent white for glass-on-glass tiles and hairlines.
fn white(a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, a)
}

fn fmt_num(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{:.0}", v)
    } else {
        format!("{:.1}", v)
    }
}

fn spinner(ui: &mut Ui, color: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let t = ui.input(|i| i.time) as f32;
    let p = ui.painter();
    let c = rect.center();
    let r = size * 0.34;
    let start = t * 4.2;
    let n = 10usize;
    for i in 0..n {
        let a = start + i as f32 / n as f32 * std::f32::consts::TAU;
        let pt = c + Vec2::new(a.cos(), a.sin()) * r;
        p.circle_filled(pt, size * 0.065, alpha(color, 0.12 + 0.85 * i as f32 / (n - 1) as f32));
    }
}

fn notice(ui: &mut Ui, col: Color32, title: &str, body: &str) {
    egui::Frame::new()
        .fill(alpha(col, 0.10))
        .stroke(Stroke::new(1.0, alpha(col, 0.32)))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 6.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 22.0), Sense::hover());
                let p = ui.painter();
                p.circle_filled(r.center(), 11.0, alpha(col, 0.18));
                p.text(r.center(), Align2::CENTER_CENTER, egui_phosphor::regular::WARNING, icon(14.0), col);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
                    ui.label(RichText::new(title).font(inter_med(13.0)).color(mix(col, Color32::WHITE, 0.25)));
                    ui.label(RichText::new(body).font(inter(12.0)).color(mix(col, Color32::WHITE, 0.55)));
                });
            });
        });
}

fn legend_dot(ui: &mut Ui, label: &str, col: Color32) {
    let g = ui.painter().layout_no_wrap(label.to_string(), inter(11.0), MUTED);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(15.0 + g.size().x + 2.0, 18.0), Sense::hover());
    let p = ui.painter();
    p.circle_filled(egui::pos2(rect.left() + 4.0, rect.center().y), 3.5, col);
    p.galley(egui::pos2(rect.left() + 13.0, rect.center().y - g.size().y / 2.0), g, MUTED);
}

fn mini_stat(ui: &mut Ui, label: &str, value: &str) {
    ui.spacing_mut().item_spacing = Vec2::new(5.0, 0.0);
    ui.label(RichText::new(label).font(inter_med(9.5)).color(DIM));
    ui.label(RichText::new(value).font(mono(12.0)).color(TEXT));
    ui.add_space(9.0);
}

fn fmt_uptime(s: f64) -> String {
    let secs = s.max(0.0) as u64;
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    if h > 0 { format!("{h}h {m:02}m") } else { format!("{m}m") }
}

/// Report the last accepted host receipt interval, not the device's sensor rate.
fn temperature_cadence_caption(live: &dewpoint_core::snapshot::LiveTelemetry) -> (String, Option<String>) {
    if live.stale { return ("STALE SAMPLE".to_owned(), None); }
    let Some(c) = live.temp_cadence.as_ref() else { return ("LIVE TELEMETRY".to_owned(), None); };
    let label = c.sample_interval_ms.map(|ms| format!("HOST INTERVAL · {ms} ms"))
        .unwrap_or_else(|| "HOST SAMPLE".to_owned());
    let interval = c.sample_interval_ms.map(|ms| format!("{ms} ms")).unwrap_or_else(|| "Waiting for a second sample".to_owned());
    let cycle = c.poll_cycle_ms.map(|ms| format!("{ms} ms")).unwrap_or_else(|| "Not measured yet".to_owned());
    let tooltip = format!(
        "Last accepted host temperature receipt interval: {interval}\nTemperature request: {} ms\nRead batch: {} ms\nPoll cycle: {cycle}\nHost measurements only; the device firmware sampling rate is unknown.",
        c.temp_request_ms, c.read_batch_ms);
    (label, Some(tooltip))
}

#[cfg(test)]
mod cadence_caption_tests {
    use super::*;
    use dewpoint_core::snapshot::{LiveTelemetry, TemperatureCadence};
    #[test]
    fn caption_reports_host_measurements_and_never_displays_stale_cadence() {
        let mut live = LiveTelemetry::default();
        assert_eq!(temperature_cadence_caption(&live), ("LIVE TELEMETRY".into(), None));
        live.temp_cadence = Some(TemperatureCadence { received_unix_ms: 123, sample_interval_ms: None, temp_request_ms: 15, read_batch_ms: 80, poll_cycle_ms: Some(95) });
        let (caption, tooltip) = temperature_cadence_caption(&live);
        assert_eq!(caption, "HOST SAMPLE");
        assert!(tooltip.unwrap().contains("Waiting for a second sample"));
        live.temp_cadence.as_mut().unwrap().sample_interval_ms = Some(521);
        let (caption, tooltip) = temperature_cadence_caption(&live);
        assert_eq!(caption, "HOST INTERVAL · 521 ms");
        let tooltip = tooltip.unwrap();
        assert!(tooltip.contains("device firmware sampling rate is unknown"));
        assert!(tooltip.contains("Temperature request: 15 ms"));
        live.stale = true;
        assert_eq!(temperature_cadence_caption(&live), ("STALE SAMPLE".into(), None));
    }
}
