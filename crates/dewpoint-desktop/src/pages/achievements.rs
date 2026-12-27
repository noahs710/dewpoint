use crate::app::{glyph_for, short, AchFilter, DabApp};
use crate::theme::*;
use crate::widgets::*;
use dewpoint_core::achievements::{AchievementView, Category};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, Layout, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, Vec2};


impl DabApp {
    pub(crate) fn page_achievements(&mut self, ui: &mut Ui) {
        let snap = self.snap.clone();
        ScrollArea::vertical().id_salt("page_achievements").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
            // Level hero
            show_glass(ui, glass(20), |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let lvl = snap.level;
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(132.0), Sense::hover());
                    paint_level_ring(ui.painter(), rect, lvl.level, lvl.xp_into_level, lvl.xp_needed);
                    ui.add_space(10.0);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        ui.label(RichText::new(format!("Level {} · {}", lvl.level, lvl.title)).font(inter_semi(23.0)).color(TEXT));
                        ui.label(RichText::new(format!("{} XP total · {} more to reach level {}", lvl.xp_total, (lvl.xp_needed.saturating_sub(lvl.xp_into_level)), lvl.level + 1)).font(inter(12.5)).color(MUTED));
                        let frac = (lvl.xp_into_level as f32 / lvl.xp_needed.max(1) as f32).clamp(0.0, 1.0);
                        progress_bar(ui, frac, primary(), 6.0);
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            for (l, v, tint) in [
                                ("Sessions", format!("{}", snap.stats.total_sessions), primary()),
                                ("Best score", if snap.stats.best_grade.is_empty() { "-".to_string() } else { format!("{:.1} ({})", snap.stats.best_score, snap.stats.best_grade) }, GOLD),
                                ("Day streak", format!("{}", snap.stats.streak_days), PINK),
                                ("Active days", format!("{}", snap.stats.active_days), secondary()),
                                ("Achievements", format!("{}/{}", snap.stats.unlocked_count, snap.stats.total_achievements), iris()),
                            ] {
                                stat_capsule(ui, l, &v, tint);
                            }
                        });
                    });
                });
            });

            // Filter chips
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                let total = snap.achievements.len();
                let unlocked = snap.achievements.iter().filter(|a| a.unlocked).count();
                let cats: [(AchFilter, &str); 6] = [
                    (AchFilter::All, "All"),
                    (AchFilter::Category(Category::Sessions), "Sessions"),
                    (AchFilter::Category(Category::Skill), "Skill"),
                    (AchFilter::Category(Category::Curves), "Curves"),
                    (AchFilter::Category(Category::Lighting), "Lighting"),
                    (AchFilter::Category(Category::Collector), "Collector"),
                ];
                for (f, label) in cats {
                    let count = match f {
                        AchFilter::All => total,
                        AchFilter::Category(c) => snap.achievements.iter().filter(|a| a.category == c).count(),
                    };
                    if chip(ui, &format!("{label}  {count}"), self.ach_filter == f, primary()).clicked() {
                        self.ach_filter = f;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("{unlocked} of {total} unlocked · {}%", (unlocked * 100 / total.max(1)))).font(inter(12.0)).color(MUTED));
                });
            });

            let list: Vec<AchievementView> = snap
                .achievements
                .iter()
                .filter(|a| match self.ach_filter {
                    AchFilter::All => true,
                    AchFilter::Category(c) => a.category == c,
                })
                .cloned()
                .collect();
            let total_w = ui.available_width();
            let gap = 12.0;
            let cw = ((total_w - gap * 2.0) / 3.0).floor();
            let ch = 164.0;
            let mut groups: Vec<(Option<&str>, Vec<&AchievementView>)> = Vec::new();
            if self.ach_filter == AchFilter::All {
                for cat in [Category::Sessions, Category::Skill, Category::Curves, Category::Lighting, Category::Collector] {
                    let items: Vec<&AchievementView> = list.iter().filter(|a| a.category == cat).collect();
                    if !items.is_empty() {
                        groups.push((Some(cat.label()), items));
                    }
                }
            } else {
                groups.push((None, list.iter().collect()));
            }
            for (header, items) in groups {
                if let Some(h) = header {
                    ui.add_space(4.0);
                    let done = items.iter().filter(|a| a.unlocked).count();
                    section_label(ui, &format!("{h} · {done}/{}", items.len()));
                    ui.add_space(2.0);
                }
                for chunk in items.chunks(3) {
                    let (row_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, ch), Sense::hover());
                    for (i, a) in chunk.iter().enumerate() {
                        let rect = Rect::from_min_size(row_rect.min + Vec2::new(i as f32 * (cw + gap), 0.0), Vec2::new(cw, ch));
                        let resp = ui.interact(rect, ui.scope_id().with(("ach", a.id.as_str())), Sense::hover());
                        paint_achievement_card(ui.painter(), rect, a, resp.hovered());
                    }
                }
            }
        });
    }
}

fn paint_level_ring(p: &egui::Painter, rect: Rect, level: u32, into: u32, needed: u32) {
    let c = rect.center();
    let r = 46.0;
    let frac = (into as f32 / needed.max(1) as f32).clamp(0.0, 1.0);
    radial_glow(p, c, 74.0, secondary(), 0.13);
    p.circle_filled(c, 36.0, field_fill());
    p.circle_stroke(c, r, Stroke::new(8.0, glass_fill_hi()));
    if frac > 0.0 {
        let n = (96.0 * frac).ceil() as usize;
        let point = |i: usize| {
            let t = frac * i as f32 / n as f32;
            c + Vec2::angled(t * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2) * r
        };
        let tip = point(n);
        p.line((0..=n).map(point).collect(), Stroke::new(8.0, primary()));
        p.circle_filled(point(0), 4.0, primary());
        radial_glow(p, tip, 16.0, primary(), 0.32);
        p.circle_filled(tip, 5.0, primary());
        p.circle_filled(tip, 2.0, INK);
    }
    p.text(c + Vec2::new(0.0, -10.0), Align2::CENTER_CENTER, "LEVEL", inter_semi(10.5), MUTED);
    p.text(c + Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, format!("{level}"), mono_bold(30.0), TEXT);
}

fn stat_capsule(ui: &mut Ui, label: &str, value: &str, tint: Color32) {
    let lf = inter(11.5);
    let vf = mono_bold(12.0);
    let (lw, vw) = {
        let p = ui.painter();
        let lg = p.layout_no_wrap(label.to_string(), lf.clone(), MUTED);
        let vg = p.layout_no_wrap(value.to_string(), vf.clone(), TEXT);
        (lg.size().x, vg.size().x)
    };
    let w = 12.0 + 5.0 + 6.0 + lw + 7.0 + vw + 12.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(14), Color32::from_rgba_unmultiplied(255, 255, 255, 12));
    p.rect_stroke(rect, CornerRadius::same(14), Stroke::new(1.0, glass_border_soft()), StrokeKind::Inside);
    let cy = rect.center().y;
    let dot_x = rect.left() + 12.0 + 2.5;
    p.circle_filled(egui::pos2(dot_x, cy), 2.5, tint);
    let lg = p.layout_no_wrap(label.to_string(), lf, MUTED);
    let lx = dot_x + 2.5 + 6.0;
    let lh = lg.size().y;
    p.galley(egui::pos2(lx, cy - lh / 2.0), lg, MUTED);
    let vg = p.layout_no_wrap(value.to_string(), vf, TEXT);
    let vh = vg.size().y;
    p.galley(egui::pos2(lx + lw + 7.0, cy - vh / 2.0), vg, TEXT);
}

fn paint_achievement_card(p: &egui::Painter, rect: Rect, a: &AchievementView, hovered: bool) {
    let cw = rect.width();
    let tcol = tier_color(a.tier);
    let radius = CornerRadius::same(20);
    let white = |a: u8| Color32::from_rgba_unmultiplied(255, 255, 255, a);
    if a.unlocked {
        p.rect_filled(rect, radius, white(if hovered { 22 } else { 16 }));
        p.rect_filled(rect, radius, alpha(tcol, if hovered { 0.11 } else { 0.065 }));
        let clip = Rect::from_min_max(rect.min + Vec2::splat(1.0), rect.max - Vec2::splat(1.0));
        radial_glow(&p.with_clip_rect(clip), rect.right_top() + Vec2::new(-22.0, 16.0), 84.0, tcol, if hovered { 0.16 } else { 0.08 });
    } else {
        p.rect_filled(rect, radius, white(if hovered { 15 } else { 9 }));
    }
    sheen(p, rect.shrink(1.0), 19, if a.unlocked { 0.055 } else { 0.032 });
    let stroke_col = if a.unlocked {
        alpha(tcol, if hovered { 0.62 } else { 0.40 })
    } else if hovered {
        white(44)
    } else {
        white(26)
    };
    p.rect_stroke(rect, radius, Stroke::new(1.0, stroke_col), StrokeKind::Inside);

    // Icon squircle
    let ir = Rect::from_min_size(rect.left_top() + Vec2::new(16.0, 16.0), Vec2::splat(44.0));
    let irr = CornerRadius::same(14);
    if a.unlocked {
        p.rect_filled(ir, irr, white(16));
        p.rect_filled(ir, irr, alpha(tcol, if hovered { 0.24 } else { 0.20 }));
        p.rect_stroke(ir, irr, Stroke::new(1.0, alpha(tcol, 0.38)), StrokeKind::Inside);
    } else {
        p.rect_filled(ir, irr, white(9));
        p.rect_filled(ir, irr, alpha(tcol, 0.07));
        p.rect_stroke(ir, irr, Stroke::new(1.0, white(20)), StrokeKind::Inside);
    }
    let icon_col = if a.unlocked { mix(tcol, Color32::WHITE, 0.14) } else { alpha(tcol, 0.55) };
    p.text(ir.center(), Align2::CENTER_CENTER, glyph_for(&a.icon), icon_fill(21.0), icon_col);

    // Tier micro-label + name
    p.text(rect.left_top() + Vec2::new(72.0, 28.0), Align2::LEFT_CENTER, a.tier.label().to_uppercase(), inter_semi(10.5), if a.unlocked { tcol } else { DIM });
    let avail = cw - 72.0 - if a.unlocked { 38.0 } else { 16.0 };
    let name_max = (avail / 8.0).max(8.0) as usize;
    let name_col = if a.unlocked { TEXT } else { mix(TEXT, MUTED, 0.40) };
    p.text(rect.left_top() + Vec2::new(72.0, 48.0), Align2::LEFT_CENTER, short(&a.name, name_max), inter_semi(14.5), name_col);
    if a.unlocked {
        p.text(rect.right_top() + Vec2::new(-16.0, 28.0), Align2::RIGHT_CENTER, egui_phosphor::fill::CHECK_CIRCLE, icon_fill(21.0), green_or(tcol));
    }

    // Wrapped description, clipped to two lines
    let dcol = if a.unlocked { MUTED } else { mix(DIM, MUTED, 0.18) };
    let galley = p.layout(a.description.clone(), inter(12.0), dcol, (cw - 32.0).max(60.0));
    let clip = Rect::from_min_max(rect.left_top() + Vec2::new(14.0, 70.0), rect.left_top() + Vec2::new(cw - 12.0, 70.0 + 36.0));
    p.with_clip_rect(clip).galley(rect.left_top() + Vec2::new(16.0, 72.0), galley, dcol);

    // Footer: progress bar + caption
    let bar = Rect::from_min_max(egui::pos2(rect.left() + 16.0, rect.bottom() - 40.0), egui::pos2(rect.right() - 16.0, rect.bottom() - 34.0));
    p.rect_filled(bar, CornerRadius::same(3), white(26));
    let frac = if a.unlocked { 1.0 } else { (a.progress / a.goal.max(1.0)).clamp(0.0, 1.0) as f32 };
    if frac > 0.0 {
        let fill_r = Rect::from_min_size(bar.min, Vec2::new((bar.width() * frac).max(6.0).min(bar.width()), bar.height()));
        p.rect_filled(fill_r, CornerRadius::same(3), if a.unlocked { tcol } else { alpha(secondary(), 0.78) });
    }
    let cap_y = rect.bottom() - 17.0;
    if a.unlocked {
        let foot = match &a.unlocked_at {
            Some(ts) if ts.len() > 10 => format!("{}  Unlocked {}", egui_phosphor::fill::CHECK_CIRCLE, short_time(ts)),
            _ => format!("{}  Unlocked", egui_phosphor::fill::CHECK_CIRCLE),
        };
        p.text(egui::pos2(rect.left() + 16.0, cap_y), Align2::LEFT_CENTER, &foot, inter(11.0), mix(tcol, Color32::WHITE, 0.34));
        p.text(egui::pos2(rect.right() - 16.0, cap_y), Align2::RIGHT_CENTER, "100%", mono(11.0), alpha(TEXT, 0.72));
    } else {
        p.text(egui::pos2(rect.left() + 16.0, cap_y), Align2::LEFT_CENTER, goal_caption(a), inter(11.0), MUTED);
        let pct = (a.progress.clamp(0.0, a.goal.max(0.0)) / a.goal.max(1.0) * 100.0).clamp(0.0, 100.0);
        p.text(egui::pos2(rect.right() - 16.0, cap_y), Align2::RIGHT_CENTER, format!("{pct:.0}%"), mono(11.0), TEXT);
    }
}

fn green_or(tcol: Color32) -> Color32 {
    if tcol == GOLD || tcol == BRONZE {
        tcol
    } else {
        GREEN
    }
}

/// Progress caption with the goal's unit: seconds as m:ss, minutes as 34m / 1h 00m, XP labelled.
fn goal_caption(a: &AchievementView) -> String {
    let goal = a.goal.max(0.0);
    let prog = a.progress.clamp(0.0, goal);
    match a.id.as_str() {
        "marathon" => format!("{} / {}", fmt_clock(prog), fmt_clock(goal)),
        "hour_of_vapor" | "lantern_hour" => format!("{} / {}", fmt_minutes(prog), fmt_minutes(goal)),
        "alchemist" => format!("{} / {} XP", fmt_progress(prog), fmt_progress(goal)),
        _ => format!("{} / {}", fmt_progress(prog), fmt_progress(goal)),
    }
}

fn fmt_clock(secs: f64) -> String {
    let s = secs.max(0.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn fmt_minutes(mins: f64) -> String {
    let total = mins.max(0.0).floor() as u64;
    if total >= 60 {
        format!("{}h {:02}m", total / 60, total % 60)
    } else {
        format!("{total}m")
    }
}

fn fmt_progress(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{:.0}", v)
    } else {
        format!("{:.1}", v)
    }
}
