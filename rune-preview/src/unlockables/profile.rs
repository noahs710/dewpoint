use super::{AVATAR_COLORS, CATALOGUE, FRAMES, Kind, is_unlocked, profile_string, profile_u64, stored_ids};
use crate::{MUTED, Palette, State, TEXT, c, ca, experience::{Experience,segment,segments}, icon, label, navigation_model::Overlay, overlays::{sheet_action,SheetAction}, settings_nav::control_surface};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, TextEdit, TextStyle, col, el, row};
use serde_json::json;

const GLYPHS: [(&str,&str);12]=[
    ("Star","\u{E46A}"),("Moon","\u{E330}"),("Lightning","\u{E2DE}"),("Snowflake","\u{E5AA}"),
    ("Horse","\u{E2B0}"),("Heart","\u{E2A8}"),("Diamond","\u{E1EC}"),("Sun","\u{E472}"),
    ("Cloud","\u{E1AA}"),("Anchor","\u{E514}"),("Flower","\u{E75E}"),("Diamonds","\u{E8F4}"),
];
const COLORS:[&str;8]=["Lime","Teal","Pink","Gold","Lavender","Sky","White","Orange"];

#[derive(Default,Debug,PartialEq)]
struct Avatar {
    icon:usize,
    color:usize,
    frame:usize,
    initial:bool,
}

impl Avatar {
    fn saved(x:&Experience)->Self{
        let frame=profile_u64(x,"avatar_frame",0) as usize;
        Self{
            icon:profile_u64(x,"avatar_icon",0) as usize % GLYPHS.len(),
            color:profile_u64(x,"avatar_color",0) as usize % AVATAR_COLORS.len(),
            frame:if frame<FRAMES.len() && is_unlocked(x,&format!("frame-{frame}")){frame}else{0},
            initial:x.prefs["default"]["avatar_initial"].as_bool().unwrap_or(true),
        }
    }

    fn view(&self,p:Palette,name:&str,size:f32)->El{
        let color=AVATAR_COLORS[self.color];
        let face=if self.initial && let Some(ch)=name.trim().chars().next(){
            label(ch.to_string(),size*0.43,700.,color)
        }else{
            icon(GLYPHS[self.icon].1,size*0.49,color,true)
        };
        let ring=if self.frame==0{ca(p.tint,0.25)}else{c(FRAMES[self.frame].1)};
        el().size(size,size).radius(size/2.).center()
            .linear_gradient(2.4,[(0.,ca(color,0.31)),(1.,ca(color,0.09))])
            .border(if self.frame==0{1.}else{2.5},ring).child(face)
    }
}

pub fn avatar_view(p:Palette,s:&State,size:f32)->El {
    Avatar::saved(&s.experience).view(p,&profile_string(&s.experience,"profile_name"),size)
}

#[derive(Debug)]
pub struct ProfileDraft{
    name:TextEdit,
    avatar:Avatar,
    pub collection:bool,
    error:Option<String>,
}

impl ProfileDraft {
    pub fn read(x:&Experience)->Self{
        Self{name:TextEdit::new(profile_string(x,"profile_name")),avatar:Avatar::saved(x),collection:false,error:None}
    }
    fn save(s:&mut State){
        let draft=&s.profile_draft;
        let x=&mut s.experience;
        let previous=x.prefs.clone();
        let scope=&mut x.prefs["default"];
        scope["profile_name"]=json!(draft.name.text.trim().chars().take(24).collect::<String>());
        scope["avatar_icon"]=json!(draft.avatar.icon);
        scope["avatar_initial"]=json!(draft.avatar.initial);
        scope["avatar_frame"]=json!(draft.avatar.frame);
        scope["avatar_color"]=json!(draft.avatar.color);
        if s.live_launch && let Err(message)=x.persist(){
            x.prefs=previous;
            s.profile_draft.error=Some(message);
            return;
        }
        s.overlay(Overlay::None);
    }
}

pub fn profile_actions(p:Palette,s:&State)->El {
    let draft=&s.profile_draft;
    let changed=draft.avatar!=Avatar::saved(&s.experience) || draft.name.text.trim()!=profile_string(&s.experience,"profile_name");
    let mut actions=row().gap(8.).center_y().flex_wrap().justify_end();
    if let Some(msg)=&draft.error{
        actions=actions.child(label(msg,12.,500.,TEXT).min_w(0.).wrap());
    }
    actions.child(sheet_action(p,"close-shell-modal","Cancel",SheetAction::Secondary,true)
        .on_press(|s:&mut State|s.overlay(Overlay::None)))
        .child(sheet_action(p,"profile-save","Save changes",SheetAction::Primary,changed)
            .on_press(move|s:&mut State|if changed{ProfileDraft::save(s)}))
}

fn identity(p:Palette,s:&State,snap:&Snapshot)->El{
    let draft=&s.profile_draft;
    let name=draft.name.text.trim();
    let level=&snap.level;
    let remaining=level.xp_needed.saturating_sub(level.xp_into_level);
    let progress=if level.xp_needed==0 {1.}else{(level.xp_into_level as f32/level.xp_needed as f32).clamp(0.,1.)};
    let next=if remaining==0{"Max level".to_string()}else{format!("{remaining} XP to level {}",level.level+1)};
    let mut detail=col().grow(1.).min_w(0.).gap(6.)
        .child(label(if name.is_empty(){"Dewpoint user"}else{name},23.,680.,TEXT).role("heading").w_full().min_w(0.).truncate())
        .child(row().w_full().gap(6.).center_y().flex_wrap().justify_between()
            .child(label(format!("Level {} · {}",level.level,level.title),13.,600.,p.primary))
            .child(label(format!("{} XP",level.xp_total),13.,550.,MUTED)))
        .child(row().key("profile-xp-bar").w_full().h(6.).radius(3.).fill(ca(p.tint,0.14))
            .child(el().grow(progress.max(0.001)).h_full().radius(3.).fill(c(p.primary)))
            .child(el().grow((1.-progress).max(0.001)).h_full()))
        .child(label(next,12.,450.,MUTED));
    if let Some(pin)=crate::studio::pin(snap,&s.experience){
        detail=detail.child(row().gap(5.).center_y().child(icon("\u{E3E2}",14.,p.secondary,true))
            .child(label(pin,12.,550.,TEXT).min_w(0.).wrap()));
    }
    row().key("profile-identity").w_full().min_w(0.).gap(18.).center_y()
        .child(draft.avatar.view(p,name,82.)).child(detail)
}

fn title(text:&str)->El{label(text,13.5,600.,TEXT)}

fn editor(p:Palette,s:&State)->El{
    let draft=&s.profile_draft;
    let a=&draft.avatar;
    let mut body=col().key("profile-edit-fields").w_full().min_w(0.).gap(13.)
        .child(col().gap(7.).w_full().child(title("Display name"))
            .child(crate::text_fields::single_line(&draft.name,TextStyle::new(14.,500.))
                .key("profile-name-input").label("Display name").max_len(24)
                .placeholder("Dewpoint user",c(MUTED)).w_full().min_w(0.).h(38.).px(11.).radius(9.)
                .fill(ca(TEXT,0.055)).border(1.,ca(TEXT,0.14)).focus_border(c(p.primary)).color(c(TEXT))
                .on_edit_opt(|s:&mut State|Some(&mut s.profile_draft.name))));
    let initial=draft.name.text.trim().chars().next();
    let show_initial=initial.is_some() && a.initial;
    let mut choices=row().w_full().min_w(0.).gap(6.).flex_wrap();
    if let Some(ch)=initial{
        choices=choices.child(control_surface(el().size(34.,34.).center(),p,show_initial,true)
            .key("avatar-initial").role("button").label("Use name initial").checked(show_initial).focusable(true)
            .child(label(ch.to_string(),16.,650.,if show_initial{p.primary}else{TEXT}))
            .on_press(|s:&mut State|s.profile_draft.avatar.initial=true));
    }
    for (i,(name,glyph)) in GLYPHS.iter().enumerate(){
        let active=!show_initial && a.icon==i;
        choices=choices.child(control_surface(el().size(34.,34.).center(),p,active,true)
            .key(format!("avatar-icon-{i}")).role("button").label(*name).checked(active).focusable(true)
            .child(icon(glyph,18.,if active{p.primary}else{TEXT},active))
            .on_press(move|s:&mut State|{
                s.profile_draft.avatar.initial=false;
                s.profile_draft.avatar.icon=i;
            }));
    }
    body=body.child(col().w_full().gap(8.).child(title("Avatar")).child(choices));
    let mut colors=row().gap(9.).flex_wrap().min_w(0.);
    for (i,&color) in AVATAR_COLORS.iter().enumerate(){
        let active=i==a.color;
        colors=colors.child(crate::settings_nav::color_swatch(color,active,true)
            .key(format!("avatar-color-{i}")).label(COLORS[i])
            .on_press(move|s:&mut State|s.profile_draft.avatar.color=i));
    }
    body=body.child(row().w_full().gap(12.).center_y().justify_between().flex_wrap().child(title("Color")).child(colors));
    let mut frames=segments();
    let mut count=0;
    for (i,(name,_)) in FRAMES.iter().enumerate(){
        if i>0 && !is_unlocked(&s.experience,&format!("frame-{i}")){continue;}
        count+=1;
        frames=frames.child(segment(p,if i==0{"None"}else{name.trim_end_matches(" frame")},a.frame==i)
            .key(format!("avatar-frame-{i}")).label(*name).on_press(move|s:&mut State|s.profile_draft.avatar.frame=i));
    }
    if count>1 {
        body=body.child(row().w_full().gap(12.).center_y().justify_between().flex_wrap().child(title("Frame")).child(frames));
    }
    body
}

pub(super) fn reward_symbol(p:Palette,kind:Kind)->El{
    match kind {
        Kind::Theme(i)=>{
            let t=crate::THEMES[i];
            el().size(32.,32.).radius(9.).linear_gradient(2.2,[(0.,c(t.blooms[0])),(0.54,c(t.blooms[1])),(1.,c(t.blooms[2]))])
                .border(1.,ca(TEXT,0.16))
        }
        Kind::Frame(i)=>el().size(32.,32.).center().child(el().size(26.,26.).radius(13.).border(2.5,c(FRAMES[i].1))),
        Kind::Material(_)=>crate::tile("\u{E466}",p.secondary,32.),
        Kind::Look(_)=>crate::tile("\u{E628}",p.iris,32.),
    }
}

fn collection(p:Palette,ids:&[String])->El{
    let mut body=col().key("profile-unlocks").w_full().min_w(0.).gap(16.);
    if !CATALOGUE.iter().any(|item| ids.iter().any(|id| id == item.id)){
        return body.child(label("Earn badges and level up to unlock themes, glass, HUD looks and frames.",14.,450.,MUTED).w_full().wrap());
    }
    for (category,title) in ["Themes","Glass materials","HUD looks","Frames"].into_iter().enumerate(){
        let mut group=row().w_full().min_w(0.).gap(10.).flex_wrap();
        let mut count=0;
        for item in CATALOGUE{
            let kind=match item.kind{Kind::Theme(_)=>0,Kind::Material(_)=>1,Kind::Look(_)=>2,Kind::Frame(_)=>3};
            if category!=kind || !ids.iter().any(|id|id==item.id){continue;}
            count+=1;
            group=group.child(row().w(160.).min_w(0.).gap(8.).center_y()
                .child(reward_symbol(p,item.kind))
                .child(label(item.name,13.,500.,TEXT).min_w(0.).wrap()));
        }
        if count>0{
            body=body.child(col().gap(9.).w_full().child(label(title,14.,650.,TEXT)).child(group));
        }
    }
    body
}

pub fn profile_view(p:Palette,s:&State,snap:&Snapshot)->El{
    let ids=stored_ids(&s.experience);
    let count=CATALOGUE.iter().filter(|item| ids.iter().any(|id| id == item.id)).count();
    let show=s.profile_draft.collection;
    let tabs=crate::settings_nav::tab_bar(p)
        .child(crate::settings_nav::tab(p,"Edit profile",!show).key("profile-edit").on_press(|s:&mut State|s.profile_draft.collection=false))
        .child(crate::settings_nav::tab(p,format!("Collection  {}/{}",count,CATALOGUE.len()),show)
            .key("profile-collection").on_press(|s:&mut State|s.profile_draft.collection=true));
    col().key("profile-page").w(560.).min_w(0.).gap(14.).px(22.).py(18.)
        .child(identity(p,s,snap)).child(tabs)
        .child(if show{collection(p,&ids)}else{editor(p,s)})
}
