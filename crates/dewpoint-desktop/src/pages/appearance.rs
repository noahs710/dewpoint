use crate::app::DabApp;
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::engine::{Op, SettingsPatch};
use eframe::egui::{self, Align2, Color32, CornerRadius, CursorIcon, Rect, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, Vec2};

impl DabApp {
    pub(crate) fn page_appearance(&mut self, ui: &mut Ui) {
        let settings = self.snap.settings.clone();
        let mut patch = SettingsPatch::default();
        let current = theme_index(&settings.theme);
        ScrollArea::vertical().id_salt("appearance_catalogue").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(12.0);
            show_glass(ui, glass(18), |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    icon_tile(ui, egui_phosphor::regular::PALETTE, alpha(primary(), 0.18), primary(), 44.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Your glass, your atmosphere").font(inter_semi(20.0)).color(TEXT));
                        ui.label(RichText::new("Choose a crafted palette for the entire app and floating HUD.").font(inter(12.0)).color(MUTED));
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    pill(ui, "16 THEMES", mix(primary(), Color32::WHITE, 0.25), alpha(primary(), 0.12));
                    pill(ui, &format!("ACTIVE  •  {}", THEMES[current].name), secondary(), alpha(secondary(), 0.12));
                    if button_sized(ui, "Reset to Aurora", Btn::Ghost, 0.0, 30.0).clicked() {
                        patch.theme = Some("aurora".to_owned());
                    }
                });
            });
            ui.label(RichText::new("THEME CATALOGUE").font(inter_semi(12.0)).color(MUTED));
            ui.label(RichText::new("Select any card to apply it. Each miniature is a colour preview, not live telemetry.").font(inter(12.0)).color(DIM));
            let width = ui.available_width();
            let gap = 10.0;
            let columns = catalogue_columns(width, gap);
            let card_w = ((width - gap * (columns - 1) as f32) / columns as f32).max(1.0).floor();
            for row in THEMES.chunks(columns) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for theme in row {
                        let selected = theme.id == THEMES[current].id;
                        if theme_tile(ui, theme, card_w, selected).clicked() && !selected {
                            patch.theme = Some(theme.id.to_owned());
                        }
                    }
                });
            }
            show_glass(ui, glass(18), |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("GLASS & TRANSPARENCY").font(inter_semi(12.0)).color(MUTED));
                if let Some(v) = super::settings::opacity_slider(ui, egui_phosphor::regular::MONITOR, "Window opacity", "Fade the main glass window over the desktop.", settings.window_opacity, primary()) {
                    patch.window_opacity = Some(v);
                }
                ui.add_space(4.0);
                divider(ui);
                ui.add_space(4.0);
                if let Some(v) = super::settings::opacity_slider(ui, egui_phosphor::regular::ARROWS_OUT, "HUD opacity", "Control the floating HUD glass independently.", settings.hud_opacity, secondary()) {
                    patch.hud_opacity = Some(v);
                }
            });
        });
        if patch.theme.is_some() || patch.window_opacity.is_some() || patch.hud_opacity.is_some() {
            self.cmd(Op::UpdateSettings(Box::new(patch)));
        }
    }
}

fn catalogue_columns(width: f32, gap: f32) -> usize {
    // Keep theme names and preview controls legible at reduced window sizes.
    (((width + gap) / (210.0 + gap)).floor() as usize).clamp(1, 4)
}

fn theme_tile(ui: &mut Ui, theme: &ThemePalette, width: f32, selected: bool) -> egui::Response {
    ui.push_id(theme.id, |ui| {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 158.0), Sense::click());
        let response = response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("{} — {}", theme.name, theme.detail));
        let p = ui.painter();
        let fill = if selected { mix(glass_fill_hi(), alpha(theme.primary, 0.15), 0.40) }
                   else if response.hovered() { glass_fill_hi() } else { glass_fill() };
        p.rect_filled(rect, CornerRadius::same(18), fill);
        let rim = if selected { alpha(theme.primary, 0.88) }
                  else if response.hovered() { alpha(theme.secondary, 0.48) } else { glass_border() };
        p.rect_stroke(rect.shrink(0.5), CornerRadius::same(18), Stroke::new(if selected { 1.8 } else { 1.0 }, rim), StrokeKind::Inside);
        sheen(p, rect.shrink(1.0), 17, 0.07);
        focus_ring(p, &response, 18);

        let preview = Rect::from_min_max(rect.min + Vec2::new(10.0, 10.0), egui::pos2(rect.right() - 10.0, rect.top() + 102.0));
        preview_paint(p, preview, theme);
        let title_max = (rect.width() - 20.0).max(1.0);
        let title = p.layout(theme.name.to_owned(), inter_semi(13.5), TEXT, title_max);
        p.galley(egui::pos2(rect.left() + 12.0, rect.top() + 109.0), title, TEXT);
        let subtitle = p.layout(theme.detail.to_owned(), inter(10.8), MUTED, title_max);
        p.galley(egui::pos2(rect.left() + 12.0, rect.top() + 130.0), subtitle, MUTED);
        if selected {
            let center = preview.right_top() + Vec2::new(-13.0, 13.0);
            p.circle_filled(center, 9.0, theme.primary);
            p.text(center, Align2::CENTER_CENTER, egui_phosphor::regular::CHECK, icon(12.0), INK);
        }
        response
    }).inner
}

fn preview_paint(p: &egui::Painter, rect: Rect, theme: &ThemePalette) {
    let p = p.with_clip_rect(rect);
    p.rect_filled(rect, CornerRadius::same(12), theme.base);
    // Render a smooth four-corner field in the preview without changing the active palette.
    let inner = rect.shrink(3.0);
    let mut bg = egui::Mesh::default();
    let colors = [mix(theme.base, theme.blooms[0], 0.36), mix(theme.base, theme.blooms[2], 0.25), mix(theme.bottom, theme.blooms[1], 0.26), theme.bottom];
    for (pos, color) in [inner.left_top(), inner.right_top(), inner.right_bottom(), inner.left_bottom()].into_iter().zip(colors) {
        bg.colored_vertex(pos, color);
    }
    bg.add_triangle(0, 1, 2);
    bg.add_triangle(0, 2, 3);
    p.add(Shape::mesh(bg));
    let gauge = rect.center() + Vec2::new(-rect.width() * 0.18, 2.0);
    let radius = (rect.height() * 0.34).min(rect.width() * 0.19).max(5.0);
    p.circle_filled(gauge, radius + 5.0, alpha(theme.tint, 0.09));
    let arc = |fraction: f32| -> Vec<egui::Pos2> {
        (0..=32).map(|i| {
            let a = std::f32::consts::PI * (0.75 + 1.5 * fraction * i as f32 / 32.0);
            gauge + Vec2::new(a.cos(), a.sin()) * radius
        }).collect()
    };
    p.add(Shape::line(arc(1.0), Stroke::new(4.0, alpha(theme.tint, 0.19))));
    p.add(Shape::line(arc(0.73), Stroke::new(4.0, theme.primary)));
    p.text(gauge, Align2::CENTER_CENTER, "—°", mono_bold(16.0), TEXT);
    let x = rect.center().x + rect.width() * 0.08;
    let width = (rect.right() - x - 10.0).max(4.0);
    for (i, (color, fraction)) in [(theme.primary, 0.88), (theme.secondary, 0.72), (theme.iris, 0.52)].into_iter().enumerate() {
        let min = egui::pos2(x, rect.top() + 28.0 + i as f32 * 13.0);
        let track = Rect::from_min_size(min, Vec2::new(width, 6.0));
        p.rect_filled(track, CornerRadius::same(3), alpha(theme.tint, 0.14));
        p.rect_filled(Rect::from_min_size(min, Vec2::new(width * fraction, 6.0)), CornerRadius::same(3), color);
    }
    p.rect_stroke(rect.shrink(0.5), CornerRadius::same(12), Stroke::new(1.0, alpha(theme.tint, 0.24)), StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn responsive_catalogue_never_creates_zero_or_too_many_columns() {
        assert_eq!(catalogue_columns(0.0, 10.0), 1);
        assert_eq!(catalogue_columns(429.0, 10.0), 1);
        assert_eq!(catalogue_columns(430.0, 10.0), 2);
        assert_eq!(catalogue_columns(650.0, 10.0), 3);
        assert_eq!(catalogue_columns(2000.0, 10.0), 4);
    }
}
