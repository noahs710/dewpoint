//! Display-only redraw observer for the core's early real temperature sample stream.
//! Does not create samples, alter firmware polling or touch safety decisions.
use dewpoint_core::{
    display_temp::{DisplayTemperature, DisplayTemperatureState},
    snapshot::{ConnStatus, Snapshot},
};
use std::time::Instant;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DisplayObserver {
    last: Option<DisplayTemperature>,
}
impl DisplayObserver {
    pub fn update(&mut self, s: &Snapshot, t: &DisplayTemperatureState, now: Instant) -> bool {
        let attached =
            s.connection.status == ConnStatus::Connected && s.device.is_some() && s.carta.is_none();
        let visible = t.visible(
            attached,
            s.live.temp_display_epoch,
            s.live.temp_display_sequence,
            now,
        );
        self.observe(visible)
    }
    fn observe(&mut self, visible: Option<DisplayTemperature>) -> bool {
        if self.last == visible {
            return false;
        }
        self.last = visible;
        true
    }
    pub fn current(&self) -> Option<DisplayTemperature> {
        self.last
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refreshes_new_real_sequence_and_expiry_only() {
        let mut o = DisplayObserver::default();
        let now = Instant::now();
        let a = DisplayTemperature {
            epoch: 1,
            sequence: 1,
            temp_f: 500.,
            received_at: now,
        };
        let b = DisplayTemperature { sequence: 2, ..a };
        assert!(!o.observe(None));
        assert!(o.observe(Some(a)));
        assert!(!o.observe(Some(a)));
        assert!(o.observe(Some(b)));
        assert!(o.observe(None));
        assert!(!o.observe(None));
        assert_eq!(o.current(), None)
    }
    #[test]
    fn disconnected_snapshot_never_retains_old_visible_sample() {
        let mut o = DisplayObserver::default();
        let now = Instant::now();
        o.observe(Some(DisplayTemperature {
            epoch: 1,
            sequence: 2,
            temp_f: 500.,
            received_at: now,
        }));
        assert!(o.update(
            &Snapshot::default(),
            &DisplayTemperatureState::default(),
            now
        ));
        assert!(o.current().is_none());
    }
}
