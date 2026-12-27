#[path = "binding_drafts/achievements.rs"]
pub mod achievements;
#[path = "binding_drafts/curves.rs"]
pub mod curves;
#[path = "binding_drafts/dashboard.rs"]
pub mod dashboard;
#[path = "binding_drafts/history.rs"]
pub mod history;
#[path = "live_binding_candidates/lantern.rs"]
pub mod lantern;
#[path = "live_binding_candidates/profiles.rs"]
pub mod profiles;
#[path = "binding_drafts/settings.rs"]
pub mod settings;

/// Keep page-level hit targets on the same interaction palette as the native shell.
pub(crate) trait PageFeedback {
    fn with_feedback(self, accent: u32, enabled: bool) -> Self;
}
impl PageFeedback for rune::El {
    fn with_feedback(self, accent: u32, enabled: bool) -> Self {
        crate::interactive_feedback(self, accent, enabled)
    }
}
#[cfg(test)]
mod feedback_tests {
    use crate::State;
    use rune::{Color, Env, Runtime};

    fn surface(rt: &Runtime<State>, key: &str) -> (Option<Color>, Option<Color>, bool) {
        let e = rt.elements().into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing surface {key}"));
        (e.effective_fill, e.border_color, e.disabled)
    }

    #[test]
    fn page_feedback_tracks_actual_pointer_and_local_selection_without_writes() {
        let mut state = State::default();
        state.page(4);
        let mut rt = Runtime::new(state, crate::view, (1440.0, 900.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let key = "history-filter-curve";
        let (x, y) = rt.find(key).expect("history Curve filter");
        let rest = surface(&rt, key);
        assert!(!rest.2);

        rt.pointer_move(x, y);
        rt.frame(0.15);
        rt.frame(0.55);
        let hover = surface(&rt, key);
        assert_ne!(hover, rest, "pointer hover must visibly change the actual surface");
        rt.pointer_down(x, y);
        rt.frame(0.7);
        rt.frame(0.95);
        let down = surface(&rt, key);
        assert_ne!(down, hover, "held pointer must have distinct press paint");
        rt.pointer_up(x, y);
        rt.pointer_move(0., 0.);
        rt.frame(1.1);
        rt.frame(1.6);
        assert_eq!(rt.state.history_filter, crate::read_views::SessionFilter::Curve);
        assert_ne!(surface(&rt, key), rest, "selected filter stays visually distinct after pointer leaves");
        assert_eq!(rt.state.bridge.pending_count(), 0, "selecting a local filter never requests a write");

        let disabled = "history-export";
        let (x, y) = rt.find(disabled).expect("disabled preview export");
        let disabled_rest = surface(&rt, disabled);
        assert!(disabled_rest.2);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.8);
        rt.frame(2.2);
        assert_eq!(surface(&rt, disabled), disabled_rest, "disabled control must not show enabled press paint");
        rt.pointer_up(x,y);
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }

    #[test]
    fn lantern_schedule_toggle_paints_draft_without_claiming_device_state() {
        let snap = dewpoint_core::snapshot::Snapshot::default();
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(3);
        let mut rt = Runtime::new(state, crate::view, (1440.0, 4200.0), Env::new(true, 1.0));
        rt.frame(0.0);
        let key = "schedule-toggle";
        let rest = surface(&rt, key);
        let before = rt.state.lantern_model.schedule().enabled;
        rt.click(key);
        rt.pointer_move(0., 0.);
        rt.frame(1.0);
        rt.frame(1.5);
        assert_ne!(rt.state.lantern_model.schedule().enabled, before);
        assert_ne!(surface(&rt, key), rest, "draft toggle must visibly change its resting surface");
        assert!(rt.state.lantern_model.schedule_dirty());
        assert_eq!(*rt.state.bridge.snapshot(), snap, "draft never alters the confirmed snapshot");
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
