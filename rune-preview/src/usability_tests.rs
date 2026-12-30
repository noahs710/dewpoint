use super::*;
use rune::{Env, Runtime};

#[test]
fn first_look_curve_starters_fit_before_the_first_save() {
    for size in [(720., 520.), (1280., 800.)] {
        let mut state = State::default();
        state.page(0);
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.));
        rt.frame(0.);
        rt.click("landing-feature-1");
        rt.frame(0.3);
        let elements = rt.elements();
        let shapes: Vec<_> = elements.iter().filter(|e| e.key.as_deref()
            .is_some_and(|key| key.starts_with("curve-starter-"))).collect();
        assert_eq!(shapes.len(), 5);
        for shape in shapes {
            assert!(shape.visible[3] >= shape.rect[3] - 1., "clipped {:?} at {size:?}", shape.key);
        }
        rt.click("curve-starter-valley");
        rt.frame(0.5);
        assert_eq!(rt.state.curve_model.draft().unwrap().name, "Valley");
        assert!(rt.find("curve-run").is_none());
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}

#[test]
fn first_look_sample_is_interactive_without_devices_or_records() {
    for (page, size) in [(0, (720., 520.)), (0, (1280., 800.)), (4, (720., 520.))] {
        let mut s = State::default();
        s.page(page);
        let mut rt = Runtime::new(s, view, size, Env::new(true, 1.));
        rt.frame(0.);
        let visible = |rt: &Runtime<State>, key: &str| {
            let el = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key} on page {page} at {size:?}"));
            assert!(el.visible[2] >= el.rect[2] - 1. && el.visible[3] >= el.rect[3] - 1.,
                "{key} is clipped at {size:?} {:?} / {:?}", el.rect, el.visible);
            el
        };
        let play = |rt: &Runtime<State>| visible(rt, "sample-play").label;
        assert_eq!(play(&rt).as_deref(), Some("Play sample replay"));
        rt.click("sample-play");
        rt.frame(0.1);
        assert_eq!(play(&rt).as_deref(), Some("Pause sample replay"));
        let chart = visible(&rt, "sample-timeline");
        let [x, y, w, h] = chart.rect;
        rt.pointer_down(x + 0.8 * w, y + h / 2.);
        let seek = x + 10. + 0.9 * (w - 20.);
        rt.pointer_move(seek, y + h / 2.);
        rt.pointer_up(seek, y + h / 2.);
        rt.frame(0.2);
        assert_eq!(play(&rt).as_deref(), Some("Play sample replay"));
        let value = |rt: &Runtime<State>| visible(rt, "sample-readout").text.unwrap();
        assert!(value(&rt).contains("0:54"), "{}", value(&rt));
        let timeline = visible(&rt, "sample-timeline");
        rt.focus_by_role("slider", timeline.label.as_deref().unwrap());
        for (key, time) in [(rune::Key::Home, "0:00"), (rune::Key::Right, "0:01"),
            (rune::Key::End, "1:00"), (rune::Key::Left, "0:59")] {
            rt.key(rune::KeyEvent { key, mods: rune::Mods::NONE });
            rt.frame(0.3);
            assert!(value(&rt).contains(time));
        }
        rt.click("sample-play");
        rt.frame(0.4);
        rt.click("nav-curves");
        rt.frame(0.5);
        rt.click("nav-dashboard");
        rt.frame(0.6);
        assert_eq!(play(&rt).as_deref(), Some("Play sample replay"));
        assert!(rt.state.bridge.snapshot().sessions.is_empty());
        assert!(rt.state.selected_session.is_none() && rt.state.experience.replay.is_none());
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        assert!(rt.find("physical-start").is_none());
    }
}

#[test]
fn first_look_respects_device_filter_and_opens_the_chosen_session() {
    let mut state = State::default();
    intelligence::fixture(&mut state, intelligence::Tab::Compare);
    state.page(0);
    state.experience.set("history_device", serde_json::json!("Proxy · Synthetic preview"), false);
    let mut rt = Runtime::new(state, view, (1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    rt.click("landing-recent-1");
    rt.frame(0.1);
    assert_eq!(rt.state.selected_session.as_deref(), Some("preview-3"));
    assert_eq!(rt.state.experience.profile()["history_device"], "Proxy · Synthetic preview");
    assert!(rt.find("history-row-preview-3").is_some());
    assert!(rt.find("history-row-preview-0").is_none());
    assert_eq!(rt.state.bridge.pending_count(), 0);
}

#[test]
fn first_look_opens_device_session_beyond_global_history_cap() {
    use dewpoint_core::{fields::Family, session::SessionRecord, snapshot::{SessionSummary, Snapshot}};
    let mut snap = Snapshot::default();
    let make_record = |id: String, family: Family, device_name: &str| {
        let mut r = SessionRecord::new(
            id,
            "2026-12-29T20:00:00-05:00",
            "2026-12-29T20:00:48-05:00",
        );
        r.family = family;
        r.device_name = device_name.into();
        SessionSummary::from(&r)
    };
    snap.sessions = (0..read_views::HISTORY_LIST_LIMIT + 1)
        .map(|i| make_record(format!("other-{i}"), Family::Peak, "Other device"))
        .collect();
    snap.sessions.push(make_record("wanted".into(), Family::Proxy, "Selected device"));
    let key = read_views::history_device_label(snap.sessions.last().unwrap());
    let mut state = State::from_preview_snapshot(snap);
    state.experience.set("history_device", serde_json::json!(key), false);
    state.page(0);
    let mut rt = Runtime::new(state, view, (1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    rt.click("landing-open-latest");
    rt.frame(0.1);
    assert_eq!(rt.state.selected_session.as_deref(), Some("wanted"));
    assert!(rt.find("history-row-wanted").is_some());
    assert!(rt.find("history-row-other-0").is_none());
    assert_eq!(rt.state.bridge.pending_count(), 0);
}

#[test]
fn first_look_returns_to_the_saved_record_without_a_sample() {
    let mut state = State::default();
    intelligence::fixture(&mut state, intelligence::Tab::Compare);
    state.page(0);
    state.history_filter = read_views::SessionFilter::Curve;
    let mut rt = Runtime::new(state, view, (1180., 760.), Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("sample-play").is_none());
    rt.click("landing-open-latest");
    rt.frame(0.1);
    assert_eq!(rt.state.page, 4);
    assert_eq!(rt.state.experience.lab.tab, intelligence::Tab::Recent);
    assert_eq!(rt.state.selected_session.as_deref(), Some("preview-0"));
    assert!(rt.find("history-row-preview-0").is_some());
    assert_eq!(rt.state.bridge.pending_count(), 0);
}

#[test]
fn glass_notices_stay_in_the_top_left_and_dismiss_without_click_through() {
    use action_feedback::{Kind, Notice};
    for size in [(720., 520.), (1180., 760.), (1920., 1080.)] {
        let mut s = State::default();
        s.page(6);
        let mut rt = Runtime::new(s, view, size, Env::new(true, 1.));
        rt.frame(0.);
        for kind in [
            Kind::Confirmed,
            Kind::Accepted,
            Kind::Preview,
            Kind::Pending,
            Kind::Notice,
            Kind::Denied,
        ] {
            rt.update(move |s, _| {
                s.action_feedback.observe(
                    Some(Notice {
                        kind,
                        message: match kind {
                            Kind::Denied => "long text ".repeat(150),
                            Kind::Accepted => "Select slot 3 · unverified".into(),
                            Kind::Confirmed => "Profile saved".into(),
                            Kind::Pending => "Starting session".into(),
                            Kind::Preview => "No changes were made.".into(),
                            Kind::Notice => "Stop unconfirmed. Check device.".into(),
                        },
                        receipt: None,
                    }),
                    0.,
                );
            });
            rt.frame(0.3);
            let elements = rt.elements();
            let card = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("action-feedback-toast"))
                .unwrap();
            let [x, y, w, h] = card.rect;
            assert!(x >= 10. && x <= 24. && y >= 10. && y <= 24. && w <= 228. && h < 225.);
            if kind != Kind::Denied {
                assert!(h <= 64., "short notice is oversized: {size:?} {kind:?} {h}");
            }
            let copy = elements.iter().find(|e| e.key.as_deref() == Some("action-feedback-copy")).unwrap();
            let text = copy.text.as_deref().expect("notice has visible status copy");
            assert!(!matches!(text, "Sent" | "Done" | "Working." | "Dewpoint"));
            if kind == Kind::Accepted {
                assert_eq!(text, "Select slot 3 · unverified");
                assert!(!elements.iter().any(|e| e.text.as_deref() == Some("Check the device to confirm the change.")));
            }
            if size.0 >= 900. {
                let sidebar = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some("sidebar"))
                    .unwrap();
                assert!(x + w <= sidebar.rect[0] + sidebar.rect[2] + 1.);
            }
            let close = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("dismiss-action-feedback"))
                .unwrap();
            assert!(close.visible[2] >= 31. && close.visible[3] >= 31.);
            rt.click("dismiss-action-feedback");
            rt.frame(0.4);
            assert!(rt.state.action_feedback.visible().is_none());
            assert_eq!(rt.state.page, 6);
            assert!(!rt.state.bridge.snapshot().scan.scanning);
            assert_eq!(rt.state.bridge.pending_count(), 0);
        }
    }
}

#[test]
fn toast_paints_above_static_sidebar_and_hovered_active_navigation() {
    use action_feedback::{Kind, Notice};
    for size in [(720., 520.), (1180., 760.)] {
        let mut state = State::default();
        state.page(6);
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.));
        rt.frame(0.);
        rt.update(|s, _| {
            s.action_feedback.observe(Some(Notice { kind: Kind::Confirmed,
                message: "Slot 3 selected".into(), receipt: None }), 0.);
        });
        rt.frame(0.3);
        let (x, y) = rt.find("nav-settings").expect("active navigation lens");
        rt.pointer_move(x, y);
        rt.frame(0.31);
        rt.frame(0.6);
        let els = rt.elements();
        let entry = |key| els.iter().find(|e| e.key.as_deref() == Some(key)).unwrap();
        let toast = entry("action-feedback-toast");
        let sidebar = entry("sidebar");
        let nav = entry("nav-settings");
        assert!((sidebar.scale - 1.).abs() < 0.00001 && (nav.scale - 1.).abs() < 0.00001,
            "passive sidebar and selected navigation stay geometrically stable: {} {}", sidebar.scale, nav.scale);
        let same_rect = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(v, w)| (*v-w).abs() < 2.);
        assert!(rt.drawn_above("sidebar").iter().any(|surface| same_rect(surface.rect, toast.visible)),
            "the sidebar must have the actual toast painted over it");
        assert!(!rt.drawn_above("action-feedback-toast").iter().any(|surface| surface.rect[3] > toast.rect[3] + 40.),
            "no full sidebar or other large surface may obscure the toast");
        let paint_index = |rect| rt.instances().iter().rposition(|instance| same_rect(instance.rect, rect)).unwrap();
        assert!(paint_index(toast.rect) > paint_index(nav.rect), "hovered active navigation must paint below toast");
        rt.click("dismiss-action-feedback");
        assert!(rt.state.action_feedback.visible().is_none());
        assert_eq!(rt.state.page, 6);
    }
}

#[test]
fn compact_workspace_keeps_one_device_action_and_a_legible_header() {
    for size in [
        (720., 520.),
        (820., 560.),
        (900., 600.),
        (1024., 640.),
        (1440., 900.),
    ] {
        let mut rt = Runtime::new(State::default(), view, size, Env::new(true, 1.));
        rt.frame(0.);
        rt.click("nav-curves");
        rt.frame(0.5);
        assert_eq!(rt.state.page, 1);
        assert!(rt.find("open-device-picker-top").is_none());
        let els = rt.elements();
        let action = els
            .iter()
            .find(|e| e.key.as_deref() == Some("open-device-picker"))
            .unwrap();
        assert!(action.visible[3] >= 30.);
        let title = els
            .iter()
            .find(|e| e.key.as_deref() == Some("workspace-title"))
            .unwrap();
        assert!(title.visible[2] >= 144., "{size:?} {:?}", title.visible);
        rt.click("open-device-picker");
        assert_eq!(
            rt.state.navigation.overlay,
            navigation_model::Overlay::DevicePicker
        );
        assert!(!rt.state.bridge.snapshot().scan.scanning);
    }
}

#[test]
fn idle_history_does_not_offer_deletion_or_zero_statistics() {
    let mut s = State::default();
    s.page(4);
    let mut rt = Runtime::new(s, view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("history-delete-selected").is_none());
    assert!(rt.find("history-filter-curve").is_none());
    rt.click("history-open-deck");
    rt.frame(0.4);
    assert_eq!(rt.state.page, 0);
    assert!(rt.find("dashboard-open-device-picker").is_some());
    assert!(rt.find("landing-feature-0").is_none());
    assert_eq!(rt.state.bridge.pending_count(), 0);
}

#[test]
fn hidden_filters_keep_a_visible_count_and_reset_in_one_click() {
    let mut s = State::default();
    intelligence::fixture(&mut s, intelligence::Tab::Library);
    let mut rt = Runtime::new(s, view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("lab-rating").is_none());
    assert!(rt.find("lab-clear").is_none());
    for key in ["lab-filters", "lab-kind", "lab-filters"] {
        rt.click(key);
        rt.frame(0.);
    }
    assert!(rt.find("lab-kind").is_none());
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("Filters · 1"))
    );
    rt.click("lab-clear");
    rt.frame(0.);
    assert!(rt.find("lab-clear").is_none());
    assert!(rt.find("pin-preview-0").is_some());
}

#[test]
fn voice_details_are_opt_in_and_open_without_starting_a_service() {
    let mut rt = Runtime::new(State::default(), view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    rt.click("header-voice-control");
    rt.frame(0.);
    assert!(rt.find("service-mic-enumerate").is_some());
    assert!(rt.find("voice-replies").is_none());
    rt.click("voice-tab-replies");
    rt.frame(0.);
    assert!(rt.find("voice-replies").is_some());
    rt.click("voice-tab-input");
    rt.frame(0.);
    assert!(rt.find("service-voice-toggle").is_some());
    assert!(!rt.state.bridge.service_pending());
}

#[test]
fn reduced_motion_lists_all_models_and_help_preserves_user_preferences() {
    let mut state = State::default();
    state.page(0);
    state
        .experience
        .set("a11y_motion", serde_json::json!(1), false);
    let mut rt = Runtime::new(state, view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    assert!(rt.find("model-window").is_none());
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(
        |t| t.contains("Peak Pro")
            && t.contains("Proxy")
            && t.contains("CARTA 2")
            && t.contains("CARTA Sport")
    )));
    rt.click("pairing-help");
    rt.frame(0.4);
    assert!(rt.find("pairing-steps").is_some());
    assert_eq!(rt.state.experience.setting("a11y_motion"), 1);
    assert_eq!(rt.state.bridge.pending_count(), 0);
    assert!(!rt.state.bridge.snapshot().scan.scanning);
}

#[test]
fn saved_totals_are_opt_in_and_do_not_replace_the_selection() {
    let mut s = State::default();
    intelligence::fixture(&mut s, intelligence::Tab::Recent);
    let mut rt = Runtime::new(s, view, (720., 520.), Env::new(true, 1.));
    rt.frame(0.);
    let before = rt.state.selected_session.clone();
    for shown in [false, true, false] {
        assert_eq!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("Total Sessions")),
            shown
        );
        assert_eq!(rt.state.selected_session, before);
        rt.click("history-totals");
        rt.frame(0.3);
    }
}

#[tokio::test]
async fn external_start_switches_controls_on_the_first_display_sample() {
    use dewpoint_core::{engine::{Engine, Op}, fields::Family, store::Store};
    let engine = Engine::spawn(Store::load_in_memory());
    engine.call(Op::ConnectSimulator { family: Family::Peak }).await.unwrap();
    let mut snapshots = engine.subscribe();
    let idle = tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            let s = snapshots.borrow_and_update().clone();
            if s.live.temp_display_sequence.is_some() && !s.live.heating { break s; }
            snapshots.changed().await.unwrap();
        }
    }).await.unwrap();
    let mut samples = engine.subscribe_display_temperature();
    samples.borrow_and_update();
    engine.call(Op::Start { slot: Some(0) }).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(4), samples.changed()).await.unwrap().unwrap();
    let display = *samples.borrow_and_update();
    let now = std::time::Instant::now();
    let deck = dashboard_view_model::DeckView::from_snapshot(&idle, &display, now);
    assert!(deck.displayed_temperature().is_some());
    let hud = hud_view::HudModel::from_snapshot(THEMES[0], &idle, &display, now);
    let mut rt = Runtime::new((idle.clone(),deck), |(snap,deck), _| {
        bound_pages::dashboard::view(THEMES[0], snap, deck, None, (980.,800.), &Default::default(), false)
    }, (980., 800.), Env::new(true,1.));
    rt.frame(0.);
    let shown = |key| rt.elements().iter().any(|e| e.key.as_deref() == Some(key));
    assert!(shown("physical-stop"));
    assert!(!shown("physical-start"), "Start stayed on the deck as the dial changed");
    assert!(hud.hot, "HUD stayed idle as the dial changed");
    assert!(!idle.live.heating);
    engine.call(Op::Stop).await.unwrap();
}
#[test]
fn command_toast_covers_the_first_frame_and_does_not_return_after_dismissal() {
    for op in [dewpoint_core::engine::Op::Start {slot: Some(0)}, dewpoint_core::engine::Op::Boost, dewpoint_core::engine::Op::Stop] {
        let mut s = State::default();
        let id = s.bridge.dispatch(op).unwrap();
        let mut rt = Runtime::new(s, view, (1180.,760.), Env::new(true,1.));
        rt.update(|s,tx| {s.poll_action_feedback(0.,tx);});
        rt.frame(0.);
        let pending = rt.state.action_feedback.visible().expect("immediate pending");
        assert_eq!(pending.kind,action_feedback::Kind::Pending);
        assert_eq!(pending.receipt,Some(id));
        assert!(rt.find("action-progress").is_some());
        rt.state.action_feedback.dismiss();
        rt.update(|s,tx| {s.refresh(); s.poll_action_feedback(0.1,tx);});
        rt.frame(0.1);
        assert!(rt.state.action_feedback.visible().is_none());
    }
}
