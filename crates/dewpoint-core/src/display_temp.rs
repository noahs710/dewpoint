//! Presentation-only sample stream. Never used for heater, governor, safety,
//! recording, target, or connection decisions. No BLE commands are issued here.
use std::time::{Duration, Instant};

pub const DISPLAY_TEMP_MAX_AGE: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayTemperature {
    pub epoch: u64,
    pub sequence: u64,
    pub temp_f: f64,
    pub state: crate::fields::OpState,
    pub received_at: Instant,
}

/// One serialized host producer; subscribers see only the most recent real
/// accepted temperature response. Epoch cuts invalidate all previous values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayTemperatureState {
    epoch: Option<u64>,
    sample: Option<DisplayTemperature>,
}

impl Default for DisplayTemperatureState {
    fn default() -> Self { Self { epoch: Some(0), sample: None } }
}

impl DisplayTemperatureState {
    pub fn epoch(&self) -> Option<u64> { self.epoch.filter(|e| *e != 0) }
    pub fn sequence(&self) -> Option<u64> { self.sample.map(|s| s.sequence) }

    /// Called before an awaited disconnect and when a fresh connection is ready.
    /// Counter exhaustion fails closed rather than reusing a generation.
    pub(crate) fn cut(self) -> Self {
        Self { epoch: self.epoch.and_then(|e| e.checked_add(1)), sample: None }
    }

    /// Call only after the existing mandatory temperature AND state reads succeed.
    /// A failed pair is not accepted and leaves the previous sample, with its
    /// original monotonic age, available until expiry.
    pub(crate) fn accept(self, temp_f: f64, state: crate::fields::OpState, received_at: Instant) -> Option<Self> {
        let epoch = self.epoch()?;
        if !temp_f.is_finite() { return None; }
        if self.sample.is_some_and(|s| received_at < s.received_at) { return None; }
        let sequence = match self.sample.map(|s| s.sequence).unwrap_or(0).checked_add(1) {
            Some(sequence) => sequence,
            None => return Some(Self { epoch: None, sample: None }),
        };
        Some(Self { epoch: self.epoch, sample: Some(DisplayTemperature { epoch, sequence, temp_f, state, received_at }) })
    }

    /// Accept the current preview only on the same connected snapshot epoch. A
    /// sequence equal to the committed full sample is the ordinary accepted
    /// fallback; a greater sequence is an earlier view of the next pair. An
    /// older receiver can never override a newer full snapshot. Monotonic age
    /// guards against stale data even while a poll is delayed or failing.
    pub fn visible(&self, connected: bool, snapshot_epoch: Option<u64>, committed_sequence: Option<u64>, now: Instant) -> Option<DisplayTemperature> {
        if !connected || self.epoch()? != snapshot_epoch? { return None; }
        let sample = self.sample?;
        if sample.sequence < committed_sequence.unwrap_or(0) { return None; }
        let age = now.checked_duration_since(sample.received_at)?;
        if age >= DISPLAY_TEMP_MAX_AGE { return None; }
        Some(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_and_committed_fallback_use_real_samples_and_sequence() {
        let t = Instant::now();
        let state = DisplayTemperatureState::default().cut();
        let epoch = state.epoch();
        assert!(state.visible(true, epoch, None, t).is_none());
        let a = state.accept(499.4, crate::fields::OpState::Idle, t).unwrap();
        assert_eq!(a.visible(true, epoch, None, t).unwrap().temp_f, 499.4);
        let old = a.visible(true, epoch, Some(1), t).unwrap();
        let b = a.accept(500.1, crate::fields::OpState::Idle, t).unwrap();
        // Same host instant: sequence, not the wall clock, identifies the newer pair.
        assert_eq!(b.visible(true, epoch, Some(1), t).unwrap().sequence, 2);
        assert_eq!(b.visible(true, epoch, Some(2), t).unwrap().temp_f, 500.1);
        assert!(a.visible(true, epoch, Some(2), t).is_none());
        assert_eq!(old.sequence, 1);
    }

    #[test]
    fn cut_and_connect_gates_never_resurrect_old_temperature() {
        let t = Instant::now();
        let old = DisplayTemperatureState::default().cut().accept(523.3, crate::fields::OpState::Idle, t).unwrap();
        let cleared = old.cut();
        assert!(cleared.visible(true, old.epoch(), Some(1), t).is_none());
        let connected = cleared.cut();
        let new = connected.accept(72.5, crate::fields::OpState::Idle, t).unwrap();
        assert!(new.visible(true, old.epoch(), Some(1), t).is_none());
        assert_eq!(new.visible(true, new.epoch(), None, t).unwrap().temp_f, 72.5);
        assert!(new.visible(false, new.epoch(), None, t).is_none());
    }

    #[test]
    fn failed_pair_preserves_only_fresh_previous_and_rejects_invalid() {
        let t = Instant::now();
        let state = DisplayTemperatureState::default().cut().accept(500.0, crate::fields::OpState::Idle, t).unwrap();
        // Mandatory failure: accept is not called, so previous age does not reset.
        assert_eq!(state.visible(true, state.epoch(), Some(1), t + Duration::from_millis(3999)).unwrap().temp_f, 500.0);
        assert!(state.visible(true, state.epoch(), Some(1), t + DISPLAY_TEMP_MAX_AGE).is_none());
        assert!(state.accept(f64::NAN, crate::fields::OpState::Idle, t).is_none());
        let future = state.accept(510.0, crate::fields::OpState::Idle, t + Duration::from_millis(1)).unwrap();
        assert!(future.visible(true, state.epoch(), Some(1), t).is_none());
        assert!(future.accept(490.0, crate::fields::OpState::Idle, t).is_none());
    }

    #[test]
    fn initial_or_exhausted_epoch_and_sequence_fail_closed() {
        let t = Instant::now();
        assert!(DisplayTemperatureState::default().accept(300.0, crate::fields::OpState::Idle, t).is_none());
        let exhausted = DisplayTemperatureState { epoch: Some(u64::MAX), sample: None }.cut();
        assert!(exhausted.accept(300.0, crate::fields::OpState::Idle, t).is_none());
        let sequence_full = DisplayTemperatureState { epoch: Some(1), sample: Some(DisplayTemperature { epoch: 1, sequence: u64::MAX, temp_f: 500.0, state: crate::fields::OpState::Idle, received_at: t }) };
        assert_eq!(sequence_full.accept(501.0, crate::fields::OpState::Idle, t).unwrap().epoch(), None);
    }
}
