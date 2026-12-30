//! Progress V2: useful device observations and creative/care navigation rather
//! than rewards for heating, frequency, duration, or estimated consumption.
//! Shared between Settings and the Achievements subtab; never writes a device.
use crate::{MUTED, TEXT, Palette, State, ca, label, mono, panel};
use crate::bound_pages::PageFeedback;
use crate::experience::Experience;
use dewpoint_core::{scoring::{MeasuredSessionQuality, ThermalGrade}, snapshot::{ConnStatus, SessionSummary, Snapshot}};
use rune::{El, Tx, col, el, row};

/// Only goals which can be achieved without heating belong in the active
/// creative catalogue. Everything else remains an immutable earned-badge
/// display, not a new goal or a reason to run another session.
pub(super) fn creative_badge(id: &str) -> bool {
    matches!(id, "architect" | "collector" | "ambassador" | "remix" | "tinkerer" | "light_show")
}

fn latest_trace(snap: &Snapshot) -> Option<&SessionSummary> {
    let now = chrono::Utc::now();
    snap.sessions.iter().filter_map(|r| {
        let started = chrono::DateTime::parse_from_rfc3339(&r.started_at).ok()?;
        let ended = chrono::DateTime::parse_from_rfc3339(&r.ended_at).ok()?;
        (started <= ended && ended.with_timezone(&chrono::Utc) <= now).then_some((ended, r))
    }).max_by(|a,b| a.0.cmp(&b.0)).map(|(_, r)| r)
}

fn admitted_measurement(r: &SessionSummary) -> Option<MeasuredSessionQuality> {
    (r.scoring_version == 3).then_some(r.measurement).flatten().filter(|m| m.valid_samples > 0)
}

fn admitted_grade(measurement: Option<MeasuredSessionQuality>) -> Option<ThermalGrade> {
    crate::intelligence::thermal_grade(3, measurement)
}

fn percent(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
        .map(|v| format!("{v:.0}%"))
        .unwrap_or_else(|| "Unavailable".into())
}
fn temp_delta(value: Option<f64>) -> String {
    value.filter(|v| v.is_finite() && *v >= 0.)
        .map(|v| format!("{v:.1} \u{00B0}F"))
        .unwrap_or_else(|| "Unavailable".into())
}

#[derive(Debug, PartialEq, Eq)]
enum CareStatus {
    Disconnected,
    Carta,
    AwaitingDeviceProfile,
    NotRecorded,
    Confirmed(String),
}
fn care_status(snap: &Snapshot, x: &Experience) -> CareStatus {
    if snap.carta.as_ref().is_some_and(|c| c.connected) {
        return CareStatus::Carta;
    }
    let Some(d) = snap.device.as_ref().filter(|d| !d.is_demo && snap.connection.status == ConnStatus::Connected) else {
        return CareStatus::Disconnected;
    };
    if d.serial.trim().is_empty() || x.key != format!("device:{}", d.serial) {
        return CareStatus::AwaitingDeviceProfile;
    }
    // Care records are owner-confirmed dates, not a consumption countdown.
    // Do not show another device's or a default profile's old observations.
    let latest = x.profile()["service_log"].as_array().into_iter().flatten()
        .filter_map(|entry| {
            let date = entry["at"].as_str()?;
            chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M").ok()
        }).filter(|date| *date <= chrono::Local::now().naive_local()).max();
    latest.map_or(CareStatus::NotRecorded, |date| CareStatus::Confirmed(date.format("%b %d, %Y \u{00B7} %H:%M").to_string()))
}

fn custom_curves(snap: &Snapshot) -> usize {
    snap.curves.iter().filter(|curve| !curve.builtin && !curve.id.trim().is_empty())
        .map(|curve| curve.id.as_str()).collect::<std::collections::BTreeSet<_>>().len()
}
fn profile_slots(snap: &Snapshot) -> Option<usize> {
    let _ = snap.device.as_ref().filter(|d| !d.is_demo && !d.serial.is_empty() && snap.connection.status == ConnStatus::Connected)?;
    if snap.carta.is_some() { return None; }
    let n = snap.profiles.iter().map(|p| p.slot).filter(|slot| *slot < 4)
        .collect::<std::collections::BTreeSet<_>>().len();
    (n > 0).then_some(n)
}
fn metric(name: &str, value: impl Into<String>, _p: Palette) -> El {
    col().grow(1.).min_w(0.).gap(5.).padding(10.).radius(8.)
        .fill(ca(0xffffff,0.035))
        .child(label(name,12.,500.,MUTED).w_full().wrap_anywhere())
        .child(mono(value,19.,TEXT).w_full().min_w(0.).wrap_anywhere())
}
fn text(value: impl Into<String>) -> El {
    label(value, 12.5, 400., MUTED).w_full().min_w(0.).wrap_anywhere()
}
fn heading(name: &str, _p: Palette) -> El {
    label(name, 16., 600., TEXT).w_full().min_w(0.).wrap_anywhere()
}
fn card(p: Palette, name: &str, key: &'static str) -> El {
    panel(p).key(key).grow(1.).min_w(0.).radius(12.).padding(18.).gap(12.)
        .child(heading(name,p))
}
fn action(p: Palette, name: &'static str, key: &'static str) -> El {
    crate::experience::chip(p,name).key(key).label(name).role("button")
        .focusable(true).with_feedback(p.primary, true).min_w(0.)
}
fn settings(s: &mut State, section: usize, tx: &mut Tx) {
    s.page(6);
    s.experience.search = None;
    crate::settings_nav::open(s, Some(section), tx);
}
fn quality_card(p: Palette, snap: &Snapshot, width: f32) -> El {
    let latest = latest_trace(snap);
    let measurement = latest.and_then(admitted_measurement);
    let grade = admitted_grade(measurement);
    let headline = grade.map_or_else(|| {
        if latest.is_none() { "No recorded trace yet".into() }
        else if measurement.is_none() { "No current tracking measurement".into() }
        else { "Not enough reliable data to grade".into() }
    }, |g| format!("Device tracking grade \u{00B7} {:.1}/100",g.total));
    let subtitle = latest.map(|r| {
        let date = chrono::DateTime::parse_from_rfc3339(&r.ended_at).ok().map(|d| d.with_timezone(&chrono::Local).format("%b %d \u{00B7} %H:%M").to_string()).unwrap_or_default();
        format!("Latest recorded trace \u{00B7} {} \u{00B7} {date}",r.title)
    });
    let mut summary = row().w_full().min_w(0.).gap(12.).center_y();
    if let Some(g) = grade {
        summary = summary.child(el().size(56.,56.).radius(11.).center().fill(ca(p.primary,0.10))
            .child(mono(g.grade.to_string(),24.,p.primary)));
    }
    summary = summary.child(col().grow(1.).min_w(0.).gap(5.)
        .child(label(headline,16.,650.,TEXT).w_full().min_w(0.).wrap_anywhere())
        .child(if let Some(value) = subtitle { text(value) } else { el() }));
    let values = [
        metric("Target-band samples",percent(measurement.and_then(|m|m.target_tracking_pct)),p),
        metric("Observed coverage",percent(measurement.and_then(|m|m.coverage_pct)),p),
        metric("Mean tracking error",temp_delta(measurement.and_then(|m|m.mean_abs_error_f)),p),
    ];
    let metrics = if width < 600. { values.into_iter().fold(col().w_full().gap(6.),|r,v|r.child(v)) }
        else { values.into_iter().fold(row().w_full().gap(8.).min_w(0.),|r,v|r.child(v)) };
    let mut body = col().w_full().min_w(0.).gap(12.)
        .child(heading("Device tracking",p)).child(summary);
    if let Some(m) = measurement {
        body = body.child(metrics).child(text(format!("{} valid samples · Temperature only · No XP", m.valid_samples)));
    }
    panel(p).key("progress-telemetry-card").w_full().min_w(0.).radius(12.).padding(18.)
        .child(body.child(row().w_full().flex_wrap().child(action(p,"Open history","progress-open-history").on_press(|s:&mut State|{
            s.experience.lab.tab=crate::intelligence::Tab::Recent;
            s.page(4);
        }))))
}
fn care_card(p: Palette, s: &State, snap: &Snapshot) -> El {
    let (title,detail) = match care_status(snap,&s.experience) {
        CareStatus::Disconnected => ("No connected Puffco".into(),"Connect to check maintenance."),
        CareStatus::Carta => ("CARTA telemetry monitor".into(),"Care log unavailable for CARTA."),
        CareStatus::AwaitingDeviceProfile => ("Waiting for device profile".into(),"Care is saved per device."),
        CareStatus::NotRecorded => ("No inspection recorded".into(),"Let the device cool fully. Confirm completed work only."),
        CareStatus::Confirmed(when) => (format!("Last confirmed \u{00B7} {when}"),"Manual inspection · Check only when fully cool."),
    };
    let countdown = crate::flow::cleaning_status(snap,&s.experience).map(|st| if st.due { format!("Clean due now — {} dabs since the last clean (every {}).", st.since, st.interval) } else { format!("Next clean in about {} dabs (every {} on your {}).", st.remaining, st.interval, st.family_label) });
    let mut body = col().w_full().min_w(0.).gap(10.)
        .child(label(title,15.,650.,TEXT).w_full().min_w(0.).wrap_anywhere()).child(text(detail));
    if let Some(c) = countdown { body = body.child(text(c)); }
    card(p,"Device care","progress-care-card").child(body
        .child(row().w_full().flex_wrap().child(action(p,"Open device care","progress-open-care")
            .on_press(|s:&mut State,tx:&mut Tx|settings(s,4,tx)))))
}
fn library_card(p: Palette, snap: &Snapshot) -> El {
    let slots = profile_slots(snap).map_or_else(|| "Unavailable".into(),|n|format!("{n}/4"));
    card(p,"Creative tools","progress-library-card").child(col().w_full().min_w(0.).gap(10.)
        .child(col().w_full().gap(6.)
            .child(metric("Local custom curves",custom_curves(snap).to_string(),p))
            .child(metric("Reported profile slots",slots,p)))
        .child(row().w_full().min_w(0.).gap(7.).flex_wrap()
            .child(action(p,"Curve studio","progress-open-curves").on_press(|s:&mut State|s.page(1)))
            .child(action(p,"Profiles","progress-open-profiles").on_press(|s:&mut State|s.page(2)))))
}
fn cosmetic_card(p: Palette, s: &State, snap: &Snapshot) -> El {
    let earned = snap.achievements.iter().filter(|a|a.unlocked).count();
    let creative = snap.achievements.iter().filter(|a|creative_badge(&a.id));
    let (creative_total,creative_earned) = creative.fold((0,0),|(n,e),a|(n+1,e+usize::from(a.unlocked)));
    let extra_looks = crate::unlockables::stored_ids(&s.experience).iter().filter(|id| id.starts_with("look-")).count();
    let collected = crate::studio::rank(earned)+1+extra_looks;
    card(p,"Cosmetic collection","progress-cosmetics-card").child(col().w_full().min_w(0.).gap(10.)
        .child(col().w_full().gap(6.)
            .child(metric("Creative badges",if creative_total == 0 {"Unavailable".into()}else{format!("{creative_earned}/{creative_total}")},p))
            .child(metric("HUD looks available",format!("{collected}/10"),p)))
        .child(row().w_full().flex_wrap().child(action(p,"Customize HUD","progress-open-hud")
            .on_press(|s:&mut State,tx:&mut Tx|crate::settings_nav::show_appearance(s,"personalization",tx)))))
}

/// Uses the same snapshot-only view for both entry points. The containing page
/// owns scrolling, so the Settings card does not introduce nested scroll areas.
pub(crate) fn view(p: Palette, s: &State, snap: &Snapshot, width: f32, in_settings: bool) -> El {
    let actions = [care_card(p,s,snap),library_card(p,snap),cosmetic_card(p,s,snap)];
    let body = if width < 960. || in_settings {
        actions.into_iter().fold(col().w_full().min_w(0.).gap(10.),|r,card|r.child(card))
    } else {
        actions.into_iter().fold(row().w_full().min_w(0.).gap(10.),|r,card|r.child(card))
    };
    let cross_link = if in_settings {
        action(p,"View in Achievements","progress-open-achievements")
            .on_press(|s:&mut State|{s.achievement_progress=true;s.page(5)})
    } else {
        action(p,"Progress settings","progress-open-settings")
            .on_press(|s:&mut State,tx:&mut Tx|settings(s,3,tx))
    };
    let compact = s.experience.setting("progress_compact") == 1;
    let toggle = action(p, if compact { "Full view" } else { "Compact" }, "progress-compact-toggle")
        .on_press(|state: &mut State, tx: &mut Tx| {
            let next = if state.experience.setting("progress_compact") == 1 { 0 } else { 1 };
            state.experience.set("progress_compact", serde_json::json!(next), state.live_launch);
            tx.instant();
        });
    let content = if compact {
        let clean = crate::flow::cleaning_status(snap, &s.experience)
            .map(|st| if st.due { "Clean due now".to_string() } else { format!("Next clean in ~{} dabs", st.remaining) })
            .unwrap_or_else(|| "No clean recorded".into());
        let grade = admitted_grade(latest_trace(snap).and_then(admitted_measurement))
            .map(|g| format!("Thermal {} · {:.1}/100", g.grade, g.total))
            .unwrap_or_else(|| "No thermal grade yet".into());
        panel(p).key("progress-compact").w_full().min_w(0.).radius(12.).padding(14.).gap(6.)
            .child(label(format!("Level {} · {} XP · {} badges · {}", snap.level.level, snap.level.xp_total, snap.achievements.iter().filter(|a| a.unlocked).count(), clean), 13., 600., TEXT).w_full().wrap_anywhere())
            .child(text(grade))
    } else {
        col().w_full().min_w(0.).gap(12.).child(quality_card(p,snap,width)).child(body)
    };
    col().key("progress-v2").w_full().min_w(0.).gap(12.)
        .child(row().key("progress-v2-title").w_full().min_w(0.).justify_between().center_y().flex_wrap()
            .child(label("Overview",18.,650.,TEXT)).child(toggle).child(cross_link))
        .child(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{scoring::{ScoreBreakdown,ThermalLetterGrade},session::SessionRecord,snapshot::DeviceInfo};
    use serde_json::json;

    fn record(id:&str, date:&str, measurement: Option<MeasuredSessionQuality>) -> SessionSummary {
        let mut r=SessionRecord::new(id,date,date);
        r.score=Some(ScoreBreakdown{total:0.,grade:"-".into(),scoring_version:3,measurement,..Default::default()});
        SessionSummary::from(&r)
    }
    #[test]
    fn latest_new_trace_never_falls_back_to_old_grade_or_zero() {
        let mut snap=Snapshot::default();
        let measured=MeasuredSessionQuality{valid_samples:12,thermal_grade:Some(ThermalGrade{total:100.,grade:ThermalLetterGrade::SPlus}),coverage_pct:Some(100.),..Default::default()};
        let older=record("old","2025-01-01T00:00:00Z",Some(measured));
        let newer=record("new","2025-01-02T00:00:00Z",None);
        snap.sessions=vec![older,newer];
        let latest=latest_trace(&snap).unwrap();
        assert_eq!(latest.id,"new");
        assert!(admitted_grade(latest.measurement).is_none());
        assert_eq!(percent(None),"Unavailable");
        assert_eq!(percent(Some(f64::NAN)),"Unavailable");
        assert_eq!(temp_delta(Some(-1.)),"Unavailable");
        assert_eq!(admitted_grade(Some(measured)).unwrap().grade,ThermalLetterGrade::SPlus);
        let mut invalid=measured; invalid.thermal_grade=Some(ThermalGrade{total:98.,grade:ThermalLetterGrade::SPlus});
        assert!(admitted_grade(Some(invalid)).is_none());
        let mut future=record("future","2025-01-03T00:00:00Z",Some(measured)); future.scoring_version=4;
        assert!(admitted_measurement(&future).is_none());
    }
    #[test]
    fn care_status_requires_exact_real_device_profile() {
        let mut snap=Snapshot::default();
        let mut x=Experience::default();
        x.key="device:old".into(); x.prefs=json!({"device:old":{"service_log":[{"at":"2025-01-01 10:00"}]}});
        assert_eq!(care_status(&snap,&x),CareStatus::Disconnected);
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(DeviceInfo{serial:"current".into(),is_demo:false,..Default::default()});
        assert_eq!(care_status(&snap,&x),CareStatus::AwaitingDeviceProfile);
        x.key="device:current".into();
        assert_eq!(care_status(&snap,&x),CareStatus::NotRecorded);
        x.prefs["device:current"]=json!({"service_log":[{"at":"2025-01-01 10:00"}]});
        assert!(matches!(care_status(&snap,&x),CareStatus::Confirmed(_)));
        snap.device.as_mut().unwrap().is_demo=true;
        assert_eq!(care_status(&snap,&x),CareStatus::Disconnected);
    }
    #[test]
    fn creative_goals_never_include_heating_or_duration_milestones() {
        for id in ["first_dab","century","streak_7","marathon","quick_rip","s_plus","full_extraction","governor","curve_wizard","lantern_hour","daily_ritual"] {
            assert!(!creative_badge(id),"{id} must be archived");
        }
        for id in ["architect","collector","ambassador","remix","tinkerer","light_show"] {assert!(creative_badge(id));}
    }
    #[test]
    fn progress_subtab_and_settings_route_work_at_narrow_and_wide_sizes() {
        use rune::Runtime;
        for size in [(820.,720.),(1440.,900.)] {
            let mut state=State::from_preview_snapshot(Snapshot::default());
            state.page(5);
            let mut rt=Runtime::new(state,crate::view,size,rune::Env::new(true,1.));
            rt.frame(0.);
            rt.click("achievements-tab-progress"); rt.frame(0.);
            assert!(rt.state.achievement_progress);
            assert!(rt.find("progress-v2-title").is_some());
            rt.click("progress-open-settings"); rt.frame(0.);
            assert_eq!(rt.state.page,6);
            assert_eq!(rt.state.experience.section,Some(3));
            assert!(rt.find("progress-v2-title").is_some());
            rt.click("progress-open-achievements"); rt.frame(0.);
            assert_eq!(rt.state.page,5);
            assert!(rt.state.achievement_progress);
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }
}
