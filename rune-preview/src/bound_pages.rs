pub mod achievements;
pub mod curves;
pub mod dashboard;
pub(crate) mod first_look;
pub mod history;
pub mod lantern;
pub mod profiles;
pub(crate) mod progress;
pub mod settings;

/// Keep page-level hit targets on the same interaction palette as the native shell.
pub(crate) trait PageFeedback {
    fn with_feedback(self, accent: u32, enabled: bool) -> Self;
    fn with_slider_feedback(self, accent: u32, enabled: bool) -> Self;
}
impl PageFeedback for rune::El {
    fn with_feedback(self, accent: u32, enabled: bool) -> Self {
        crate::interactive_feedback(self, accent, enabled)
    }

    /// Faint glass capsule rather than a button-sized color overlay. Preserve
    /// the wide drag target, its coordinate space, and thumb/track contrast.
    fn with_slider_feedback(self, accent: u32, enabled: bool) -> Self {
        if !enabled {
            return self;
        }
        let pearl = crate::mix(accent, 0xffffff, 0.40);
        self.radius(13.)
            .cursor(rune::Cursor::Pointer)
            .no_window_drag()
            .hover_fill(crate::ca(pearl, 0.045))
            .press_fill(crate::ca(pearl, 0.08))
            .focus_fill(crate::ca(pearl, 0.035))
            .focus_ring(1.5, 1., crate::ca(pearl, 0.90))
            .focus_ring_radius(14.)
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
        crate::intelligence::fixture(&mut state,crate::intelligence::Tab::Recent);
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


#[cfg(test)]
mod glass_slider_feedback_tests {
    use super::PageFeedback;
    use rune::{Color, Cx, Drag, El, Env, Runtime, Tx, col, el};

    #[derive(Default)]
    struct Fixture { fraction: f32 }

    fn view(_: &Fixture, _: &mut Cx<Fixture>) -> El {
        col().gap(8.)
            .child(el().key("slider").role("slider").label("Test slider")
                .focusable(true).size(200., 26.).fill(Color::TRANSPARENT)
                .with_slider_feedback(0xc8e95d, true)
                .on_drag(|state: &mut Fixture, d: &mut Drag, tx: &mut Tx| {
                    if !d.cancelled() && d.w > 0. {
                        state.fraction = (d.x / d.w).clamp(0., 1.);
                        tx.instant();
                    }
                }))
            .child(el().key("disabled-slider").role("slider").label("Disabled slider")
                .disabled(true).size(200., 26.).fill(Color::TRANSPARENT)
                .with_slider_feedback(0xc8e95d, false))
    }

    #[test]
    fn glass_slider_feedback_keeps_geometry_and_restrained_hover() {
        let mut rt = Runtime::new(Fixture::default(), view, (320., 100.), Env::new(true, 1.));
        let get = |rt: &Runtime<Fixture>, key| rt.elements().into_iter()
            .find(|e| e.key.as_deref() == Some(key)).unwrap();
        let alpha = |e: &rune::ElementInfo| e.effective_fill.map_or(0., |c| c.a);
        rt.frame(0.);
        let rest = get(&rt, "slider");
        assert_eq!(rest.role, "slider");
        assert_eq!(rest.accessible_name.as_deref(), Some("Test slider"));
        assert!(rest.radius >= 12. && alpha(&rest) <= 0.001);
        let [x, y, w, h] = rest.rect;
        let cy = y + h / 2.;
        rt.pointer_move(x + w * 0.25, cy);
        rt.frame(0.25);
        let hover = get(&rt, "slider");
        assert!(alpha(&hover) >= 0.02 && alpha(&hover) <= 0.055);
        assert_eq!(hover.rect, rest.rect);
        assert_eq!(hover.radius, rest.radius);
        rt.pointer_down(x + w * 0.25, cy);
        rt.frame(0.5);
        let press = get(&rt, "slider");
        assert!(alpha(&press) > alpha(&hover) && alpha(&press) <= 0.09);
        assert_eq!(press.rect, rest.rect);
        rt.pointer_move(x + w * 0.75, cy);
        rt.pointer_up(x + w * 0.75, cy);
        rt.frame(0.75);
        assert!((rt.state.fraction - 0.75).abs() < 0.01);
        let (dx, dy) = rt.find("disabled-slider").unwrap();
        let disabled = get(&rt, "disabled-slider");
        rt.pointer_move(dx, dy);
        rt.pointer_down(dx, dy);
        rt.frame(1.0);
        assert_eq!(get(&rt, "disabled-slider").effective_fill, disabled.effective_fill);
        rt.pointer_up(dx, dy);
    }

    #[test]
    fn glass_slider_retains_keyboard_focus_visibility() {
        let mut rt = Runtime::new(Fixture::default(), view, (320., 100.), Env::new(true, 1.));
        rt.frame(0.);
        rt.key(rune::KeyEvent { key: rune::Key::Tab, mods: Default::default() });
        rt.frame(0.25);
        let focused = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("slider")).unwrap();
        assert!(focused.focused && focused.focus_visible);
        assert!(focused.effective_fill.is_some_and(|c| c.a > 0.01 && c.a < 0.06));
    }
}
