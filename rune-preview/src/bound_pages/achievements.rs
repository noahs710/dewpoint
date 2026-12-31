// Native Rune projection of a single read-only achievement snapshot.
use crate::experience::{segment, segments};
use crate::palette::Palette;
use crate::read_views::{ACH_CATEGORIES, AchievementCard, AchievementFilter, AchievementsView};
use crate::{MUTED, TEXT, State, c, ca, label, mono, panel};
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
    segment(p,name,selected).key(key)
        .on_press(move |state: &mut State| state.achievement_filter = filter)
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
fn card(d: &AchievementCard<'_>, p: Palette, pinned: bool, cell_width: f32) -> El {
    let dense=cell_width<250.;
    let narrow=cell_width<180.;
    let a = d.achievement;
    let t = tier_color(a.tier);
    let size=if cell_width<105.{25.}else if dense {30.}else{38.};
    let mut head = row().w_full().min_w(0.).gap(6.).center_y().justify_between()
        .child(el().size(size,size).radius(9.).fill(ca(t,if a.unlocked{0.13}else{0.045})).center()
            .child(crate::icon(glyph(&a.icon),size*0.55,if a.unlocked {t}else{MUTED},true)));
    let title=||label(&a.name,if dense{13.}else{15.},650.,TEXT).min_w(0.).wrap_anywhere();
    if !narrow{head=head.child(title().grow(1.));}
    if a.unlocked {
        let id=a.id.clone();
        let title=format!("{} {}",if pinned{"Unpin"}else{"Pin"},a.name);
        head=head.child(crate::settings_nav::control_surface(el().size(30.,30.).center(),p,pinned,true)
            .role("button").label(title.clone()).help(title).focusable(true)
            .child(crate::icon("\u{E3E2}",16.,if pinned{p.primary}else{MUTED},pinned))
            .key(format!("pin-{id}")).checked(pinned).on_press(move|s:&mut State|{
                let value=if s.experience.profile()["pin"]==id {serde_json::Value::Null}else{serde_json::json!(id)};
                s.experience.set("pin",value,s.live_launch)
            }));
    }
    let mut content=panel(p).key(format!("achievement-{}",a.id)).w(0.).grow(1.).min_w(0.)
        .padding(if cell_width<105.{6.}else if narrow{8.}else if dense{11.}else{15.}).gap(9.).child(head);
    if narrow{content=content.child(title().w_full());}
    if creative_badge(&a.id) {
        content=content.child(label(&a.description,12.,400.,MUTED).w_full().min_w(0.).wrap_anywhere());
    }
    if !a.unlocked {
        content=content.child(el().grow(1.));
        content=content.child(track(d.fraction,p.secondary))
            .child(mono(&d.progress_label,11.,MUTED).wrap());
    }
    content
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Tab {Badges,Challenges,Progress}

pub fn view(p:Palette, model:&AchievementsView<'_>, width:f32, s:&State, snap:&Snapshot) -> El {
    let mut tabs=crate::settings_nav::tab_bar(p).key("achievements-tabs");
    for (tab,key,title) in [(Tab::Badges,"badges","Achievements"),(Tab::Challenges,"challenges","Challenges"),(Tab::Progress,"progress","Progress")] {
        let selected=s.achievement_tab==tab;
        tabs=tabs.child(crate::settings_nav::tab(p,title,selected).key(format!("achievements-tab-{key}"))
            .on_press(move|s:&mut State|s.achievement_tab=tab));
    }
    let body=match s.achievement_tab {
        Tab::Progress=>col().key("achievements-progress-page").grow(1.).min_h(0.).w_full().scroll(ScrollSpec::default()).py(4.)
            .child(super::progress::view(p,s,snap,width)),
        Tab::Challenges=>crate::challenges::view(p,s),
        Tab::Badges=>badges(p,model,width,s,snap),
    };
    col().w_full().min_h(0.).grow(1.).gap(8.).child(tabs).child(body)
}
fn badges(p:Palette, model:&AchievementsView<'_>, width:f32, s:&State, snap:&Snapshot) -> El {
    let n=snap.achievements.iter().filter(|a|visible_badge(a)).count();
    let earned=model.unlocked;
    let mut page=col().key("achievements-page").grow(1.).min_h(0.).w_full().gap(12.).scroll(ScrollSpec::default()).py(4.)
        .child(row().w_full().min_w(0.).gap(10.).center_y().flex_wrap()
            .child(label(format!("{earned} badges earned"),20.,650.,TEXT))
            .child(el().grow(1.))
            .child(label(format!("Level {}  ·  {} XP",model.level.level,model.level.xp_total),13.,550.,MUTED)));
    if n>0 {
        let mut cats=segments()
            .child(chip(format!("All  {n}"),model.filter==AchievementFilter::All,p,AchievementFilter::All));
        let mut categories=ACH_CATEGORIES;
        categories.sort_by_key(|c|matches!(c,Category::Sessions|Category::Skill));
        for cat in categories {
            let count=snap.achievements.iter().filter(|a|a.category==cat&&visible_badge(a)).count();
            if count>0 || model.filter==AchievementFilter::Category(cat) {
                cats=cats.child(chip(format!("{}  {count}",category_label(cat)),model.filter==AchievementFilter::Category(cat),p,AchievementFilter::Category(cat)));
            }
        }
        page=page.child(cats);
    }
    let requested=[3,2,1,4,5][p.arrangement.min(4)];
    let gap=if requested>=4 && width<900.{8.}else{12.};
    let minimum=if requested>=4 {82.}else{162.};
    let columns=requested.min(((width+gap)/(minimum+gap)).floor().max(1.) as usize);
    let cell_width=(width+gap)/columns as f32-gap;
    let mut displayed=false;
    let mut groups=model.groups.iter().collect::<Vec<_>>();
    groups.sort_by_key(|g|matches!(g.category,Category::Sessions|Category::Skill));
    for group in groups {
        let shown=group.cards.iter().filter(|d|visible_badge(d.achievement)).collect::<Vec<_>>();
        if shown.is_empty(){continue;}
        displayed=true;
        if group.heading.is_some() {
            page=page.child(label(category_label(group.category),15.,600.,TEXT));
        }
        for chunk in shown.chunks(columns) {
            let mut line=row().w_full().min_w(0.).gap(gap);
            for d in chunk {
                let pinned=s.experience.profile()["pin"]==d.achievement.id;
                line=line.child(card(d,p,pinned,cell_width));
            }
            for _ in chunk.len()..columns {line=line.child(el().w(0.).grow(1.));}
            page=page.child(line);
        }
    }
    if !displayed {
        page=page.child(panel(p).w_full().padding(18.).child(label(
            if model.total==0{"Badges unavailable"}else{"No badges in this category."},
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
