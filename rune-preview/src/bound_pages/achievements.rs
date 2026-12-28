// Native Rune projection of a single read-only achievement snapshot.
use crate::bound_pages::PageFeedback;
use crate::palette::Palette;
use crate::read_views::{ACH_CATEGORIES, AchievementCard, AchievementFilter, AchievementsView};
use crate::{DIM, MUTED, TEXT, c, ca, label, mono, panel, pill};
use dewpoint_core::achievements::Tier;
use rune::{El, ScrollSpec, Shape, col, el, row};
fn tier_color(t: Tier) -> u32 {
    match t {
        Tier::Bronze => 0xe6a074,
        Tier::Silver => 0xcbd3e8,
        Tier::Gold => 0xffd36e,
        Tier::Platinum => 0xc9bfff,
    }
}
fn stat(name: &str, val: impl Into<String>, accent: u32) -> El {
    row()
        .h(28.0)
        .gap(6.0)
        .px(12.0)
        .center_y()
        .radius(14.0)
        .fill(ca(0xffffff, 12.0 / 255.0))
        .border(1.0, ca(0xffffff, 0.10))
        .child(el().size(5.0, 5.0).radius(2.5).fill(c(accent)))
        .child(label(name, 11.5, 400.0, MUTED))
        .child(mono(val, 12.0, TEXT))
}
fn track(frac: Option<f64>, accent: u32) -> El {
    let t = frac.unwrap_or(0.0).clamp(0., 1.) as f32;
    let mut bar = row()
        .w_full()
        .h(6.0)
        .radius(3.0)
        .fill(ca(0xffffff, 26.0 / 255.0));
    if t > 0.0 {
        bar = bar.child(el().grow(t).h_full().radius(3.0).fill(c(accent)));
    }
    if t < 1.0 {
        bar = bar.child(el().grow(1.0 - t));
    }
    bar
}
fn progress_ring(p: Palette, frac: Option<f64>) -> Shape {
    let center = 66.0;
    let r = 46.0;
    let arc = |t: f32| {
        let n = (96.0 * t).ceil().max(1.0) as usize;
        (0..=n)
            .map(|i| {
                let a =
                    std::f32::consts::TAU * t * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
                [center + r * a.cos(), center + r * a.sin()]
            })
            .collect::<Vec<_>>()
    };
    let mut sh = Shape::new().stroke(arc(1.0), 8.0, ca(p.tint, 0.15));
    let t = frac.unwrap_or(0.).clamp(0., 1.) as f32;
    if t > 0.0 {
        sh = sh.stroke(arc(t), 8.0, c(p.primary));
    }
    sh.view_box(132.0, 132.0)
}
fn chip(name: impl Into<String>, selected: bool, p: Palette, filter: AchievementFilter) -> El {
    let name = name.into();
    let key = match filter {
        AchievementFilter::All => "achievement-filter-all".to_owned(),
        AchievementFilter::Category(cat) => {
            format!("achievement-filter-{}", cat.label().to_ascii_lowercase())
        }
    };
    el().key(key)
        .role("button")
        .label(name.clone())
        .checked(selected)
        .focusable(true)
        .with_feedback(p.primary, true)
        .on_press(move |state: &mut crate::State| state.achievement_filter = filter)
        .h(30.0)
        .px(14.0)
        .radius(15.0)
        .center()
        .fill(ca(
            if selected { p.primary } else { 0xffffff },
            if selected { 0.13 } else { 0.05 },
        ))
        .border(
            1.0,
            ca(
                if selected { p.primary } else { 0xffffff },
                if selected { 0.52 } else { 0.10 },
            ),
        )
        .child(label(
            name,
            12.5,
            500.0,
            if selected { p.primary } else { MUTED },
        ))
}
fn glyph(name: &str) -> &'static str {
    match name {
        "FLAME" => "\u{E624}",
        "FIRE" => "\u{E242}",
        "TROPHY" => "\u{E67E}",
        "CROWN" => "\u{E614}",
        "TIMER" => "\u{E492}",
        "CLOCK" => "\u{E19A}",
        "LIGHTNING" => "\u{E2DE}",
        "MOON" => "\u{E330}",
        "SUN" => "\u{E472}",
        "CALENDAR" => "\u{E108}",
        "MEDAL" => "\u{E320}",
        "STAR" => "\u{E46A}",
        "SPARKLE" => "\u{E6A2}",
        "SEAL_CHECK" => "\u{E606}",
        "WAVE_SINE" => "\u{EA9A}",
        "LEAF" => "\u{E2DA}",
        "CLOUD" => "\u{E1AA}",
        "GAUGE" => "\u{E628}",
        "THERMOMETER_HOT" => "\u{E5CA}",
        "FLASK" => "\u{E79E}",
        "CHART_LINE" => "\u{E154}",
        "SLIDERS" => "\u{E432}",
        "MAGIC_WAND" => "\u{E6B6}",
        "PENCIL_SIMPLE" => "\u{E3B4}",
        "STACK" => "\u{E466}",
        "SHARE_NETWORK" => "\u{E408}",
        "DOWNLOAD_SIMPLE" => "\u{E20C}",
        "WRENCH" => "\u{E5D4}",
        "LIGHTBULB" => "\u{E2DC}",
        "LAMP" => "\u{E638}",
        "PLUGS_CONNECTED" => "\u{EB5A}",
        _ => "\u{E46A}",
    }
}
fn card(d: &AchievementCard<'_>, p: Palette, carta: bool) -> El {
    let a = d.achievement;
    let t = tier_color(a.tier);
    let unlocked = a.unlocked;
    let pct = d
        .fraction
        .map(|v| format!("{:.0}%", v * 100.))
        .unwrap_or_else(|| "—".into());
    let mut head = row()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .center_y()
        .child(
            el().size(44.0, 44.0)
                .radius(14.0)
                .fill(ca(t, if unlocked { 0.20 } else { 0.07 }))
                .center()
                .child(crate::icon(glyph(&a.icon), 21.0, t, true)),
        )
        .child(
            col()
                .gap(3.0)
                .grow(1.0)
                .min_w(0.0)
                .child(label(
                    a.tier.label().to_uppercase(),
                    10.5,
                    600.0,
                    if unlocked { t } else { DIM },
                ))
                .child(
                    label(&a.name, 14.5, 600.0, TEXT)
                        .w_full()
                        .min_w(0.0)
                        .wrap_anywhere(),
                ),
        );
    if unlocked {
        head = head.child(label("✓", 21.0, 600.0, t));
    }
    col()
        .key(format!("achievement-{}", a.id))
        .grow(1.0)
        .min_w(0.0)
        .min_h(164.0)
        .radius(20.0)
        .padding(16.0)
        .gap(8.0)
        .fill(ca(
            if unlocked { t } else { 0xffffff },
            if unlocked { 0.065 } else { 0.04 },
        ))
        .border(
            1.0,
            ca(
                if unlocked { t } else { 0xffffff },
                if unlocked { 0.40 } else { 26.0 / 255.0 },
            ),
        )
        .child(head)
        .child(
            label(if carta && a.id == "dual_wielder" { "CARTA monitoring does not count toward this badge." } else { a.description.as_str() }, 12.0, 400.0, MUTED)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .child(el().grow(1.0))
        .child(track(d.fraction, if unlocked { t } else { p.secondary }))
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .center_y()
                .child(label(
                    &d.progress_label,
                    11.0,
                    400.0,
                    if unlocked { t } else { MUTED },
                ).min_w(0.0).shrink().wrap_anywhere())
                .child(el().grow(1.0))
                .child(mono(pct, 11.0, TEXT)),
        )
}
pub fn view(p: Palette, model: &AchievementsView<'_>, width: f32) -> El {
    let n = model.total;
    let lvl = model.level;
    let s = model.stats;
    let mut cats = row()
        .gap(8.0)
        .w_full()
        .min_w(0.0)
        .center_y()
        .flex_wrap()
        .child(chip(
        format!("All  {n}"),
        model.filter == AchievementFilter::All,
        p,
        AchievementFilter::All,
    ));
    for (idx, cat) in ACH_CATEGORIES.into_iter().enumerate() {
        cats = cats.child(chip(
            format!("{}  {}", cat.label(), model.category_counts[idx]),
            model.filter == AchievementFilter::Category(cat),
            p,
            AchievementFilter::Category(cat),
        ));
    }
    let summary = label(
        format!(
            "{} of {n} unlocked • {}",
            model.unlocked,
            model
                .percentages
                .map(|x| format!("{x}%"))
                .unwrap_or_else(|| "—".into())
        ),
        12.0,
        400.0,
        MUTED,
    )
    .w_full()
    .min_w(0.0)
    .wrap_anywhere();
    let best = if s.best_grade.is_empty() || !s.best_score.is_finite() {
        "—".into()
    } else {
        format!("{:.1} ({})", s.best_score, s.best_grade)
    };
    let level_text = if lvl.level >= 99 {
        format!("{} XP total • Maximum level", lvl.xp_total)
    } else {
        format!(
            "{} XP total • {} more to reach level {}",
            lvl.xp_total,
            model.xp_until_next,
            lvl.level + 1
        )
    };
    let mut page = col()
        .key("achievements-page")
        .grow(1.0)
        .w_full()
        .gap(12.0)
        .scroll(ScrollSpec::default())
        .py(4.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(pill("Read-only achievements", p.secondary))
                .child(el().grow(1.0))
                .child(mono("Snapshot", 11.0, DIM)),
        )
        .child(
            panel(p).w_full().radius(24.0).padding(20.0).child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(10.0)
                    .center_y()
                    .child(
                        el().size(132.0, 132.0)
                            .center()
                            .child(
                                el().absolute(0.0, 0.0)
                                    .size(132.0, 132.0)
                                    .shape(progress_ring(p, model.level_fraction)),
                            )
                            .child(
                                el().size(72.0, 72.0)
                                    .radius(36.0)
                                    .center()
                                    .fill(ca(p.base, 0.58))
                                    .child(
                                        col()
                                            .gap(3.0)
                                            .center()
                                            .child(label("LEVEL", 10.5, 600.0, MUTED))
                                            .child(mono(lvl.level.to_string(), 30.0, TEXT)),
                                    ),
                            ),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(6.0)
                            .child(label(
                                format!("Level {} • {}", lvl.level, lvl.title),
                                23.0,
                                600.0,
                                TEXT,
                            ).w_full().min_w(0.0).wrap_anywhere())
                            .child(label(level_text, 12.5, 400.0, MUTED).w_full().min_w(0.0).wrap_anywhere())
                            .child(track(model.level_fraction, p.primary))
                            .child(el().h(2.0))
                            .child(
                                row()
                                    .w_full()
                                    .min_w(0.0)
                                    .gap(8.0)
                                    .flex_wrap()
                                    .child(stat(
                                        "Sessions",
                                        s.total_sessions.to_string(),
                                        p.primary,
                                    ))
                                    .child(stat("Best score", best, 0xffd36e))
                                    .child(stat("Day streak", s.streak_days.to_string(), 0xff8dc7))
                                    .child(stat(
                                        "Active days",
                                        s.active_days.to_string(),
                                        p.secondary,
                                    ))
                                    .child(stat(
                                        "Achievements",
                                        format!("{}/{}", s.unlocked_count, s.total_achievements),
                                        p.iris,
                                    )),
                            ),
                    ),
            ),
        )
        .child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(8.0)
                .child(cats)
                .child(summary),
        );
    if model.groups.is_empty() {
        return page.child(panel(p).w_full().padding(20.0).child(label(
            if model.total == 0 {
                "Achievement catalogue unavailable in this snapshot"
            } else {
                "No achievements match this category"
            },
            14.0,
            500.0,
            MUTED,
        )));
    }
    page=page.child(label(format!("Prestige {} · HUD collectibles in Settings",crate::studio::rank(model.unlocked)),12.,600.,p.primary).w_full().min_w(0.0).wrap_anywhere());
    let cols = if width < 780.0 { 2 } else { 3 };
    for group in &model.groups {
        if group.heading.is_some() {
            let h = group.category.label();
            page = page.child(label(
                format!("{h} • {}/{}", group.unlocked, group.cards.len()),
                12.0,
                600.0,
                MUTED,
            ));
        }
        let columns = (3 - p.arrangement.min(2)).min(cols);
        for chunk in group.cards.chunks(columns) {
            let mut line = row().w_full().gap(12.0);
            for d in chunk {
                let id=d.achievement.id.clone();
                line = line.child(card(d, p, model.carta).child(crate::experience::chip(p,"Pin / unpin").key(format!("pin-{id}")).on_press(move|s:&mut crate::State|{
                    let value=if s.experience.profile()["pin"]==id {serde_json::Value::Null}else{serde_json::json!(id)};
                    s.experience.set("pin",value,s.live_launch)
                })));
            }
            for _ in chunk.len()..columns {
                line = line.child(el().grow(1.0));
            }
            page = page.child(line);
        }
    }
    page
}
