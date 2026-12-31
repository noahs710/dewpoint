use crate::{State, Palette, TEXT, MUTED, label, panel, ca, c};
use chrono::{Datelike, Local, NaiveDate};
use rune::{El, ScrollSpec, col, row, el};
use serde_json::{json, Value};

#[derive(Clone, Copy)]
pub enum Activity { Curve, Draft, Layout }

impl Activity {
    fn info(self) -> (&'static str, &'static str, &'static str, usize) {
        match self {
            Self::Curve => ("curve","Try a starter shape in Heat Curve Studio","Open studio",1),
            Self::Draft => ("draft","Adjust a value in a profile draft","Open profiles",2),
            Self::Layout => ("layout","Customize and save your workspace layout","Edit layout",0),
        }
    }
}

const ACTIVITIES:[Activity;3]=[Activity::Curve,Activity::Draft,Activity::Layout];

fn date(key:&str)->Option<NaiveDate>{
    NaiveDate::parse_from_str(key,"%Y-%m-%d").ok()
}

fn add(log:&mut Value, today:NaiveDate, activity:Activity)->bool {
    let key=today.to_string();
    let id=activity.info().0;
    if log[&key][id]==true{return false;}
    if !log.is_object(){*log=json!({});}
    if let Some(days)=log.as_object_mut(){
        days.retain(|day,_|date(day).is_some_and(|d|today.signed_duration_since(d).num_days().abs()<=37));
    }
    if !log[&key].is_object(){log[&key]=json!({});}
    log[&key][id]=json!(true);
    true
}

pub fn record(s:&mut State,activity:Activity) {
    let log=&mut s.experience.prefs["default"]["challenge_days"];
    if add(log,Local::now().date_naive(),activity){s.experience.save(s.live_launch);}
}

fn progress(log:&Value,today:NaiveDate)->([usize;3],[bool;3]) {
    let mut counts=[0;3];
    let mut week=[false;3];
    for (key,entry) in log.as_object().into_iter().flatten(){
        let Some(day)=date(key).filter(|day|*day<=today) else{continue;};
        let done=ACTIVITIES.map(|a|entry[a.info().0]==true);
        if day==today {counts[0]=usize::from(done[daily(today)]);}
        if day.iso_week()==today.iso_week(){
            for (seen,new) in week.iter_mut().zip(done){*seen|=new;}
        }
        if day.year()==today.year() && day.month()==today.month() && done.contains(&true) {counts[2]+=1;}
    }
    counts[1]=week.into_iter().filter(|v|*v).count();
    (counts,week)
}

fn daily(today:NaiveDate)->usize{today.num_days_from_ce().rem_euclid(3) as usize}

fn open_activity(p: Palette, activity: Activity, key: String, completed: bool) -> El {
    let (_, description, name, page) = activity.info();
    let title = if completed { format!("{name} (done)") } else { name.to_owned() };
    crate::experience::chip(p, title).key(key)
        .label(format!("{description}, {}", if completed { "complete" } else { "in progress" }))
        .help(description)
        .on_press(move |s: &mut State| {
            s.page(page);
            if page == 0 { s.experience.begin_layout(); }
        })
}

pub fn view(p:Palette,s:&State)->El {
    let today=Local::now().date_naive();
    let activity=ACTIVITIES[daily(today)];
    let (_,goal,_,_)=activity.info();
    let ([day,week,month],completed_this_week)=progress(&s.experience.prefs["default"]["challenge_days"],today);
    let monday=today-chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
    let mut body=col().key("challenges-page").grow(1.).min_h(0.).w_full().gap(12.).scroll(ScrollSpec::default()).py(4.);
    for (key,title,period,task,count,total) in [
        ("daily","Daily",today.format("%a, %b %e").to_string(),goal,day,1),
        ("weekly","Weekly",format!("{} – {}",monday.format("%b %e"),(monday+chrono::Duration::days(6)).format("%b %e")),"Try a curve shape, adjust a profile draft and save a layout",week,3),
        ("monthly","Monthly",today.format("%B %Y").to_string(),"Work on curves, profile drafts or layouts on six different days",month,6)
    ] {
        let completed=count>=total;
        let mut track=row().w_full().gap(4.);
        for i in 0..total{
            track=track.child(el().h(5.).grow(1.).radius(3.).fill(if i<count {c(p.secondary)}else{ca(TEXT,0.12)}));
        }
        let mut card=panel(p).key(format!("challenge-{key}")).w_full().min_w(0.).padding(16.).gap(10.)
            .child(row().w_full().min_w(0.).center_y().gap(9.).flex_wrap()
                .child(label(title,17.,650.,TEXT))
                .child(label(period,12.,500.,MUTED)).child(el().grow(1.))
                .child(label(if completed{"✓ Complete".into()}else{format!("{count} / {total}")},13.,650.,p.secondary)))
            .child(label(task,14.,500.,TEXT).w_full().wrap()).child(track);
        if key == "daily" && !completed {
            card=card.child(row().w_full().flex_wrap().child(open_activity(p, activity, "challenge-open-daily".into(), false)));
        } else if key == "weekly" {
            let mut links=row().gap(8.).flex_wrap().w_full();
            for (index,activity) in ACTIVITIES.iter().copied().enumerate(){
                let page=activity.info().3;
                links=links.child(open_activity(p, activity, format!("challenge-open-{page}"), completed_this_week[index]));
            }
            card=card.child(links);
        }
        body=body.child(card);
    }
    body.child(label("No device session required. Profile edits can stay in drafts.",12.,450.,MUTED).wrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_rollovers_and_repeat_edits(){
        let mut log=Value::Null;
        let d=date("2026-12-31").unwrap();
        for a in ACTIVITIES{assert!(add(&mut log,d,a));assert!(!add(&mut log,d,a));}
        assert_eq!(progress(&log,d).0,[1,3,1]);
        assert_eq!(progress(&log,date("2027-01-01").unwrap()).0,[0,3,0]);
        assert_eq!(progress(&log,date("2027-01-04").unwrap()).0,[0,0,0]);
    }

    #[test]
    fn monthly_counts_distinct_valid_dates_and_week_tracks_distinct_actions() {
        let today = date("2026-12-31").unwrap();
        let mut log = json!({"2026-12-30":{"curve":true,"draft":true},
            "2026-12-31":{"curve":true}, "2027-01-01":{"layout":true},
            "not-a-date":{"layout":true}, "2026-12-28":{"curve":"true"},
            "2026-11-30":{"draft":true}});
        assert_eq!(progress(&log,today).0[1..], [2,2]);
        assert_eq!(progress(&log,today).1, [true,true,false]);
        assert!(add(&mut log,today,Activity::Layout));
        assert_eq!(progress(&log,today).0[1..], [3,2]);
        assert!(!add(&mut log,today,Activity::Layout));
    }
    #[test]
    fn daily_link_opens_the_expected_local_surface() {
        let mut state=State::default();
        state.page(5);
        state.achievement_tab=crate::bound_pages::achievements::Tab::Challenges;
        let expected=ACTIVITIES[daily(Local::now().date_naive())].info().3;
        let mut runtime=rune::Runtime::new(state,crate::view,(900.,700.),rune::Env::new(true,1.));
        runtime.frame(0.);
        let (x,y)=runtime.find("challenge-open-daily").unwrap();
        runtime.pointer_down(x,y);
        runtime.pointer_up(x,y);
        runtime.frame(0.2);
        assert_eq!(runtime.state.page,expected);
        assert_eq!(runtime.state.bridge.pending_count(),0);
        assert_eq!(runtime.state.experience.layout.is_some(),expected==0);
    }
}
