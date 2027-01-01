use super::*;
use dewpoint_core::{achievements, snapshot::Snapshot};
use rune::Runtime;
use serde_json::json;

fn preview(s: State, size:(f32,f32))->Runtime<State>{
    let mut rt=Runtime::new(s,view,size,rune::Env::new(true,1.));
    rt.frame(0.);
    rt
}
fn click(rt:&mut Runtime<State>, key:&str){
    let (x,y)=rt.find(key).unwrap_or_else(||panic!("{key}"));
    rt.pointer_down(x,y);
    rt.pointer_up(x,y);
    rt.frame(0.1);
}
#[test]
fn earned_library_survives_relaunch_without_a_modal(){
    let mut snap=Snapshot::default();
    snap.level=achievements::level_for(1604);
    for _ in 0..2 {
        let mut s=State::from_preview_snapshot(snap.clone());
        s.experience.key="default".into();
        s.evaluate_popups();
        assert!(unlockables::theme_unlocked(&s.experience,16));
        assert!(s.unlock_queue.is_empty(),"{} prior rewards queued",s.unlock_queue.len());
    }
}
#[test]
fn five_across_uses_five_equal_cells(){
    let mut snap=Snapshot::default();
    snap.achievements=achievements::views(&Default::default(),&Default::default());
    for badge in &mut snap.achievements {badge.unlocked=true;}
    let keys:Vec<_>=snap.achievements.iter().filter(|a|a.category==achievements::Category::Sessions).take(5).map(|a| format!("achievement-{}",a.id)).collect();
    assert_eq!(keys.len(),5);
    for size in [(1280.,790.),(1080.,700.),(720.,520.)]{
    let mut s=State::from_preview_snapshot(snap.clone());
    s.page(5);
    s.experience.begin_layout();
    s.experience.preview_layout("award_layout",json!(4));
    let rt=preview(s,size);
    let elements=rt.elements();
    let rects=keys.iter().map(|k|elements.iter().find(|e|e.key.as_ref()==Some(k)).unwrap().rect).collect::<Vec<_>>();
    assert!(rects.iter().all(|r|(r[1]-rects[0][1]).abs()<1. && (r[2]-rects[0][2]).abs()<2.),"{rects:?}");
    }
}
#[test]
fn tiled_profiles_switch_one_local_editor(){
    for size in [(800.,600.),(1280.,790.)] {
        let mut s=State::default();s.page(2);
        s.experience.set("profile_layout",json!(2),false);
        let mut rt=preview(s,size);
        for slot in 0..4{
            let key=format!("profile-tile-{slot}");
            let (x,y)=rt.find(&key).expect("all four tiles visible");
            assert!(x<size.0 && y<size.1);
        }
        click(&mut rt,"profile-tile-3");
        assert!(rt.find("profile-editor-3").is_some());
        assert!(rt.find("profile-editor-0").is_none());
        rt.key(rune::KeyEvent{key:rune::Key::Left,mods:rune::Mods::NONE});
        rt.frame(0.2);
        assert!(rt.find("profile-editor-2").is_some());
        assert!(rt.find("profile-focus-2").is_none());
        click(&mut rt,"profile-2-Temperature-plus");
        let key=chrono::Local::now().date_naive().to_string();
        assert_eq!(rt.state.experience.prefs["default"]["challenge_days"][key]["draft"],true);
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
}
#[test]
fn challenges_live_outside_settings(){
    let mut s=State::default();s.page(6);
    let mut rt=preview(s,(1280.,790.));
    assert!(rt.find("tools-2").is_none() && rt.find("tools-3").is_none());
    click(&mut rt,"sidebar-challenges");
    for key in ["challenge-daily","challenge-weekly","challenge-monthly"]{
        assert!(rt.find(key).is_some(),"{key}");
    }
    assert_eq!(rt.state.bridge.pending_count(),0);
}

fn connected()->State{
    use dewpoint_core::snapshot::{ConnStatus,DeviceInfo};
    let mut snap=Snapshot::default();
    snap.connection.status=ConnStatus::Connected;
    snap.device=Some(DeviceInfo{serial:"TEST".into(),dabs_total:42,is_demo:false,..Default::default()});
    let mut s=State::from_preview_snapshot(snap);s.page(0);
    s.experience.key="device:TEST".into();
    s
}

fn idle_reading(sequence: u64, ms: u64) -> Snapshot {
    let mut snap = (*connected().bridge.snapshot()).clone();
    snap.live.state = dewpoint_core::fields::OpState::Idle;
    snap.live.stale = false;
    snap.live.temp_f = 75.;
    snap.live.updated_ms = ms;
    snap.live.temp_display_epoch = Some(1);
    snap.live.temp_display_sequence = Some(sequence);
    snap.live.temp_cadence = Some(dewpoint_core::snapshot::TemperatureCadence {
        received_unix_ms: ms, sample_interval_ms: Some(500),
        temp_request_ms: 1, read_batch_ms: 2, poll_cycle_ms: Some(3),
    });
    snap
}

#[test]
fn idle_repeated_readings_reach_every_page_without_rebuilding_it() {
    for page in 0..8 {
        let now = physical_control_render::now_ms();
        let mut s = State::from_preview_snapshot(idle_reading(1, now - 500));
        s.page(page);
        let mut rt = preview(s, (720., 520.));
        let next = idle_reading(2, now);
        rt.state.bridge = ui_backend::UiBackend::preview_with_snapshot(next.clone());
        assert!(!rt.state.refresh(), "page {page}");
        assert_eq!(*rt.state.last_snapshot, next);
        let mut battery = next;
        battery.live.battery_pct += 1.;
        rt.state.bridge = ui_backend::UiBackend::preview_with_snapshot(battery);
        assert!(rt.state.refresh(), "page {page} missed a battery change");
    }
}

#[test]
fn idle_refresh_preserves_visible_timing_and_device_transitions() {
    let now = physical_control_render::now_ms();
    let check = |edit: fn(&mut State, &mut Snapshot)| {
        let mut s = State::from_preview_snapshot(idle_reading(1, now - 500));
        s.page(6);
        let mut next = idle_reading(2, now);
        edit(&mut s, &mut next);
        s.bridge = ui_backend::UiBackend::preview_with_snapshot(next);
        assert!(s.refresh());
    };
    check(|s, _| s.experience.section = Some(settings_nav::DIAGNOSTICS));
    check(|s, _| {
        s.experience.section = Some(4);
        s.experience.settings_expanded.insert("device-history");
    });
    check(|_, n| n.live.stale = true);
    check(|s, n| { s.page(0); n.live.temp_f += 1.; });
    check(|_, n| n.live.heating = true);
    check(|_, n| n.live.temp_display_epoch = Some(2));
    check(|_, n| n.live.updated_ms = 0);
    check(|_, n| n.device = None);
    check(|_, n| n.connection.status = dewpoint_core::snapshot::ConnStatus::Disconnected);
}

#[test]
fn idle_live_controls_refresh_before_the_render_guard_expires() {
    let now = physical_control_render::now_ms();
    for page in [0, 1] {
        let mut s = State::from_preview_snapshot(idle_reading(1, now - control_intents::MAX_TELEMETRY_AGE_MS / 2));
        s.page(page);
        s.live_launch = true;
        s.bridge = ui_backend::UiBackend::preview_with_snapshot(idle_reading(2, now));
        assert!(s.refresh());
    }
}

#[test]
fn idle_carta_age_updates_only_rebuild_visible_sample_ages() {
    for page in 0..8 {
        let mut snap = synthetic_fixture();
        let mut s = State::from_preview_snapshot(snap.clone());
        s.page(page);
        snap.carta.as_mut().unwrap().sample.as_mut().unwrap().age_ms = 500;
        s.bridge = ui_backend::UiBackend::preview_with_snapshot(snap.clone());
        assert_eq!(s.refresh(), matches!(page, 2 | 6), "page {page}");
        snap.carta.as_mut().unwrap().stale = true;
        s.bridge = ui_backend::UiBackend::preview_with_snapshot(snap);
        assert!(s.refresh());
    }
}

#[test]
fn idle_sensor_drift_keeps_the_latest_reading_for_navigation() {
    for page in 0..8 {
        let now = physical_control_render::now_ms();
        let mut s = State::from_preview_snapshot(idle_reading(1, now - 500));
        s.page(page);
        let mut next = idle_reading(2, now);
        next.live.temp_f += 0.1;
        next.live.batt_volt += 0.01;
        s.bridge = ui_backend::UiBackend::preview_with_snapshot(next.clone());
        assert_eq!(s.refresh(), matches!(page, 0 | 1), "page {page}");
        assert_eq!(*s.last_snapshot, next);
        next.live.temp_f = 0.;
        s.bridge = ui_backend::UiBackend::preview_with_snapshot(next);
        assert!(s.refresh());
    }
}

#[test]
fn idle_lighting_preview_plays_then_rests_and_restarts_for_a_new_effect() {
    let mut s = State::default();
    s.page(3);
    let mut rt = preview(s, (1440., 2400.));
    for id in ["aurora", "tide"] {
        click(&mut rt, &format!("lantern-effect-{id}"));
        for _ in 0..10 { rt.step_headless(0.1); }
        assert!(rt.step_headless(0.1));
        for _ in 0..100 { rt.step_headless(0.1); }
        assert!(!rt.step_headless(0.1), "{id} kept rendering");
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
#[test]
fn care_logs_once_and_deck_cards_move_hide_and_restore(){
    let mut rt=preview(connected(),(1320.,1250.));
    click(&mut rt,"dashboard-log-clean");
    assert_eq!(rt.state.experience.profile()["service"],42);
    assert_eq!(rt.state.experience.profile()["service_log"].as_array().unwrap().len(),1);
    rt.update(|s,_|s.experience.begin_layout());
    rt.frame(0.5);
    click(&mut rt,"dashboard-up-5");
    assert_eq!(studio::order(&rt.state.experience),[0,1,2,3,5,4]);
    click(&mut rt,"dashboard-hide-4");
    assert_eq!(rt.state.experience.setting("care_size"),3);
    click(&mut rt,"show-care_size");
    assert_eq!(rt.state.experience.setting("care_size"),0);
    click(&mut rt,"dashboard-resize-5");
    assert_eq!(rt.state.experience.setting("heat_size"),1);
    assert_eq!(rt.state.bridge.pending_count(),0);
}
#[test]
fn card_designer_has_a_visual_preview_and_direct_sizes(){
    use dewpoint_core::session::SessionRecord;
    let record=SessionRecord::new("test","2026-12-16T11:15:00Z","2026-12-16T11:16:00Z");
    let mut snap=Snapshot::default();
    snap.sessions.push((&record).into());
    let mut s=State::from_preview_snapshot(snap);
    s.selected_session=Some(record.id.clone());
    s.selected_session_detail=Some(record);
    s.page(4);
    let mut rt=preview(s,(1280.,900.));
    click(&mut rt,"history-make-card");
    assert_eq!(rt.state.experience.section,Some(1));
    click(&mut rt,"experience-share_size-1");
    assert_eq!(rt.state.experience.setting("share_size"),1);
    assert!(rt.find("session-card-preview").is_some());
    click(&mut rt,"share-preview");
    assert!(rt.find("share-save-png").is_some());
    assert!(rt.find("share-save-svg").is_some());
    click(&mut rt,"experience-share_size-2");
    assert!(rt.find("share-save-png").is_none());
    assert_eq!(rt.state.bridge.pending_count(),0);
}

#[test]
fn new_rewards_appear_once_across_real_preference_reloads(){
    const VAR:&str="DEWPOINT_REWARD_TEST_PATH";
    if let Some(path)=std::env::var_os(VAR){
        assert_eq!(dewpoint_core::store::data_dir(),std::path::PathBuf::from(path));
        let mut snap=Snapshot::default();
        snap.settings.notify_unlocks=true;
        snap.achievements=achievements::views(&Default::default(),&Default::default());
        let mut s=State::from_preview_snapshot(snap.clone());
        s.load_experience();
        assert!(!s.evaluate_popups());
        snap.level=achievements::level_for(1604);
        s.bridge=crate::ui_backend::UiBackend::preview_with_snapshot(snap.clone());
        assert!(s.evaluate_popups());
        assert!(s.unlock_queue.len()>1);
        s.experience.persist().unwrap();
        let mut rt=preview(s,(960.,720.));
        click(&mut rt,"close-shell-modal");
        assert!(rt.state.unlock_queue.is_empty());
        assert!(!rt.state.evaluate_popups());
        let mut next=State::from_preview_snapshot(snap);
        next.load_experience();
        assert!(unlockables::theme_unlocked(&next.experience,16));
        assert!(!next.evaluate_popups());
        return;
    }
    let path=std::env::temp_dir().join(format!("dewpoint-rewards-{}",std::process::id()));
    std::fs::create_dir(&path).unwrap();
    let result=std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","refresh_tests::new_rewards_appear_once_across_real_preference_reloads"])
        .env(VAR,&path).env("DEWPOINT_DATA_DIR",&path).output().unwrap();
    std::fs::remove_dir_all(path).unwrap();
    assert!(result.status.success(),"{}{}",String::from_utf8_lossy(&result.stdout),String::from_utf8_lossy(&result.stderr));
}

#[test]
fn avatar_choices_have_a_single_visible_selection_and_fit_the_sheet(){
    let mut s=State::default();
    s.overlay(navigation_model::Overlay::Profile);
    let mut rt=preview(s,(1000.,800.));
    click(&mut rt,"avatar-icon-2");
    click(&mut rt,"avatar-color-3");
    assert_eq!(unlockables::profile_u64(&rt.state.experience,"avatar_icon",0),0);
    click(&mut rt,"profile-collection");
    assert!(rt.find("profile-unlocks").is_some());
    click(&mut rt,"profile-edit");
    let elements=rt.elements();
    let rect=|k:&str|elements.iter().find(|e|e.key.as_deref()==Some(k)).unwrap().rect;
    assert!(rect("avatar-icon-11")[0]+34.<=rect("shell-modal-sheet")[0]+rect("shell-modal-sheet")[2]-16.);
    assert_eq!(rect("avatar-icon-0")[1],rect("avatar-icon-11")[1]);
    click(&mut rt,"profile-save");
    assert_eq!(unlockables::profile_u64(&rt.state.experience,"avatar_icon",0),2);
    assert_eq!(unlockables::profile_u64(&rt.state.experience,"avatar_color",0),3);
    rt.update(|s,_|s.overlay(navigation_model::Overlay::Profile));
    rt.frame(0.6);
    click(&mut rt,"avatar-icon-7");
    click(&mut rt,"close-shell-modal");
    assert_eq!(unlockables::profile_u64(&rt.state.experience,"avatar_icon",0),2);
}

#[test]
fn profile_and_challenges_remain_reachable_on_compact_shells() {
    for size in [(720.,520.), (1080.,600.), (1280.,790.)] {
        let mut s=State::default();
        s.page(6);
        let mut rt=preview(s,size);
        for key in ["sidebar-profile", "sidebar-challenges"] {
            let r=rt.elements().into_iter().find(|e|e.key.as_deref()==Some(key)).unwrap().rect;
            assert!(r[0]>=0. && r[1]>=0. && r[0]+r[2]<=size.0 && r[1]+r[3]<=size.1,"{key}: {r:?} at {size:?}");
        }
        click(&mut rt,"sidebar-profile");
        assert_eq!(rt.state.navigation.overlay,navigation_model::Overlay::Profile);
        click(&mut rt,"close-shell-modal");
        click(&mut rt,"sidebar-challenges");
        assert_eq!(rt.state.achievement_tab,bound_pages::achievements::Tab::Challenges);
        assert!(rt.find("challenge-daily").is_some());
        assert_eq!(rt.state.bridge.pending_count(),0);
    }
}

#[test]
fn sidebar_footer_and_idle_badge_use_neutral_transparent_surfaces() {
    use dewpoint_core::{fields::{Family, OpState}, snapshot::{ConnStatus, DeviceInfo}};
    let fixture = || {
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.connection.device_id=Some("glass-fixture".into());
        snap.device=Some(DeviceInfo{name:"Synthetic Peak".into(),serial:"glass-fixture".into(),family:Family::Peak,..Default::default()});
        snap.live.state=OpState::Idle;
        snap.live.updated_ms=physical_control_render::now_ms();
        snap.live.temp_display_epoch=Some(1);
        snap.level=achievements::level_for(1604);
        let mut s=State::from_preview_snapshot(snap);
        s.glass=glass_surface_candidate::Glass::DEFAULT.with_value(1,0);
        s.page(0);
        s
    };
    let read=|rt: &Runtime<State>,key:&str|rt.elements().into_iter().find(|e|e.key.as_deref()==Some(key)).unwrap();
    let neutral=|fill:Color|(fill.r-fill.g).abs()<0.005&&(fill.g-fill.b).abs()<0.005;
    let mut rt=preview(fixture(),(1180.,780.));
    let rest=read(&rt,"sidebar-profile");
    let version=read(&rt,"sidebar-build-version");
    assert!(rest.radius>=8. && rest.focusable && rest.fill.a<0.001,"{rest:?}");
    assert!(!version.focusable && version.fill.a<0.001 && version.rect[1]>=rest.rect[1]+rest.rect[3]-0.1,"{version:?}");
    let badge=read(&rt,"dashboard-session-state");
    assert!(badge.fill.a<0.04 && neutral(badge.fill),"{badge:?}");
    let idle=rt.elements().into_iter().find(|e|e.text.as_deref()==Some("IDLE")).unwrap();
    assert_eq!(idle.text_color,Some(c(0x76d7a3)));
    let (x,y)=rt.find("sidebar-profile").unwrap();
    rt.pointer_move(x,y);
    rt.frame(0.5);
    let hovered=read(&rt,"sidebar-profile");
    assert!(hovered.hover>0.8 && hovered.effective_fill.is_some_and(|f|neutral(f)&&f.a>0.005&&f.a<0.04),"{hovered:?}");
    click(&mut rt,"sidebar-build-version");
    assert_eq!(rt.state.navigation.overlay,navigation_model::Overlay::None);
    click(&mut rt,"sidebar-profile");
    assert_eq!(rt.state.navigation.overlay,navigation_model::Overlay::Profile);
    let mut keyboard=preview(fixture(),(1180.,780.));
    for _ in 1..=30 {
        keyboard.key(rune::KeyEvent{key:rune::Key::Tab,mods:Default::default()});
        keyboard.frame(0.2);
        if read(&keyboard,"sidebar-profile").focused {break;}
    }
    let focused=read(&keyboard,"sidebar-profile");
    assert!(focused.focused && focused.focus_visible && focused.effective_fill.map_or(true,|f|f.a<0.04),"{focused:?}");
}

#[test]
fn ambient_glass_does_not_schedule_frames_while_idle_or_stale() {
    use dewpoint_core::{fields::{Family,OpState},snapshot::{ConnStatus,DeviceInfo}};
    let fixture=|status,stale,motion|{
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.connection.device_id=Some("ambient-fixture".into());
        snap.device=Some(DeviceInfo{name:"Synthetic Peak".into(),serial:"ambient-fixture".into(),family:Family::Peak,..Default::default()});
        snap.live.state=status;
        snap.live.stale=stale;
        snap.live.updated_ms=physical_control_render::now_ms();
        snap.live.temp_display_epoch=Some(1);
        let mut s=State::from_preview_snapshot(snap);
        s.experience.set("ambient",serde_json::json!(1),false);
        s.experience.set("a11y_motion",serde_json::json!(motion),false);
        s.page(0);
        s
    };
    for (state,stale) in [(OpState::Idle,false),(OpState::Preheat,true)] {
        let mut rt=preview(fixture(state,stale,0),(1180.,780.));
        rt.frame(0.5);
        let wash=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("ambient-wash")).unwrap();
        assert!(wash.loop_phase.is_none(),"{wash:?}");
        for _ in 0..20 {assert!(!rt.step_headless(0.05),"ambient-on idle or stale dashboard should be resting");}
    }
    let mut hot=preview(fixture(OpState::Preheat,false,0),(1180.,780.));
    assert!(hot.frame(0.25),"explicit ambient effect should animate during a fresh simulated active state");
    assert!(hot.elements().iter().any(|e|e.key.as_deref()==Some("ambient-wash")&&e.loop_phase.is_some()));
    let mut reduced=preview(fixture(OpState::Preheat,false,1),(1180.,780.));
    reduced.frame(0.5);
    assert!(reduced.find("ambient-wash").is_none(),"reduced motion suppresses the decorative wash");
}

#[test]
fn pending_session_card_export_blocks_update_restart() {
    let mut s=State::default();
    assert!(!s.update_local_work_pending());
    let (_send,receive)=std::sync::mpsc::channel();
    s.experience.card_export=Some(receive);
    assert!(s.update_local_work_pending());
    s.experience.card_export=None;
    assert!(!s.update_local_work_pending());
}

#[test]
fn narrow_layout_editor_keeps_the_header_title_readable() {
    for page in 0..8 {
        let mut s=State::default();
        s.page(page);
        s.experience.begin_layout();
        let rt=preview(s,(720.,520.));
        let title=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("workspace-title")).unwrap();
        assert!(!title.text_cut,"page {page}: {title:?}");
        for key in ["open-native-hud", "header-voice-control"] {
            assert!(rt.find(key).is_some(),"{key} unavailable on page {page}");
        }
    }
}

#[test]
fn default_session_card_controls_are_visible_at_minimum_size(){
    use dewpoint_core::session::SessionRecord;
    let record=SessionRecord::new("small-card","2026-12-16T11:15:00Z","2026-12-16T11:16:00Z");
    let mut snap=Snapshot::default();snap.sessions.push((&record).into());
    let mut s=State::from_preview_snapshot(snap);s.selected_session=Some(record.id.clone());s.selected_session_detail=Some(record);
    s.page(6);s.experience.section=Some(1);
    let mut rt=preview(s,(720.,520.));
    let (x,y)=rt.find("experience-share_size-1").unwrap();
    assert!(x<720. && y<520.,"size controls not visible: {x},{y}");
    click(&mut rt,"experience-share_size-1");
    assert_eq!(rt.state.experience.setting("share_size"),1);
    assert_eq!(rt.state.bridge.pending_count(),0);
}
