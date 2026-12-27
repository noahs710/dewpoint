use crate::app::DabApp;
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::engine::{Op, SettingsPatch};
use dewpoint_core::snapshot::ConnStatus;
use dewpoint_core::store::MIN_OPACITY;
use eframe::egui::{self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};


impl DabApp {
    pub(crate) fn page_settings(&mut self, ui: &mut Ui) {
        let snap = self.snap.clone();
        ScrollArea::vertical().id_salt("page_settings").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
            let total_w = ui.available_width();
            let gap = 12.0;
            let col_w = ((total_w - gap) / 2.0).floor();

            let mut patch = SettingsPatch::default();
            let mut ops: Vec<Op> = Vec::new();
            let mut copy_text: Option<String> = None;
            let mut export_now = false;
            let mut voice_action: Option<u8> = None;
            let mut voice_choice = self.voice_input.clone();
            let mut refresh_voice = false;

            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                // ---------------- left column
                ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(col_w);
                    ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                    // Device card
                    show_glass(ui, glass(18), |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("DEVICE").font(inter_semi(11.5)).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (txt, col) = match snap.connection.status {
                                    ConnStatus::Connected => ("Connected", GREEN),
                                    ConnStatus::Connecting => ("Connecting...", primary()),
                                    ConnStatus::Error => ("Error", RED),
                                    ConnStatus::Disconnected => ("Disconnected", DIM),
                                };
                                status_pill(ui, txt, col);
                            });
                        });
                        if let Some(dev) = &snap.device {
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                icon_tile(ui, egui_phosphor::fill::FLAME, alpha(primary(), 0.15), primary(), 44.0);
                                ui.add_space(4.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
                                    ui.label(RichText::new(&dev.name).font(inter_semi(15.5)).color(TEXT));
                                    ui.label(RichText::new(format!("{} · {} · firmware {} · {}", dev.model, "Bluetooth LE", dev.fw, if dev.serial.is_empty() { "no serial" } else { dev.serial.as_str() })).font(inter(11.5)).color(MUTED));
                                });
                            });
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                let rename_w = 92.0;
                                let field_w = (ui.available_width() - rename_w - 16.0).max(90.0);
                                ui.add(egui::TextEdit::singleline(&mut self.settings_name).desired_width(field_w).char_limit(29).hint_text("Device name (1-29 characters)").font(inter(13.5)));
                                let trimmed = self.settings_name.trim().to_string();
                                let valid = !trimmed.is_empty() && trimmed.chars().count() <= 29 && trimmed != dev.device_name;
                                ui.add_enabled_ui(valid, |ui| {
                                    if button_sized(ui, "Rename", Btn::Primary, rename_w, 32.0).clicked() {
                                        ops.push(Op::SetDeviceName { name: trimmed.clone() });
                                    }
                                });
                            });
                            info_rows(ui, &[
                                ("Serial", if dev.serial.is_empty() { "-".into() } else { dev.serial.clone() }),
                                ("Bluetooth MAC", if dev.mac.is_empty() { "-".into() } else { dev.mac.clone() }),
                                ("Hardware rev", format!("{}", dev.hardware)),
                                ("Protocol API", format!("{} (series {})", dev.fw_api, dev.fw_api >> 16)),
                                ("Uptime", fmt_uptime(dev.uptime_s)),
                                ("Lifetime dabs", format!("{} · {} heat cycles", dev.dabs_total, dev.odom_cycles)),
                                ("Odometer time", fmt_uptime(dev.odom_time_s)),
                                ("Battery", format!("{:.0}% · max charge {}% · low warn {}%", snap.live.battery_pct, dev.max_soc, dev.low_batt_warn)),
                            ]);
                            card_sep(ui);
                            ui.label(RichText::new("Ready mode").font(inter(12.0)).color(MUTED));
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                if chip(ui, "Off", dev.ready_mode.is_none(), primary()).clicked() {
                                    ops.push(Op::SetReadySlot { slot: None });
                                }
                                for slot in 0..4u8 {
                                    let sel = dev.ready_mode == Some(slot);
                                    if chip(ui, &format!("Slot {}", slot + 1), sel, primary()).clicked() {
                                        ops.push(Op::SetReadySlot { slot: Some(slot) });
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                if button_sized(ui, &format!("{}  Refresh", egui_phosphor::regular::ARROWS_CLOCKWISE), Btn::Dark, 0.0, 32.0).clicked() { ops.push(Op::RefreshAll); }
                                if button_sized(ui, &format!("{}  Wake", egui_phosphor::regular::SUN), Btn::Dark, 0.0, 32.0).clicked() { ops.push(Op::Wake); }
                                if button_sized(ui, &format!("{}  Sleep", egui_phosphor::regular::MOON), Btn::Dark, 0.0, 32.0).clicked() { ops.push(Op::Sleep); }
                                if button_sized(ui, &format!("{}  Power off", egui_phosphor::regular::POWER), Btn::Outline(RED), 0.0, 32.0).clicked() { ops.push(Op::PowerOff); }
                                if button_sized(ui, &format!("{}  Disconnect", egui_phosphor::regular::PLUG), Btn::Outline(RED), 0.0, 32.0).clicked() { ops.push(Op::Disconnect); }
                            });
                        } else {
                            ui.add_space(2.0);
                            ui.horizontal_top(|ui| {
                                icon_tile(ui, egui_phosphor::regular::BLUETOOTH, alpha(primary(), 0.14), primary(), 40.0);
                                ui.add_space(4.0);
                                ui.add(egui::Label::new(RichText::new("No device connected. Put your Puffco in pairing mode (hold the button until it blinks blue), then scan.").font(inter(12.5)).color(MUTED)).wrap());
                            });
                            ui.add_space(4.0);
                            if button(ui, &format!("{}  Scan for devices", egui_phosphor::regular::BLUETOOTH), Btn::Primary, 0.0).clicked() {
                                ops.push(Op::Scan);
                            }
                        }
                    });

                    // Recording & safety
                    show_glass(ui, glass(18), |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        ui.label(RichText::new("RECORDING & SAFETY").font(inter_semi(11.5)).color(MUTED));
                        ui.add_space(2.0);
                        let mut auto_record = snap.settings.auto_record;
                        if setting_row(ui, egui_phosphor::regular::RECORD, "Auto-record sessions", "Score every heating session from its live telemetry trace and save it to history.", &mut auto_record) {
                            patch.auto_record = Some(auto_record);
                        }
                        card_sep(ui);
                        let mut cutoff = snap.settings.emergency_cutoff;
                        if setting_row(ui, egui_phosphor::regular::SHIELD_CHECK, "Emergency thermal cutoff", &format!("Automatically stops heating and aborts curve runs if the chamber reaches {:.0}°F.", snap.settings.emergency_cutoff_f), &mut cutoff) {
                            patch.emergency_cutoff = Some(cutoff);
                        }
                        card_sep(ui);
                        let mut notify = snap.settings.notify_unlocks;
                        if setting_row(ui, egui_phosphor::regular::TROPHY, "Celebrate unlocks", "Show a summary card with XP, grade and new achievements when a session ends.", &mut notify) {
                            patch.notify_unlocks = Some(notify);
                        }
                        card_sep(ui);
                        let mut live_driver = snap.settings.curve_driver_live;
                        if setting_row(ui, egui_phosphor::regular::CHART_LINE_UP, "Governor live driver", "Steer the chamber during curve runs via the live target field; falls back to boost overrides automatically.", &mut live_driver) {
                            patch.curve_driver_live = Some(live_driver);
                        }
                        card_sep(ui);
                        let mut live_scoring = snap.settings.live_scoring;
                        if setting_row(ui, egui_phosphor::regular::TARGET, "Live scoring overlay", "Show a live score breakdown from device telemetry and estimated draw consistency.", &mut live_scoring) {
                            patch.live_scoring = Some(live_scoring);
                        }
                        card_sep(ui);
                        let mut tray = snap.settings.minimize_to_tray;
                        if setting_row(ui, egui_phosphor::regular::ARROWS_IN, "Minimize to tray when closed", "Closing the window hides it to the system tray and keeps the Bluetooth connection and active session alive. Use the tray menu to reopen or quit.", &mut tray) {
                            patch.minimize_to_tray = Some(tray);
                        }
                    });

                    // Data & storage
                    show_glass(ui, glass(18), |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        ui.label(RichText::new("DATA & STORAGE").font(inter_semi(11.5)).color(MUTED));
                        let path = self.engine.store_path();
                        let path_txt = if path.as_os_str().is_empty() { "(in-memory)".to_string() } else { path.display().to_string() };
                        well(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(&path_txt).font(mono(10.5)).color(MUTED)).truncate());
                        });
                        ui.label(RichText::new("Everything is stored locally in a single versioned JSON file: sessions, custom curves, achievements and settings. No account, no cloud.").font(inter(11.5)).color(MUTED));
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            if button(ui, &format!("{}  Export data", egui_phosphor::regular::EXPORT), Btn::Dark, 0.0).clicked() {
                                export_now = true;
                            }
                            if button(ui, &format!("{}  Copy store path", egui_phosphor::regular::COPY), Btn::Ghost, 0.0).clicked() {
                                copy_text = Some(path_txt.clone());
                            }
                        });
                        ui.add_space(2.0);
                        card_sep(ui);
                        ui.horizontal(|ui| {
                            let btn_w = if self.confirm_clear { 254.0 } else { 136.0 };
                            let text_w = (ui.available_width() - btn_w - 8.0).max(140.0);
                            ui.allocate_ui_with_layout(Vec2::new(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(text_w);
                                ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
                                ui.label(RichText::new("Session history").font(inter_med(13.5)).color(TEXT));
                                ui.add(egui::Label::new(RichText::new(format!("{} sessions stored. Clearing history keeps your custom curves and settings.", snap.sessions.len())).font(inter(11.0)).color(MUTED)).wrap());
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if self.confirm_clear {
                                    if button_sized(ui, "Yes, delete all", Btn::Danger, 0.0, 32.0).clicked() {
                                        ops.push(Op::ClearSessions);
                                        self.confirm_clear = false;
                                    }
                                    if button_sized(ui, "Cancel", Btn::Ghost, 0.0, 32.0).clicked() {
                                        self.confirm_clear = false;
                                    }
                                } else if button_sized(ui, "Clear history", Btn::Danger, 0.0, 32.0).clicked() {
                                    self.confirm_clear = true;
                                }
                            });
                        });
                    });
                });

                // ---------------- right column
                ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(col_w);
                    ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                    // API server
                    show_glass(ui, glass(18), |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("REST API SERVER").font(inter_semi(11.5)).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if snap.api.running {
                                    status_pill(ui, &format!("Running · :{}", snap.api.port), GREEN);
                                } else if snap.settings.api_enabled {
                                    status_pill(ui, "Not running - port busy?", GOLD);
                                } else {
                                    status_pill(ui, "Disabled", DIM);
                                }
                            });
                        });
                        ui.label(RichText::new("Dewpoint runs an embedded HTTP + WebSocket API for dashboards, scripts and home automation. It binds to localhost only and rejects browser requests from non-local origins.").font(inter(12.0)).color(MUTED));
                        let url = format!("http://127.0.0.1:{}", snap.api.port);
                        Frame::new()
                            .fill(field_fill())
                            .stroke(Stroke::new(1.0, glass_border_soft()))
                            .corner_radius(CornerRadius::same(14))
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&url).font(mono(12.0)).color(secondary()));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if button_sized(ui, &format!("{}  Copy", egui_phosphor::regular::COPY), Btn::Ghost, 0.0, 26.0).clicked() {
                                            copy_text = Some(url.clone());
                                        }
                                    });
                                });
                                ui.label(RichText::new(format!("WebSocket · ws://127.0.0.1:{}/api/ws", snap.api.port)).font(mono(10.5)).color(MUTED));
                            });
                        ui.add_space(2.0);
                        let mut enabled = snap.settings.api_enabled;
                        if setting_row(ui, egui_phosphor::regular::GLOBE, "Enable API server", "Starts or stops the embedded server immediately.", &mut enabled) {
                            patch.api_enabled = Some(enabled);
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Port").font(inter(12.0)).color(MUTED));
                            ui.add(egui::TextEdit::singleline(&mut self.settings_port).desired_width(78.0).font(mono(12.0)).char_limit(5));
                            let parsed = self.settings_port.trim().parse::<u16>().ok().filter(|p| *p >= 1024);
                            let changed = parsed.map(|p| p != snap.settings.api_port).unwrap_or(false);
                            ui.add_enabled_ui(parsed.is_some() && changed, |ui| {
                                if button_sized(ui, "Apply port", Btn::Primary, 0.0, 32.0).clicked() {
                                    if let Some(p) = parsed {
                                        patch.api_port = Some(p);
                                        if !snap.settings.api_enabled {
                                            patch.api_enabled = Some(true);
                                        }
                                    }
                                }
                            });
                            if let Some(p) = parsed {
                                if p != snap.settings.api_port {
                                    ui.label(RichText::new(format!("restarts on :{p}")).font(inter(11.0)).color(DIM));
                                }
                            } else {
                                ui.label(RichText::new("1024-65535").font(inter(11.0)).color(RED));
                            }
                        });
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                            for ep in ["GET /api/snapshot", "GET /api/telemetry", "GET /api/stats", "GET /api/devices", "GET /api/openapi.json", "WS /api/ws (+ commands)", "POST /api/device/scan", "POST /api/device/connect", "POST /api/session/start", "POST /api/session/stop", "PUT /api/profiles/{slot}", "POST /api/curves/{id}/run", "POST /api/curves/{id}/duplicate", "POST /api/curves/sample", "POST /api/lantern/start", "GET /api/sessions", "GET /api/sessions/export.csv", "GET /api/achievements", "GET /api/export"] {
                                glass_tag(ui, ep);
                            }
                        });
                        ui.add_space(2.0);
                        let openapi = format!("http://127.0.0.1:{}/api/openapi.json", snap.api.port);
                        ui.add(egui::Label::new(RichText::new(format!("OpenAPI spec · {openapi}")).font(mono(10.5)).color(DIM)).truncate());
                        if button_sized(ui, &format!("{}  Copy OpenAPI URL", egui_phosphor::regular::COPY), Btn::Ghost, 0.0, 28.0).clicked() {
                            copy_text = Some(openapi.clone());
                        }
                    });

                    // Voice control
                    show_glass(ui, glass(18), |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        let voice_status = self.voice_status.clone();
                        let voice_on = self.voice.is_some();
                        let muted = self.voice.as_ref().map(|v| v.is_muted()).unwrap_or(false);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("VOICE CONTROL").font(inter_semi(11.5)).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if let Some(st) = &voice_status {
                                    let col = match st.state {
                                        dewpoint_voice::VoiceState::Listening => GREEN,
                                        dewpoint_voice::VoiceState::Starting => GOLD,
                                        dewpoint_voice::VoiceState::Muted => MUTED,
                                        dewpoint_voice::VoiceState::NoMic
                                        | dewpoint_voice::VoiceState::PermissionDenied
                                        | dewpoint_voice::VoiceState::Unsupported
                                        | dewpoint_voice::VoiceState::Error => GOLD,
                                        dewpoint_voice::VoiceState::Off => DIM,
                                    };
                                    let label = match st.state {
                                        dewpoint_voice::VoiceState::Listening => "Listening",
                                        dewpoint_voice::VoiceState::Starting => "Starting...",
                                        dewpoint_voice::VoiceState::Muted => "Muted",
                                        dewpoint_voice::VoiceState::NoMic => "No microphone",
                                        dewpoint_voice::VoiceState::PermissionDenied => "Permission needed",
                                        dewpoint_voice::VoiceState::Unsupported => "Unavailable",
                                        dewpoint_voice::VoiceState::Error => "Error",
                                        dewpoint_voice::VoiceState::Off => "Off",
                                    };
                                    status_pill(ui, label, col);
                                } else {
                                    status_pill(ui, "Off", DIM);
                                }
                            });
                        });
                        ui.add(egui::Label::new(RichText::new("Allow microphone access for desktop apps in Windows. When available, automatic volume leveling helps even out quiet and loud speech for local commands.").font(inter(12.0)).color(MUTED)).wrap());
                        if let Some(st) = &voice_status {
                            Frame::new()
                                .fill(field_fill())
                                .stroke(Stroke::new(1.0, glass_border_soft()))
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 5.0);
                                    ui.label(RichText::new(&st.engine).font(mono(10.5)).color(secondary()));
                                    if !st.detail.is_empty() {
                                        ui.add(egui::Label::new(RichText::new(&st.detail).font(inter(11.5)).color(MUTED)).wrap());
                                    }
                                    let live = st.partial_phrase.clone().or_else(|| st.last_phrase.clone());
                                    if let Some(p) = live {
                                        ui.add(egui::Label::new(RichText::new(format!("Heard: \"{}\"", p)).font(inter_med(12.0)).color(TEXT)).wrap());
                                    }
                                    if let Some(cmd) = &st.last_command {
                                        ui.label(RichText::new(format!("Last command: {}", cmd)).font(inter(11.5)).color(MUTED));
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Input level").font(inter(11.0)).color(MUTED));
                                        let w = (ui.available_width() - 8.0).max(40.0);
                                        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 8.0), Sense::hover());
                                        let lvl = st.input_level.clamp(0.0, 1.0);
                                        ui.painter().rect_filled(rect, CornerRadius::same(4), alpha(Color32::WHITE, 0.08));
                                        if lvl > 0.01 {
                                            let mut f = rect;
                                            f.set_width((rect.width() * lvl).max(4.0));
                                            ui.painter().rect_filled(f, CornerRadius::same(4), secondary());
                                        }
                                    });
                                });
                        }
                        refresh_voice = self.voice_picker(ui, "settings_voice_input", &mut voice_choice);
                        if muted && self.voice_input_pending {
                            ui.label(RichText::new("The selected microphone will be used when you unmute.").font(inter(11.5)).color(MUTED));
                        }
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            if voice_on {
                                if !muted && button(ui, "Retry microphone", Btn::Dark, 0.).clicked() { voice_action = Some(6); }
                                let label = if muted { format!("{}  Unmute", egui_phosphor::regular::MICROPHONE) } else { format!("{}  Mute", egui_phosphor::regular::MICROPHONE_SLASH) };
                                if button(ui, &label, Btn::Outline(if muted { primary() } else { secondary() }), 0.0).clicked() {
                                    voice_action = Some(1);
                                }

                                if button(ui, &format!("{}  Turn off", egui_phosphor::regular::POWER), Btn::Ghost, 0.0).clicked() {
                                    voice_action = Some(2);
                                }
                            } else if button(ui, &format!("{}  Turn on voice control", egui_phosphor::regular::MICROPHONE), Btn::Primary, 0.0).clicked() {
                                voice_action = Some(3);
                            }
                            if button_sized(ui, "Sound settings", Btn::Ghost, 0., 32.).clicked() { voice_action = Some(7); }
                            if button_sized(ui, &format!("{}  Mic settings", egui_phosphor::regular::GEAR), Btn::Ghost, 0.0, 32.0).clicked() {
                                voice_action = Some(4);
                            }
                            if button_sized(ui, &format!("{}  Speech settings", egui_phosphor::regular::WAVEFORM), Btn::Ghost, 0.0, 32.0).clicked() {
                                voice_action = Some(5);
                            }
                        });
                        ui.add(egui::Label::new(RichText::new("Try “open curves”, “more time”, “stop” or “mute”. Local commands require a compatible Windows speech language pack.").font(inter(11.0)).color(MUTED)).wrap());
                    });

                    // Bluetooth & devices
                    show_glass(ui, glass(18), |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        ui.label(RichText::new("BLUETOOTH & DEVICES").font(inter_semi(11.5)).color(MUTED));
                        ui.label(RichText::new("Scanning finds nearby Puffco devices by manufacturer ID and stops as soon as they appear (about 2 seconds). Pass --all-ble on the command line to list every Bluetooth LE device.").font(inter(12.0)).color(MUTED));
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            let scanning = snap.scan.scanning;
                            ui.add_enabled_ui(!scanning, |ui| {
                                let label = if scanning { format!("{}  Scanning...", egui_phosphor::regular::SPINNER) } else { format!("{}  Scan now", egui_phosphor::regular::MAGNIFYING_GLASS) };
                                if button(ui, &label, Btn::Outline(primary()), 0.0).clicked() { ops.push(Op::Scan); }
                            });
                            if button(ui, &format!("{}  Device picker", egui_phosphor::regular::BLUETOOTH), Btn::Dark, 0.0).clicked() {
                                self.show_connect = true;
                            }
                        });
                        card_sep(ui);
                        ui.label(RichText::new("Connect when Dewpoint opens").font(inter_semi(14.)).color(TEXT));
                        let preferred = snap.settings.startup_device.as_ref();
                        let current = snap.connection.device_id.as_ref();
                        if let Some(saved) = preferred {
                            ui.label(RichText::new(format!("{} · {}", saved.name, saved.id)).font(inter(12.)).color(secondary()));
                            if button(ui, "Turn off auto-connect", Btn::Dark, 0.).clicked() {
                                ops.push(Op::RememberDevice(false));
                            }
                        }
                        if let (Some(id), Some(info)) = (current, &snap.device) {
                            if preferred.is_none_or(|saved| &saved.id != id) {
                                ui.label(RichText::new(format!("Connected: {} · {}", info.name, id)).font(inter(12.)).color(MUTED));
                                if button(ui, "Use connected device", Btn::Outline(primary()), 0.).clicked() {
                                    ops.push(Op::RememberDevice(true));
                                }
                            }
                        } else if preferred.is_none() {
                            ui.label(RichText::new("Connect your preferred device first, then select it here.").font(inter(12.)).color(MUTED));
                        }
                        if snap.scan.last_scan.is_some() {
                            ui.label(RichText::new(format!("Last scan: {} · {} device(s) found · Bluetooth {}", short_time(snap.scan.last_scan.as_deref().unwrap_or("")), snap.scan.devices.len(), if snap.scan.bluetooth_on { "on" } else { "off" })).font(mono(10.5)).color(DIM));
                        }
                    });

                    // About
                    show_glass(ui, glass(18), |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                        ui.label(RichText::new("ABOUT").font(inter_semi(11.5)).color(MUTED));
                        ui.label(RichText::new(format!("Dewpoint v{}", env!("CARGO_PKG_VERSION"))).font(inter_semi(18.0)).color(TEXT));
                        ui.label(RichText::new("A fast, local-first desktop companion for Puffco Peak Pro and Proxy, written in Rust. A native replacement for the official web app with live telemetry, heat curves, dab scoring, achievements and mood lights.").font(inter(12.0)).color(MUTED));
                        ui.add_space(2.0);
                        about_rows(ui, &[
                            ("Protocol", "Puffco Lorax BLE (SHA-256 challenge unlock, ReadShort/WriteShort)".to_string()),
                            ("Transports", "Bluetooth LE via btleplug on Windows, macOS and Linux".to_string()),
                            ("Interface", "egui + glow · Space Grotesk, Inter, JetBrains Mono · Phosphor icons".to_string()),
                            ("Engine", "dewpoint-core + dewpoint-api (axum REST + WebSocket) + dewpoint-desktop".to_string()),
                            ("Credits", "Inspired by puffsn0w / Puff Studio, puffco-py and the Puffco reverse engineering community".to_string()),
                            ("Disclaimer", "Independent project. Not affiliated with or endorsed by Puffco.".to_string()),
                        ]);
                        card_sep(ui);
                        info_rows(ui, &[
                            ("License", "MIT".to_string()),
                            ("OpenAPI", format!("http://127.0.0.1:{}/api/openapi.json", snap.api.port)),
                        ]);
                        ui.add_space(2.0);
                        ui.horizontal_top(|ui| {
                            icon_tile(ui, egui_phosphor::regular::KEYBOARD, alpha(iris(), 0.16), iris_hi(), 30.0);
                            ui.add_space(4.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
                                ui.label(RichText::new("Keyboard shortcuts").font(inter_med(12.0)).color(TEXT));
                                ui.add(egui::Label::new(RichText::new("Ctrl+K command palette · Ctrl+1..8 switch pages · ? shortcuts sheet · Esc close overlay").font(inter(11.0)).color(MUTED)).wrap());
                            });
                        });
                    });
                });
            });

            if !patch_is_empty(&patch) {
                ops.push(Op::UpdateSettings(Box::new(patch)));
            }
            for op in ops {
                self.cmd(op);
            }
            match voice_action {
                Some(1) if self.voice_input_pending => self.start_voice(),
                Some(1) => {
                    if let Some(v) = &self.voice {
                        let muted = v.is_muted();
                        v.set_muted(!muted);
                        self.voice_status = Some(v.status());
                    }
                }
                Some(7) => {
                    if let Err(e) = dewpoint_voice::open_sound_settings() {
                        self.toast(format!("Could not open sound settings: {e}"), RED);
                    }
                }
                Some(6) => self.start_voice(),
                Some(2) => self.disable_voice(),
                Some(3) => self.enable_voice(),
                Some(4) => {
                    if let Err(e) = dewpoint_voice::open_mic_privacy_settings() {
                        self.toast(format!("Could not open settings: {e}"), RED);
                    }
                }
                Some(5) => {
                    if let Err(e) = dewpoint_voice::open_speech_privacy_settings() {
                        self.toast(format!("Could not open settings: {e}"), RED);
                    }
                }
                _ => {}
            }
            if refresh_voice {
                self.refresh_voice_inputs();
            }
            if voice_choice != self.voice_input {
                self.set_voice_input(voice_choice);
            }
            if let Some(t) = copy_text {
                ui.ctx().copy_text(t);
                self.toast("Copied to clipboard.", GREEN);
            }
            if export_now {
                if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).set_file_name("dewpoint-export.json").save_file() {
                    match serde_json::to_vec_pretty(&self.engine.store_data()).map_err(|e| e.to_string()).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                        Ok(()) => self.toast(format!("Exported data to {}", path.display()), GREEN),
                        Err(e) => self.toast(format!("Export failed: {e}"), RED),
                    }
                }
            }
        });
    }
}

fn patch_is_empty(p: &SettingsPatch) -> bool {
    p.api_enabled.is_none() && p.api_port.is_none() && p.auto_record.is_none() && p.emergency_cutoff.is_none() && p.notify_unlocks.is_none() && p.curve_driver_live.is_none() && p.live_scoring.is_none() && p.onboarding_done.is_none() && p.pairing_experienced.is_none() && p.pairing_tutorial_done.is_none() && p.minimize_to_tray.is_none() && p.window_opacity.is_none() && p.hud_opacity.is_none() && p.voice_input.is_none() && p.theme.is_none()
}

pub(super) fn opacity_slider(ui: &mut Ui, icon: &str, label: &str, desc: &str, value: f32, color: Color32) -> Option<f32> {
    let mut v = if value.is_finite() { value.clamp(MIN_OPACITY, 1.0) } else { 1.0 };
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon).font(inter_med(14.0)).color(color));
        ui.add_space(2.0);
        ui.label(RichText::new(label).font(inter_med(13.5)).color(TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("{:.0}%", v * 100.0)).font(mono_bold(11.5)).color(color));
        });
    });
    ui.label(RichText::new(desc).font(inter(11.0)).color(MUTED));
    ui.add_space(2.0);
    slider_style(ui, color);
    ui.spacing_mut().slider_width = ui.available_width() - 4.0;
    let resp = ui.add(egui::Slider::new(&mut v, MIN_OPACITY..=1.0).show_value(false));
    if resp.changed() { Some(v) } else { None }
}

fn card_sep(ui: &mut Ui) {
    ui.add_space(4.0);
    divider(ui);
    ui.add_space(4.0);
}

fn status_pill(ui: &mut Ui, text: &str, col: Color32) -> egui::Response {
    let font = inter_med(11.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, col);
    let size = Vec2::new(galley.size().x + 38.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), alpha(col, 0.13));
    p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, alpha(col, 0.32)), StrokeKind::Inside);
    p.circle_filled(egui::pos2(rect.left() + 13.0, rect.center().y), 3.2, col);
    p.galley(egui::pos2(rect.left() + 22.0, rect.center().y - galley.size().y / 2.0), galley, col);
    resp
}

fn glass_tag(ui: &mut Ui, text: &str) {
    let font = mono(11.0);
    let col = MUTED;
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, col);
    let size = Vec2::new(galley.size().x + 18.0, 24.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(7), alpha(field_fill(), 0.62));
    p.rect_stroke(rect, CornerRadius::same(7), Stroke::new(1.0, glass_border_soft()), StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2.0, galley, col);
}

fn well(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(field_fill())
        .stroke(Stroke::new(1.0, glass_border_soft()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn setting_row(ui: &mut Ui, glyph: &str, title: &str, desc: &str, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        icon_tile(ui, glyph, glass_fill(), SILVER, 36.0);
        let text_w = (ui.available_width() - 62.0).max(120.0);
        ui.allocate_ui_with_layout(Vec2::new(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(text_w);
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
            ui.label(RichText::new(title).font(inter_semi(13.5)).color(TEXT));
            ui.add(egui::Label::new(RichText::new(desc).font(inter(12.0)).color(MUTED)).wrap());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let resp = toggle(ui, value);
            if resp.changed() {
                changed = true;
            }
        });
    });
    changed
}

fn info_rows(ui: &mut Ui, rows: &[(&str, String)]) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
        for (k, v) in rows {
            ui.horizontal(|ui| {
                ui.label(RichText::new(*k).font(inter(12.0)).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(v).font(mono(11.5)).color(TEXT)).truncate());
                });
            });
        }
    });
}

fn about_rows(ui: &mut Ui, rows: &[(&str, String)]) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        for (k, v) in rows {
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(92.0, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(92.0);
                    ui.label(RichText::new(*k).font(inter(11.5)).color(DIM));
                });
                ui.add(egui::Label::new(RichText::new(v).font(inter(12.0)).color(MUTED)).wrap());
            });
        }
    });
}

fn fmt_uptime(s: f64) -> String {
    let secs = s.max(0.0) as u64;
    let d = secs / 86400;
    let h = (secs % 86400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d}d {h}h {m:02}m")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}
