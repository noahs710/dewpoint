use super::*;
use rune::{Env, Runtime};

#[test]
fn keyboard_entry_opens_controls_without_enabling_capture() {
    let mut rt = Runtime::new(State::default(), crate::view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, tx| {
        let mut event = rune::KeyEvent { key: rune::Key::Command('m'), mods: Default::default() };
        event.mods.cmd = true;
        event.mods.shift = true;
        assert!(crate::on_key(s, &event, tx));
    });
    rt.frame(0.);
    assert!(rt.find("service-voice-toggle").is_some());
    assert!(rt.state.service_ui.pending_control.is_none());
    assert!(!rt.state.live_launch);
}

fn say(rt: &mut Runtime<State>, phrase: &str) {
    let action = HandsFree::parse(phrase).unwrap();
    rt.update(move |s, tx| {
        s.service_ui.routes.push(VoiceRoute::HandsFree(action.clone()));
        s.poll_service_runtime(tx);
    });
    rt.frame(0.);
}

#[test]
fn compact_hands_free_guide_and_navigation_do_not_start_services() {
    let mut rt = Runtime::new(State::default(), crate::view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    say(&mut rt, "show numbers");
    assert!(rt.find("hands-free-guide").is_some());
    assert_eq!(rt.state.page, 6);
    say(&mut rt, "page eight");
    assert_eq!(rt.state.page, 7);
    say(&mut rt, "go back");
    assert_eq!(rt.state.page, 6);
    say(&mut rt, "open local ai");
    assert_eq!(rt.state.experience.section, Some(crate::settings_nav::VOICE));
    assert_eq!(rt.state.experience.voice_panel, 2);
    say(&mut rt, "find setting gpu");
    assert_eq!(rt.state.experience.voice_panel, 2);
    say(&mut rt, "open connection diagnostics");
    assert_eq!(rt.state.experience.section, Some(crate::settings_nav::DIAGNOSTICS));
    say(&mut rt, "where am i");
    let answer = rt.state.service_ui.voice_route_note.clone().unwrap();
    assert!(answer.contains("Connection diagnostics"));
    say(&mut rt, "repeat that");
    assert_eq!(rt.state.service_ui.voice_route_note.as_ref(), Some(&answer));
    rt.update(|s, tx| {
        s.service_ui.routes.push(VoiceRoute::ReadStatus(VoiceStatusQuery::Session));
        s.poll_service_runtime(tx);
    });
    say(&mut rt, "repeat that");
    assert_eq!(rt.state.service_ui.voice_route_note.as_deref(), Some("No device connected."));
    say(&mut rt, "scroll down");
    say(&mut rt, "scroll to top");
    say(&mut rt, "open spoken replies");
    assert_eq!(rt.state.experience.voice_panel, 1);
    say(&mut rt, "open hands free");
    assert_eq!(rt.state.experience.voice_panel, 0);
    assert!(rt.state.ai.is_none());
    assert_eq!(rt.state.bridge.pending_count(), 0);
    assert!(rt.state.service_ui.pending_control.is_none());
}

#[test]
fn paused_mode_blocks_navigation_until_resume_and_repeat_never_replays_actions() {
    let mut rt = Runtime::new(State::default(), crate::view, (1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    let initial = rt.state.page;
    say(&mut rt, "pause hands free");
    say(&mut rt, "page three");
    assert_eq!(rt.state.page, initial);
    say(&mut rt, "resume hands free");
    say(&mut rt, "page three");
    say(&mut rt, "next page");
    say(&mut rt, "repeat that");
    assert_eq!(rt.state.page, 3);
    say(&mut rt, "previous page");
    assert_eq!(rt.state.page, 2);
    rt.update(|s, _| s.overlay(Overlay::Shortcuts));
    say(&mut rt, "cancel");
    assert_eq!(rt.state.navigation.overlay, Overlay::None);
    assert_eq!(rt.state.bridge.pending_count(), 0);
}


#[test]
fn back_restores_settings_subsection_instead_of_toggling_pages() {
    let mut rt = Runtime::new(State::default(), crate::view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    say(&mut rt, "page three");
    say(&mut rt, "open local ai");
    say(&mut rt, "open spoken replies");
    say(&mut rt, "what can i say");
    assert_eq!(rt.state.experience.voice_panel, 3);
    say(&mut rt, "go back");
    assert_eq!(rt.state.experience.voice_panel, 1);
    say(&mut rt, "go back");
    assert_eq!(rt.state.experience.voice_panel, 2);
    say(&mut rt, "go back");
    assert_eq!(rt.state.page, 2);
    assert_eq!(rt.state.bridge.pending_count(), 0);
}

#[test]
fn voice_scroll_targets_the_actual_recent_history_and_settings_viewports() {
    let mut rt = Runtime::new(State::default(), crate::view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    say(&mut rt, "show numbers");
    say(&mut rt, "scroll to bottom");
    let scrolled = rt.scroll_offset_f64("settings-page").expect("settings scroll viewport visible").1;
    assert!(scrolled > 0., "guide should genuinely scroll in a compact viewport: {scrolled}");
    say(&mut rt, "scroll to top");
    assert!(rt.scroll_offset_f64("settings-page").unwrap().1.abs() < 1.);
    say(&mut rt, "page five");
    rt.update(|s, _| s.experience.lab.tab = crate::intelligence::Tab::Recent);
    rt.frame(0.);
    assert!(rt.find("history-page").is_some());
    assert!(rt.find("lab-body").is_none());
    say(&mut rt, "scroll to bottom");
    assert!(rt.scroll_offset_f64("history-page").is_some());
    assert_eq!(rt.state.bridge.pending_count(), 0);
}

#[test]
fn repeat_only_replays_a_bounded_readback_and_never_requeries() {
    let mut rt = Runtime::new(State::default(), crate::view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, _| s.remember_and_speak("Earlier result from a previous observation", Some("Earlier safe reply".into())));
    say(&mut rt, "repeat that");
    assert_eq!(rt.state.service_ui.voice_route_note.as_deref(), Some("Earlier result from a previous observation"));
    assert_eq!(rt.state.service_ui.navigator.reply.as_ref().unwrap().spoken.as_deref(), Some("Earlier safe reply"));
    rt.update(|s, _| s.remember_and_speak(&"x".repeat(241), None));
    say(&mut rt, "repeat that");
    assert_eq!(rt.state.service_ui.voice_route_note.as_deref(), Some("No previous spoken reply."));
    assert_eq!(rt.state.bridge.pending_count(), 0);
}


#[test]
fn workspace_voice_result_is_accessible_without_opening_hud() {
    let now = Instant::now();
    let mut state = State::default();
    state.experience.set("a11y_captions", serde_json::json!(0), false);
    let voice = dewpoint_voice::VoiceStatus {
        state: dewpoint_voice::VoiceState::Listening,
        detail: "synthetic".into(), last_phrase: None, last_phrase_seq: 0,
        last_command: None, last_command_at: None, input_level: 0., engine: "fixture".into(),
        partial_phrase: None, wake_enabled: true, wake_word: "puffco".into(),
        phrase_window_ms: 4_000, wake_armed: false, wake_armed_remaining_ms: 0,
    };
    state.hud_subtitle.observe_voice(Some(7), Some(&voice), now);
    state.hud_subtitle.set_voice_result(7, "A synthetic local voice result.", now);
    let mut rt = Runtime::new(state, crate::view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    assert!(!rt.state.hud_lifecycle.wants_open());
    assert!(rt.find("workspace-voice-result").is_some());
    rt.update(|s, _| s.experience.set("a11y_captions", serde_json::json!(1), false));
    rt.frame(0.);
    assert!(rt.find("workspace-voice-result").is_none());
    assert_eq!(rt.state.bridge.pending_count(), 0);
}


#[test]
fn voice_local_settings_and_progress_use_real_ui_routes_without_device_dispatch() {
    // Emulate the disconnected preference owner initialized by load/observe in
    // the real app. The routing fixture does not run the normal Experience poll.
    let mut state=State::default();
    state.experience.key="default".into();
    state.experience.prefs=serde_json::json!({"default":{}});
    let mut rt=Runtime::new(state,crate::view,(1280.,800.),Env::new(true,1.));
    rt.frame(0.);
    let page=rt.state.page;
    say(&mut rt,"set workspace scale to 125 percent");
    assert_eq!(rt.state.experience.workspace_scale_percent(),125);
    assert_eq!(rt.state.page,page);
    say(&mut rt,"set workspace scale to 100 percent");
    say(&mut rt,"read workspace scale");
    assert!(rt.state.service_ui.voice_route_note.as_deref().unwrap().contains("100%"));
    say(&mut rt,"open progress");
    assert_eq!(rt.state.page,5);
    assert_eq!(rt.state.achievement_tab,crate::bound_pages::achievements::Tab::Progress);
    assert!(rt.find("progress-v2").is_some());
    say(&mut rt,"scroll down");
    say(&mut rt,"go back");
    assert_eq!(rt.state.page,page);
    assert_eq!(rt.state.bridge.pending_count(),0);
    assert!(rt.state.service_ui.pending_control.is_none());
}

#[test]
fn guide_previews_natural_requests_from_the_keyboard_without_running_them() {
    for size in [(720., 520.), (1280., 800.)] {
        let mut rt = Runtime::new(State::default(), crate::view, size, Env::new(true, 1.));
        rt.frame(0.);
        say(&mut rt, "show numbers");
        assert!(rt.find("voice-try").is_some());
        rt.click("voice-try");
        rt.ime(rune::Ime::Commit("Puffco, take me home".into()));
        rt.frame(0.1);
        let result = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("voice-try-result")).unwrap();
        let text = result.text.unwrap();
        assert!(text.contains("Home") && !text.contains("OpenTab"), "{text}");
        assert!(result.rect[2] > 100. && result.rect[0] + result.rect[2] <= size.0 + 1.);
        assert_eq!(rt.state.page, 6);
        rt.click("voice-try-clear");
        rt.frame(0.2);
        rt.click("voice-try");
        rt.ime(rune::Ime::Commit("Puffco start a dab".into()));
        rt.frame(0.3);
        let text = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("voice-try-result")).unwrap().text.unwrap();
        assert!(text.contains("Start session") && text.contains("practice"), "{text}");
        assert_eq!(rt.state.page, 6);
        assert!(rt.state.service_ui.pending_control.is_none() && rt.state.ai.is_none());
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
