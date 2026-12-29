// Native Rune projection of a single read-only achievement snapshot.
use crate::bound_pages::PageFeedback;
use crate::palette::Palette;
use crate::read_views::{ACH_CATEGORIES, AchievementCard, AchievementFilter, AchievementsView};
use crate::{DIM, MUTED, TEXT, State, c, ca, label, mono, panel};
use dewpoint_core::achievements::Tier;
use rune::{El, ScrollSpec, col, el, row};
use dewpoint_core::{achievements::Category, snapshot::Snapshot};
use super::progress::creative_badge;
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
fn visible_badge(a: &dewpoint_core::achievements::AchievementView) -> bool {
    a.unlocked || creative_badge(&a.id)
}
fn category_label(category: Category) -> &'static str {
    match category {
        Category::Sessions => "Session archive",
        Category::Skill => "Score archive",
        other => other.label(),
    }
}
fn card(d: &AchievementCard<'_>, p: Palette, carta: bool, pinned: bool) -> El {
    let a = d.achievement;
    let t = tier_color(a.tier);
    let archived = !creative_badge(&a.id);
    let unlocked = a.unlocked;
    let mut head = row().w_full().min_w(0.).gap(10.).center_y()
        .child(el().size(44.,44.).radius(14.).fill(ca(t,if unlocked{0.20}else{0.07})).center()
            .child(crate::icon(glyph(&a.icon), 21.,t,true)))
        .child(col().grow(1.).min_w(0.).gap(4.)
            .child(label(if archived {"HISTORICAL".into()}else{a.tier.label().to_uppercase()},10.5,600.,if unlocked{t}else{DIM}))
            .child(label(&a.name,14.5,650.,TEXT).w_full().min_w(0.).wrap_anywhere()));
    if unlocked { head=head.child(label("\u{2713}",18.,650.,t)); }
    let detail = if archived { "Retained from an earlier progression system. Not an active goal." }
        else if carta && a.id == "dual_wielder" { "CARTA monitoring does not count toward this badge." }
        else { a.description.as_str() };
    let mut content = col().key(format!("achievement-{}",a.id)).grow(1.).min_w(0.).min_h(154.)
        .radius(20.).padding(16.).gap(8.)
        .fill(ca(if unlocked{t}else{0xffffff},if unlocked{0.065}else{0.04}))
        .border(1.,ca(if unlocked{t}else{0xffffff},if unlocked{0.40}else{0.10}))
        .child(head).child(label(detail,12.,400.,MUTED).w_full().min_w(0.).wrap_anywhere())
        .child(el().grow(1.));
    if archived {
        content=content.child(label("Saved badge",11.,600.,t));
    } else {
        let pct=d.fraction.map(|v|format!("{:.0}%",v*100.)).unwrap_or_else(|| "-".into());
        content=content.child(track(d.fraction,if unlocked{t}else{p.secondary}))
            .child(row().w_full().min_w(0.).center_y()
                .child(label(&d.progress_label,11.,400.,if unlocked{t}else{MUTED}).min_w(0.).shrink().wrap_anywhere())
                .child(el().grow(1.)).child(mono(pct,11.,TEXT)));
    }
    if unlocked {
        let id=a.id.clone();
        content=content.child(crate::experience::chip(p,if pinned{"Unpin badge"}else{"Pin badge"})
            .key(format!("pin-{id}")).on_press(move|s:&mut State|{
                // Pinning is cosmetic and never a device action or a reward claim.
                let value=if s.experience.profile()["pin"]==id {serde_json::Value::Null}else{serde_json::json!(id)};
                s.experience.set("pin",value,s.live_launch)
            }));
    }
    content
}

fn tab(p: Palette, title:&'static str, progress:bool, selected:bool) -> El {
    el().key(if progress {"achievements-tab-progress"}else{"achievements-tab-badges"})
        .role("button").label(title).checked(selected).focusable(true).h(36.).px(18.).radius(13.).center()
        .fill(ca(if selected{p.primary}else{0xffffff},if selected{0.13}else{0.045}))
        .border(1.,ca(if selected{p.primary}else{0xffffff},if selected{0.55}else{0.10}))
        .child(label(title,13.,650.,if selected{p.primary}else{MUTED}))
        .with_feedback(p.primary,true).on_press(move|s:&mut State|s.achievement_progress=progress)
}

pub fn view(p:Palette, model:&AchievementsView<'_>, width:f32, s:&State, snap:&Snapshot) -> El {
    let tabs=row().key("achievements-tabs").w_full().min_w(0.).gap(8.).flex_wrap()
        .child(tab(p,"Achievements",false,!s.achievement_progress))
        .child(tab(p,"Progress",true,s.achievement_progress));
    let body=if s.achievement_progress {
        col().key("achievements-progress-page").grow(1.).min_h(0.).w_full().scroll(ScrollSpec::default()).py(4.)
            .child(super::progress::view(p,s,snap,width,false))
    } else {
        badges(p,model,width,s,snap)
    };
    col().w_full().min_h(0.).grow(1.).gap(8.).child(tabs).child(body)
}
fn badges(p:Palette, model:&AchievementsView<'_>, width:f32, s:&State, snap:&Snapshot) -> El {
    let n=snap.achievements.iter().filter(|a|visible_badge(a)).count();
    let earned=model.unlocked;
    let historic=snap.achievements.iter().filter(|a|a.unlocked&&!creative_badge(&a.id)).count();
    let mut page=col().key("achievements-page").grow(1.).min_h(0.).w_full().gap(12.).scroll(ScrollSpec::default()).py(4.)
        .child(panel(p).w_full().radius(22.).padding(18.).child(col().w_full().min_w(0.).gap(10.)
            .child(label("YOUR BADGE COLLECTION",11.,700.,p.primary))
            .child(label(format!("{earned} collected badges"),22.,700.,TEXT).w_full().min_w(0.).wrap_anywhere())
            .child(label("Creative tools and cosmetics are the active paths. Historical badges and XP stay intact; no goal asks you to heat, consume more, or use the device longer.",12.5,400.,MUTED).w_full().wrap_anywhere())
            .child(row().w_full().min_w(0.).gap(8.).flex_wrap()
                .child(stat("Historical XP",model.level.xp_total.to_string(),p.secondary))
                .child(stat("Saved level",model.level.level.to_string(),p.iris))
                .child(stat("Historical badges",historic.to_string(),0xffd36e))
                .child(stat("HUD looks",format!("{}/5",crate::studio::rank(earned)+1),p.primary)))));
    if n>0 {
        let mut cats=row().w_full().min_w(0.).gap(8.).center_y().flex_wrap()
            .child(chip(format!("All  {n}"),model.filter==AchievementFilter::All,p,AchievementFilter::All));
        for cat in ACH_CATEGORIES {
            let count=snap.achievements.iter().filter(|a|a.category==cat&&visible_badge(a)).count();
            if count>0 || model.filter==AchievementFilter::Category(cat) {
                cats=cats.child(chip(format!("{}  {count}",category_label(cat)),model.filter==AchievementFilter::Category(cat),p,AchievementFilter::Category(cat)));
            }
        }
        page=page.child(cats);
    }
    let cols=if width<540.{1}else if width<900.{2}else{3};
    let columns=(3-p.arrangement.min(2)).min(cols);
    let mut displayed=false;
    for group in &model.groups {
        let shown=group.cards.iter().filter(|d|visible_badge(d.achievement)).collect::<Vec<_>>();
        if shown.is_empty(){continue;}
        displayed=true;
        if group.heading.is_some() {
            page=page.child(label(category_label(group.category),12.,650.,MUTED));
        }
        for chunk in shown.chunks(columns) {
            let mut line=row().w_full().min_w(0.).gap(12.);
            for d in chunk {
                let pinned=s.experience.profile()["pin"]==d.achievement.id;
                line=line.child(card(d,p,model.carta,pinned));
            }
            for _ in chunk.len()..columns {line=line.child(el().grow(1.));}
            page=page.child(line);
        }
    }
    if !displayed {
        page=page.child(panel(p).w_full().padding(18.).child(label(
            if model.total==0{"Badges will appear when the catalogue is available."}else{"No creative or previously earned badges in this category."},
            14.,500.,MUTED).w_full().min_w(0.).wrap_anywhere()));
    }
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::achievements::{Stats,views};
    #[test]
    fn archived_badges_preserve_earned_but_do_not_offer_new_heat_goals() {
        let mut unlocked=std::collections::BTreeMap::new();
        unlocked.insert("first_dab".into(),"2025-01-01T00:00:00Z".into());
        let badges=views(&Stats::default(),&unlocked);
        let get=|id:&str|badges.iter().find(|a|a.id==id).unwrap();
        assert!(visible_badge(get("first_dab")));
        assert!(!creative_badge("first_dab"));
        assert!(!visible_badge(get("marathon")));
        assert!(!visible_badge(get("s_plus")));
        assert!(visible_badge(get("architect")));
        assert!(visible_badge(get("tinkerer")));
    }
}
