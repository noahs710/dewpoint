use crate::app::DabApp;
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::engine::Op;
use dewpoint_core::codec::{Rgb, ANIM_STEADY};
use dewpoint_core::fields::Family;
use dewpoint_core::lantern::{self, LanternKind, LedParams};
use dewpoint_core::profile::{Profile, ProfileLighting, ProfileLightingFormat};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};
use std::ops::RangeInclusive;

const PALETTE: [(u8, u8, u8); 16] = [
    (201, 242, 90),
    (95, 227, 216),
    (156, 123, 255),
    (255, 111, 181),
    (255, 209, 102),
    (88, 224, 143),
    (122, 167, 255),
    (240, 244, 252),
    (255, 138, 76),
    (255, 87, 94),
    (255, 170, 204),
    (124, 255, 178),
    (80, 200, 255),
    (190, 140, 255),
    (255, 236, 179),
    (120, 130, 255),
];

const PALETTE_NAMES: [&str; 16] = [
    "Lime", "Aqua", "Violet", "Pink", "Gold", "Green", "Sky", "Frost", "Sunset", "Coral", "Rose", "Mint", "Ice", "Orchid",
    "Warm White", "Indigo",
];

const LABEL_W: f32 = 96.0;
const CHIP_W: f32 = 58.0;
const BOOST_LABEL_W: f32 = 64.0;
const BOOST_CHIP_W: f32 = 48.0;

impl DabApp {
    pub(crate) fn page_profiles(&mut self, ui: &mut Ui) {
        let snap = self.snap.clone();
        ScrollArea::vertical().id_salt("page_profiles").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
            let connected = self.connected();
            if !connected {
                show_glass(ui, glass_tint(12, GOLD), |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        icon_tile(ui, egui_phosphor::fill::INFO, alpha(GOLD, 0.16), GOLD, 34.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new("Showing the default profiles").font(inter_med(13.5)).color(TEXT));
                            ui.label(RichText::new("Connect your Puffco to read, edit and save the four profiles stored in flash memory.").font(inter(12.0)).color(MUTED));
                        });
                    });
                });
            }
            let gap = 12.0;
            let cw = ((ui.available_width() - gap) / 2.0).floor();
            let active_slot = snap.active_slot;
            let heating = snap.live.heating || snap.live.state.is_heating() || snap.session.active;
            let locked = heating || snap.curve_run.is_some();
            let saving_slot = self.profile_saving;
            let family = snap.device.as_ref().map(|device| device.family);
            let mut save: Option<(Profile, Profile)> = None;
            let mut revert: Option<usize> = None;
            let mut reset: Option<usize> = None;
            let mut select: Option<u8> = None;
            for row in 0..2 {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
                    for col in 0..2 {
                        let slot = (row * 2 + col) as usize;
                        if self.profile_drafts.len() != 4 {
                            self.profile_drafts = (0..4).map(|s| snap.profiles.iter().find(|p| p.slot == s).cloned().unwrap_or_else(|| Profile::default_slot(s))).collect();
                            self.profile_base = self.profile_drafts.clone();
                        }
                        let draft = &mut self.profile_drafts[slot];
                        let saved = snap.profiles.iter().find(|p| p.slot == slot as u8).cloned().unwrap_or_else(|| Profile::default_slot(slot as u8));
                        let dirty = profile_dirty(draft, &saved);
                        let is_active = active_slot == Some(slot as u8);
                        let slot_col = Color32::from_rgb(draft.color.r, draft.color.g, draft.color.b);
                        ui.allocate_ui_with_layout(Vec2::new(cw, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(cw);
                            let frame = if is_active { glass_tint(16, slot_col) } else { glass(16) };
                            show_glass(ui, frame, |ui| {
                                let inner_w = ui.available_width();
                                ui.set_width(inner_w);
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);

                                // Header: squircle tile, slot label, state pills, name, colour orb.
                                let name_w = (inner_w - 90.0).max(120.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                                    let p = ui.painter();
                                    p.rect_filled(r, CornerRadius::same(13), alpha(slot_col, 0.16));
                                    sheen(p, r.shrink(1.0), 12, 0.12);
                                    p.rect_stroke(r, CornerRadius::same(13), Stroke::new(1.0, alpha(slot_col, 0.45)), StrokeKind::Inside);
                                    p.text(r.center(), Align2::CENTER_CENTER, format!("{}", slot + 1), mono_bold(17.0), slot_col);

                                    ui.allocate_ui_with_layout(Vec2::new(name_w, 46.0), Layout::top_down(Align::Min), |ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(RichText::new(format!("SLOT {}", slot + 1)).font(inter_semi(10.5)).color(DIM));
                                            if is_active {
                                                pill(ui, "ACTIVE", primary_hi(), alpha(primary(), 0.16));
                                            }
                                            if dirty {
                                                pill(ui, "UNSAVED", GOLD, alpha(GOLD, 0.14));
                                            }
                                        });
                                        if connected {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut draft.name)
                                                    .font(inter_semi(17.0))
                                                    .frame(Frame::NONE)
                                                    .margin(Margin::same(0))
                                                    .desired_width(name_w)
                                                    .char_limit(29)
                                                    .text_color(TEXT)
                                                    .hint_text("Name your profile"),
                                            );
                                        } else {
                                            ui.add_space(3.0);
                                            let title = if draft.name.trim().is_empty() { "Untitled profile" } else { draft.name.trim() };
                                            ui.label(RichText::new(title).font(inter_semi(17.0)).color(TEXT));
                                        }
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        let (cr, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                                        let c = cr.center();
                                        let p = ui.painter();
                                        p.circle_filled(c, 13.5, alpha(slot_col, 0.10));
                                        p.circle_filled(c, 9.5, alpha(slot_col, 0.35));
                                        p.circle_stroke(c, 9.5, Stroke::new(1.0, alpha(slot_col, 0.75)));
                                        p.circle_filled(c, 6.5, slot_col);
                                        p.circle_filled(c + Vec2::new(-2.2, -2.4), 2.0, alpha(Color32::WHITE, 0.55));
                                    });
                                });

                                ui.add_space(2.0);
                                let mut color_input_valid = true;
                                ui.add_enabled_ui(connected, |ui| {
                                    let t_txt = format!("{:.0}°F", draft.temp_f);
                                    form_slider(ui, "Temperature", &mut draft.temp_f, 400.0..=644.0, t_txt, primary_hi());
                                    let d_txt = format!("{:.0} s", draft.duration_s);
                                    form_slider(ui, "Duration", &mut draft.duration_s, 15.0..=120.0, d_txt, secondary());
                                    let i_txt = format!("{:.0}%", draft.intensity * 100.0);
                                    form_slider(ui, "Vapor intensity", &mut draft.intensity, 0.0..=1.0, i_txt, SILVER);

                                    ui.add_space(2.0);
                                    Frame::new()
                                        .fill(field_fill())
                                        .stroke(Stroke::new(1.0, glass_border_soft()))
                                        .corner_radius(CornerRadius::same(12))
                                        .inner_margin(Margin { left: 10, right: 10, top: 6, bottom: 6 })
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.spacing_mut().item_spacing.x = 12.0;
                                            ui.columns(2, |cols| {
                                                let bt = format!("+{:.0}°F", draft.boost_temp_f);
                                                compact_slider(&mut cols[0], "Boost temp", &mut draft.boost_temp_f, 1.0..=36.0, &bt, primary_hi());
                                                let bd = format!("+{:.0}s", draft.boost_time_s);
                                                compact_slider(&mut cols[1], "Boost time", &mut draft.boost_time_s, 1.0..=60.0, &bd, secondary());
                                            });
                                        });

                                    ui.add_space(2.0);
                                    Frame::new()
                                        .fill(field_fill())
                                        .stroke(Stroke::new(1.0, glass_border_soft()))
                                        .corner_radius(CornerRadius::same(12))
                                        .inner_margin(Margin { left: 10, right: 10, top: 8, bottom: 8 })
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                                            // Incomplete color text is not part of Profile; keep that editor
                                            // stable while this slot awaits its canonical save acknowledgement.
                                            color_input_valid = ui.add_enabled_ui(saving_slot != Some(slot as u8), |ui| {
                                                profile_lighting_editor(ui, draft, &saved, family, slot)
                                            }).inner;
                                        });
                                });

                                ui.add_space(2.0);
                                divider(ui);
                                ui.add_space(2.0);

                                // Recompute after editing, so the footer cannot act on stale dirty state.
                                let dirty = profile_dirty(draft, &saved);
                                let is_default = fields_are_default(draft);
                                let lighting_valid = color_input_valid && valid_lighting(draft, &saved, family);
                                let save_enabled = profile_save_allowed(connected, locked, saving_slot.is_some(), dirty, lighting_valid);
                                let select_enabled = connected && !is_active && !locked && saving_slot.is_none();
                                ui.horizontal_wrapped(|ui| {
                                    let (sc, st) = if !connected {
                                        (MUTED, "Offline preview")
                                    } else if saving_slot == Some(slot as u8) {
                                        (secondary(), "Saving flash…")
                                    } else if dirty {
                                        (GOLD, "Unsaved changes")
                                    } else if is_active && heating {
                                        (primary_hi(), "Heating now")
                                    } else if is_active {
                                        (primary(), "Active saved profile")
                                    } else {
                                        (MUTED, "Ready")
                                    };
                                    let (dr, _) = ui.allocate_exact_size(Vec2::new(12.0, 22.0), Sense::hover());
                                    ui.painter().circle_stroke(dr.center(), 3.2, Stroke::new(1.4, alpha(sc, 0.85)));
                                    ui.label(RichText::new(st).font(inter_med(12.0)).color(sc));
                                    if locked {
                                        ui.label(RichText::new("Flash writes and selection locked while a session or curve is active.").font(inter(10.5)).color(GOLD));
                                    } else if dirty && !color_input_valid {
                                        ui.label(RichText::new("Enter a complete six-digit color or choose a swatch before saving.").font(inter(10.5)).color(GOLD));
                                    } else if dirty && !lighting_valid {
                                        ui.label(RichText::new("Lighting choice cannot be saved in this slot; keep the existing lighting or choose a supported effect.").font(inter(10.5)).color(GOLD));
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 5.0);
                                    let save_label = if saving_slot == Some(slot as u8) { "Saving…" } else { "Save to flash" };
                                    let save_tip = if !connected { "Connect the device to save this slot." }
                                        else if locked { "Flash saves are locked during an active heating session or curve." }
                                        else if saving_slot.is_some() { "Wait for the previous flash save to complete." }
                                        else if !color_input_valid { "Finish the six-digit color entry or select a swatch." }
                                        else if !lighting_valid { "The current lighting draft cannot be safely encoded for the recorded slot format." }
                                        else if !dirty { "There are no unsaved changes." }
                                        else { "Write this draft to the slot. Saving does not select the slot." };
                                    if profile_button(ui, save_label, Btn::Primary, save_enabled, save_tip).clicked() {
                                        save = Some((draft.clone(), save_payload(draft, &saved)));
                                    }
                                    let select_tip = if dirty { "Select the existing saved profile without saving this draft." } else { "Select the profile already stored in this slot." };
                                    let select_label = if is_active { "Selected" } else { "Select saved" };
                                    if profile_button(ui, select_label, Btn::Soft, select_enabled, select_tip).clicked() {
                                        select = Some(slot as u8);
                                    }
                                    if dirty && profile_button(ui, "Revert", Btn::Ghost, saving_slot.is_none(), "Discard the whole draft and reload the latest saved profile.").clicked() {
                                        revert = Some(slot);
                                    }
                                    if connected && !is_default && profile_button(ui, "Reset fields", Btn::Ghost, saving_slot.is_none(), "Reset profile settings to defaults but keep the lighting draft.").clicked() {
                                        reset = Some(slot);
                                    }
                                });
                            });
                        });
                    }
                });
            }
            if let Some(slot) = revert {
                if let Some(b) = snap.profiles.iter().find(|p| p.slot == slot as u8) {
                    self.profile_drafts[slot] = b.clone();
                    reset_hex_buffer(ui, slot, b.color);
                }
            }
            if let Some(slot) = reset {
                let draft = &self.profile_drafts[slot];
                self.profile_drafts[slot] = reset_profile_fields(draft);
            }
            if let Some((submitted, payload)) = save {
                self.save_profile_draft(submitted, payload);
            }
            if let Some(slot) = select {
                self.cmd(Op::SelectSlot { slot });
            }
        });
    }
}

fn can_replace_color(family: Option<Family>, format: ProfileLightingFormat) -> bool {
    match (family, format) {
        (Some(_), ProfileLightingFormat::Compact) => true,
        (Some(Family::Peak), ProfileLightingFormat::CborColor | ProfileLightingFormat::CborMood) => true,
        _ => false,
    }
}

fn valid_lighting(draft: &Profile, saved: &Profile, family: Option<Family>) -> bool {
    match &draft.lighting {
        ProfileLighting::Legacy | ProfileLighting::Preserve => true,
        ProfileLighting::Color => can_replace_color(family, saved.lighting_format),
        ProfileLighting::Mood { kind, params } => family.is_some_and(|family| {
            let mut effective = draft.clone();
            effective.lighting_format = saved.lighting_format;
            effective.supports_native_mood(family, *kind, params)
        }),
    }
}

/// Comparing against the saved readback treats explicit preserve and legacy
/// no-op intent identically, but explicit color/mood replacement stays dirty
/// even if its representative RGB happens to equal the old display color.
fn profile_dirty(draft: &Profile, saved: &Profile) -> bool {
    let mut effective = draft.clone();
    effective.lighting_format = saved.lighting_format;
    if matches!(&effective.lighting, ProfileLighting::Legacy | ProfileLighting::Preserve) {
        effective.lighting = saved.lighting.clone();
        effective.color = saved.color;
    }
    &effective != saved
}

fn save_payload(draft: &Profile, saved: &Profile) -> Profile {
    let mut p = draft.clone().sanitized();
    p.lighting_format = saved.lighting_format;
    if matches!(&p.lighting, ProfileLighting::Legacy | ProfileLighting::Preserve) {
        p.lighting = ProfileLighting::Preserve;
        p.color = saved.color;
    }
    p
}

fn reset_profile_fields(draft: &Profile) -> Profile {
    let mut p = Profile::default_slot(draft.slot);
    p.color = draft.color;
    p.lighting = draft.lighting.clone();
    p.lighting_format = draft.lighting_format;
    p
}

fn fields_are_default(draft: &Profile) -> bool { &reset_profile_fields(draft) == draft }

fn profile_save_allowed(connected: bool, locked: bool, saving: bool, dirty: bool, lighting_valid: bool) -> bool {
    connected && !locked && !saving && dirty && lighting_valid
}

fn profile_button(ui: &mut Ui, label: &str, kind: Btn, enabled: bool, tip: &str) -> egui::Response {
    let response = ui.add_enabled_ui(enabled, |ui| {
        let response = button_sized(ui, label, kind, 0.0, 30.0);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
        response
    }).inner;
    if enabled { response.on_hover_text(tip) } else { response.on_disabled_hover_text(tip) }
}

fn profile_lighting_editor(ui: &mut Ui, draft: &mut Profile, saved: &Profile, family: Option<Family>, slot: usize) -> bool {
    use ProfileLightingFormat as F;
    let format = saved.lighting_format;
    let format_note = match format {
        F::Unknown => "Format not yet verified · lighting preserved",
        F::Opaque => "Unrecognized format · lighting preserved",
        F::Compact => "Compact color slot · no flash mood support",
        F::CborColor => "Recognized CBOR color slot",
        F::CborMood => "Native mood in flash · exact effect not decoded",
    };
    let known = matches!(format, F::Compact | F::CborColor | F::CborMood);
    let color_supported = can_replace_color(family, format);
    let mood_supported = family.is_some_and(|family| format.supports_native_mood(family));
    let keeping = matches!(&draft.lighting, ProfileLighting::Legacy | ProfileLighting::Preserve);
    ui.label(RichText::new("FLASH LIGHTING").font(inter_semi(10.5)).color(MUTED));
    ui.add(egui::Label::new(RichText::new(format_note).font(inter(10.5)).color(if known { DIM } else { GOLD })).wrap());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
        if profile_button(ui, "Keep saved", if keeping { Btn::Outline(primary()) } else { Btn::Ghost }, true,
            "Preserve the exact stored lighting register while editing the other profile settings.").clicked() {
            draft.lighting = ProfileLighting::Preserve;
            draft.color = saved.color;
            draft.lighting_format = format;
            reset_hex_buffer(ui, slot, draft.color);
        }
        let is_color = matches!(&draft.lighting, ProfileLighting::Color);
        if profile_button(ui, "Solid color", if is_color { Btn::Outline(primary()) } else { Btn::Ghost }, color_supported,
            if color_supported { "Explicitly replace stored lighting with a solid color." } else { "A verified compatible color register is required before replacement." }).clicked() && !is_color {
            if keeping { draft.color = saved.color; }
            draft.color.anim = ANIM_STEADY;
            draft.lighting = ProfileLighting::Color;
            draft.lighting_format = format;
            reset_hex_buffer(ui, slot, draft.color);
        }
        let is_mood = matches!(&draft.lighting, ProfileLighting::Mood { .. });
        if profile_button(ui, "Native mood", if is_mood { Btn::Outline(primary()) } else { Btn::Ghost }, mood_supported,
            if mood_supported { "Choose an effect the existing device-native mood encoder can save to this slot." } else { "Native flash moods require an observed Peak CBOR color or mood slot." }).clicked() && !is_mood {
            if keeping { draft.color = saved.color; }
            draft.color.anim = ANIM_STEADY;
            draft.lighting = ProfileLighting::Mood { kind: LanternKind::Breathing, params: LedParams::default() };
            draft.lighting_format = format;
            reset_hex_buffer(ui, slot, draft.color);
        }
    });
    if matches!(&draft.lighting, ProfileLighting::Legacy | ProfileLighting::Preserve) {
        let note = match format {
            F::CborMood => "Stored native effect will be left intact. Its exact effect and parameters cannot be reconstructed from the readback.",
            F::Unknown | F::Opaque => "Color and mood replacement are unavailable; unrelated profile saves leave the complete lighting value untouched.",
            _ => "The existing lighting will be preserved until you explicitly choose a replacement.",
        };
        ui.add(egui::Label::new(RichText::new(note).font(inter(10.5)).color(MUTED)).wrap());
        if known {
            ui.horizontal(|ui| {
                let color = Color32::from_rgb(saved.color.r, saved.color.g, saved.color.b);
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 7.0, color);
                let label = if format == F::CborMood { "Representative color" } else { "Saved color" };
                ui.label(RichText::new(format!("{label}  {}", hex(color))).font(mono(10.5)).color(MUTED));
            });
        }
        return true;
    }
    let edit_supported = match &draft.lighting {
        ProfileLighting::Color => color_supported,
        ProfileLighting::Mood { .. } => mood_supported,
        _ => false,
    };
    if !edit_supported {
        ui.add(egui::Label::new(RichText::new("The observed slot format changed or is unsupported. Choose Keep saved before saving other edits.").font(inter(10.5)).color(GOLD)).wrap());
    }
    ui.add_enabled_ui(edit_supported, |ui| {
        let is_mood = matches!(&draft.lighting, ProfileLighting::Mood { .. });
        let valid = profile_color_editor(ui, &mut draft.color, slot, is_mood);
        if is_mood {
            profile_mood_editor(ui, draft, saved, family, slot);
        }
        valid
    }).inner
}

fn reset_hex_buffer(ui: &mut Ui, slot: usize, color: Rgb) {
    let cur = [color.r, color.g, color.b];
    let text = format!("#{:02X}{:02X}{:02X}", cur[0], cur[1], cur[2]);
    ui.data_mut(|d| d.insert_temp(egui::Id::new(("profiles_led_hex", slot)), (text, cur)));
}

fn complete_hex(s: &str) -> bool {
    let s = s.trim().strip_prefix('#').unwrap_or(s.trim());
    s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn profile_color_editor(ui: &mut Ui, color: &mut Rgb, slot: usize, is_mood: bool) -> bool {
    let preview = Color32::from_rgb(color.r, color.g, color.b);
    let mut valid = true;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(if is_mood { "BASE COLOR" } else { "SOLID COLOR" }).font(inter_med(10.5)).color(DIM));
        let (pr, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
        let p = ui.painter();
        p.circle_filled(pr.center(), 10.4, alpha(preview, 0.22));
        p.circle_stroke(pr.center(), 10.2, Stroke::new(1.0, alpha(preview, 0.85)));
        p.circle_filled(pr.center(), 7.0, preview);
        let key = egui::Id::new(("profiles_led_hex", slot));
        let cur = [color.r, color.g, color.b];
        let mut st: (String, [u8; 3]) = ui.data(|d| d.get_temp(key)).unwrap_or_else(|| (hex(preview), cur));
        if st.1 != cur { st = (hex(preview), cur); }
        let body = st.0.trim().trim_start_matches('#');
        let bad = !st.0.trim().is_empty() && (body.len() > 6 || body.chars().any(|c| !c.is_ascii_hexdigit()));
        let response = Frame::new().fill(glass_fill()).stroke(Stroke::new(1.0, if bad { RED } else { glass_border() }))
            .corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut st.0).font(mono(11.5)).frame(Frame::NONE).margin(Margin::same(0)).desired_width(66.0).char_limit(7)
                    .text_color(if bad { RED } else { TEXT }).hint_text("#RRGGBB"))
            }).inner.on_hover_text("Type six hex digits, for example #FF8FB0");
        if response.changed() {
            let t = st.0.trim().trim_start_matches('#');
            if t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit()) {
                if let Some(rgb) = Rgb::from_hex(t) {
                    *color = Rgb { anim: ANIM_STEADY, ..rgb };
                    st.1 = [rgb.r, rgb.g, rgb.b];
                }
            }
        }
        valid = complete_hex(&st.0);
        ui.data_mut(|d| d.insert_temp(key, st));
        let (name, _) = nearest_palette(color.r, color.g, color.b);
        ui.label(RichText::new(name).font(inter(10.5)).color(MUTED));
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
        for (i, &(r,g,b)) in PALETTE.iter().enumerate() {
            let c = Color32::from_rgb(r,g,b);
            let selected = (color.r, color.g, color.b) == (r,g,b);
            let response = swatch(ui, c, selected).on_hover_text(format!("{}  {}", PALETTE_NAMES[i], hex(c)));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), PALETTE_NAMES[i]));
            if response.clicked() {
                *color = Rgb { r,g,b,anim:ANIM_STEADY };
                reset_hex_buffer(ui, slot, *color);
                valid = true;
            }
        }
    });
    valid
}

fn mood_param(ui: &mut Ui, label: &str, value: &mut f32, range: RangeInclusive<f32>, percent: bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(inter(11.0)).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let text = if percent { format!("{:.0}%", *value * 100.0) } else { format!("{:.2}×", *value) };
            ui.label(RichText::new(text).font(mono(10.5)).color(TEXT));
            ui.spacing_mut().slider_width = (ui.available_width() - 12.0).max(40.0);
            slider_style(ui, secondary());
            ui.add(egui::Slider::new(value, range).show_value(false));
        });
    });
}

fn profile_mood_editor(ui: &mut Ui, draft: &mut Profile, saved: &Profile, family: Option<Family>, slot: usize) {
    let ProfileLighting::Mood { mut kind, mut params } = draft.lighting.clone() else { return; };
    let mut effective = draft.clone();
    effective.lighting_format = saved.lighting_format;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Effect").font(inter_med(11.0)).color(MUTED));
        egui::ComboBox::from_id_salt(("flash_mood_effect", slot)).selected_text(kind.name()).width(142.0).show_ui(ui, |ui| {
            for choice in LanternKind::ALL {
                // Effects and parameters must compile using the same pure encoder as the device path.
                let supported = family.is_some_and(|family| effective.supports_native_mood(family, choice, &params));
                let response = ui.add_enabled_ui(supported, |ui| ui.selectable_value(&mut kind, choice, choice.name())).inner;
                if !supported { response.on_disabled_hover_text("This effect or its current parameters require desktop playback and cannot be written to this flash slot."); }
            }
        });
    });
    ui.add(egui::Label::new(RichText::new(kind.description()).font(inter(10.5)).color(DIM)).wrap());
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Palette").font(inter_med(11.0)).color(MUTED));
        let palette_name = params.palette.as_deref().and_then(lantern::palette).map(|p| p.name).unwrap_or("Effect default");
        egui::ComboBox::from_id_salt(("flash_mood_palette", slot)).selected_text(palette_name).width(142.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut params.palette, None, "Effect default");
            for p in lantern::PALETTES {
                ui.selectable_value(&mut params.palette, Some(p.id.to_owned()), p.name);
            }
        });
    });
    if let Some(p) = params.palette.as_deref().and_then(lantern::palette) {
        let colors = lantern::palette_hexes(&p);
        // A miniature palette view, not another selection or device operation.
        ui.horizontal_wrapped(|ui| {
            for color in &colors {
                if let Some(rgb) = Rgb::from_hex(color.trim_start_matches('#')) {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(23.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(rect, CornerRadius::same(5), Color32::from_rgb(rgb.r, rgb.g, rgb.b));
                }
            }
        });
    }
    mood_param(ui, "Speed", &mut params.speed, 0.25..=3.0, false);
    mood_param(ui, "Intensity", &mut params.intensity, 0.01..=1.0, true);
    mood_param(ui, "Brightness", &mut params.brightness, 0.2..=1.0, true);
    params = params.normalized();
    let supported = family.is_some_and(|family| effective.supports_native_mood(family, kind, &params));
    if !supported {
        ui.add(egui::Label::new(RichText::new("Not encodable in flash with these parameters. Save remains disabled.").font(inter(10.5)).color(GOLD)).wrap());
    }
    draft.lighting = ProfileLighting::Mood { kind, params: params.clone() };
    ui.label(RichText::new("LOCAL PREVIEW · NOT DEVICE OUTPUT").font(inter_med(9.5)).color(DIM));
    let spec = crate::led_ui::LedPreviewSpec { kind, params, color: draft.color, active: true, lit: true, brightness: 255, family_label: "Local flash preview".into(), remaining_s: None };
    crate::led_ui::paint_led_strip(ui, &spec, 14, 26.0);
    ui.add(egui::Label::new(RichText::new("Only supported native effects are saved. Physical lighting can differ from this preview.").font(inter(10.0)).color(MUTED)).wrap());
}

#[cfg(test)]
mod flash_editor_tests {
    use super::*;
    #[test]
    fn unrelated_edits_preserve_exact_observed_lighting() {
        let mut saved = Profile::default_slot(1);
        saved.lighting_format = ProfileLightingFormat::Opaque;
        let mut draft = saved.clone();
        draft.name = "Edited".into();
        draft.color = Rgb { r: 1, g: 2, b: 3, anim: ANIM_STEADY };
        assert!(profile_dirty(&draft, &saved));
        assert!(valid_lighting(&draft, &saved, Some(Family::Peak)));
        let payload = save_payload(&draft, &saved);
        assert_eq!(payload.lighting, ProfileLighting::Preserve);
        assert_eq!(payload.color, saved.color);
        assert_eq!(payload.lighting_format, ProfileLightingFormat::Opaque);
        assert_eq!(payload.name, "Edited");
        draft.name = saved.name.clone();
        draft.lighting = ProfileLighting::Preserve;
        assert!(!profile_dirty(&draft, &saved));
    }
    #[test]
    fn color_input_requires_exact_hex_digits_before_saving() {
        assert!(complete_hex("#12cDeF"));
        assert!(complete_hex("123456"));
        for bad in ["", "#", "#123", "#1234567", "#GG0000", "##123456"] { assert!(!complete_hex(bad)); }
    }
    #[test]
    fn explicit_lighting_is_gated_by_authoritative_saved_format() {
        let mut saved = Profile::default_slot(0);
        saved.lighting_format = ProfileLightingFormat::Opaque;
        let mut draft = saved.clone();
        draft.lighting = ProfileLighting::Color;
        draft.lighting_format = ProfileLightingFormat::CborColor;
        assert!(!valid_lighting(&draft, &saved, Some(Family::Peak)));
        saved.lighting_format = ProfileLightingFormat::CborMood;
        assert!(valid_lighting(&draft, &saved, Some(Family::Peak)));
        assert!(!valid_lighting(&draft, &saved, Some(Family::Proxy)));
        draft.lighting = ProfileLighting::Mood { kind: LanternKind::Breathing, params: LedParams::default() };
        assert!(valid_lighting(&draft, &saved, Some(Family::Peak)));
        assert!(!valid_lighting(&draft, &saved, Some(Family::Proxy)));
        draft.lighting = ProfileLighting::Mood { kind: LanternKind::Glitter, params: LedParams::default() };
        assert!(!valid_lighting(&draft, &saved, Some(Family::Peak)));
    }
    #[test]
    fn reset_does_not_clear_explicit_mood_draft_and_save_is_locked_in_active_session() {
        let mut draft = Profile::default_slot(2);
        draft.name = "Edited".into();
        draft.lighting = ProfileLighting::Mood { kind: LanternKind::Aurora, params: LedParams::default() };
        draft.lighting_format = ProfileLightingFormat::CborMood;
        let reset = reset_profile_fields(&draft);
        assert!(fields_are_default(&reset));
        assert_eq!(reset.lighting, draft.lighting);
        assert_eq!(reset.color, draft.color);
        assert_eq!(reset.lighting_format, draft.lighting_format);
        assert!(!profile_save_allowed(true, true, false, true, true));
        assert!(!profile_save_allowed(true, false, true, true, true));
        assert!(!profile_save_allowed(true, false, false, true, false));
        assert!(!profile_save_allowed(false, false, false, true, true));
        assert!(profile_save_allowed(true, false, false, true, true));
    }
}

/// Closest palette entry (squared RGB distance) for an arbitrary LED colour.
fn nearest_palette(r: u8, g: u8, b: u8) -> (&'static str, (u8, u8, u8)) {
    let mut best = 0usize;
    let mut best_d = i32::MAX;
    for (i, &(pr, pg, pb)) in PALETTE.iter().enumerate() {
        let dr = pr as i32 - r as i32;
        let dg = pg as i32 - g as i32;
        let db = pb as i32 - b as i32;
        let d = dr * dr + dg * dg + db * db;
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    (PALETTE_NAMES[best], PALETTE[best])
}

fn slider_widget(ui: &mut Ui, value: &mut f64, range: RangeInclusive<f64>, col: Color32, width: f32) {
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = width.max(40.0);
        slider_style(ui, col);
        let r = ui.add(egui::Slider::new(value, range).show_value(false));
        if r.changed() {
            *value = (*value * 10.0).round() / 10.0;
        }
    });
}

fn value_chip(ui: &mut Ui, text: &str, col: Color32, w: f32, h: f32) {
    let col = if ui.is_enabled() { col } else { TEXT };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(8), alpha(col, 0.075));
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, alpha(col, 0.15)), StrokeKind::Inside);
    let g = p.layout_no_wrap(text.to_string(), mono_bold(12.0), col);
    p.galley(rect.center() - g.size() / 2.0, g, col);
}

fn form_slider(ui: &mut Ui, label: &str, value: &mut f64, range: RangeInclusive<f64>, text: String, col: Color32) {
    let row_w = ui.available_width();
    let enabled = ui.is_enabled();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (lr, _) = ui.allocate_exact_size(Vec2::new(LABEL_W, 28.0), Sense::hover());
        let lc = if enabled { MUTED } else { TEXT };
        ui.painter().text(egui::pos2(lr.left(), lr.center().y), Align2::LEFT_CENTER, label, inter(12.5), lc);
        let sw = (row_w - LABEL_W - CHIP_W - 16.0).max(60.0);
        slider_widget(ui, value, range, col, sw);
        value_chip(ui, &text, col, CHIP_W, 24.0);
    });
}

fn compact_slider(ui: &mut Ui, label: &str, value: &mut f64, range: RangeInclusive<f64>, text: &str, col: Color32) {
    let row_w = ui.available_width();
    let enabled = ui.is_enabled();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (lr, _) = ui.allocate_exact_size(Vec2::new(BOOST_LABEL_W, 26.0), Sense::hover());
        let lc = if enabled { MUTED } else { TEXT };
        ui.painter().text(egui::pos2(lr.left(), lr.center().y), Align2::LEFT_CENTER, label, inter(11.5), lc);
        let sw = (row_w - BOOST_LABEL_W - BOOST_CHIP_W - 12.0).max(40.0);
        slider_widget(ui, value, range, col, sw);
        value_chip(ui, text, col, BOOST_CHIP_W, 22.0);
    });
}

pub fn swatch(ui: &mut Ui, col: Color32, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let enabled = ui.is_enabled();
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let a = if enabled { 1.0 } else { 0.8 };
    let p = ui.painter();
    let c = rect.center();
    focus_ring(p, &resp, 11);
    if selected {
        p.circle_filled(c, 10.2, alpha(col, 0.18 * a));
        p.circle_stroke(c, 9.8, Stroke::new(1.7, alpha(Color32::WHITE, a)));
    } else if enabled && resp.hovered() {
        p.circle_stroke(c, 9.8, Stroke::new(1.2, alpha(Color32::WHITE, 0.38)));
    }
    p.circle_filled(c, 6.8, alpha(col, a));
    if selected && enabled {
        p.circle_filled(c + Vec2::new(2.2, -2.4), 1.5, alpha(Color32::WHITE, 0.55));
    }
    resp
}
