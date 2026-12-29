//! Typed, toolkit-independent settings presentation adapter. No store reads or device actions.
use crate::core_bridge::{ActionEvidence, ActionId, ActionOutcome};
use dewpoint_core::{
    engine::{Op, SettingsPatch},
    snapshot::Snapshot,
    store::{MIN_OPACITY, Settings},
};
use std::collections::BTreeMap;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Toggle {
    AutoRecord,
    NotifyUnlocks,
    LiveScoring,
    MinimizeToTray,
    ApiEnabled,
}
/// Receipt state belongs to the last explicit request for each field. The actual
/// switch position always comes from the snapshot, never the requested value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToggleReceipt {
    Pending { id: ActionId, expected: bool },
    Confirmed { expected: bool },
    Preview,
    Denied(String),
    Unconfirmed,
}
#[derive(Debug, Default)]
pub struct ToggleFeedback(BTreeMap<Toggle, ToggleReceipt>);
impl ToggleFeedback {
    pub fn receipt(&self, toggle: Toggle) -> Option<&ToggleReceipt> {
        self.0.get(&toggle)
    }
    pub fn is_pending(&self, toggle: Toggle) -> bool {
        matches!(self.receipt(toggle), Some(ToggleReceipt::Pending { .. }))
    }
    pub fn begin(&mut self, toggle: Toggle, id: ActionId, expected: bool) {
        self.0
            .insert(toggle, ToggleReceipt::Pending { id, expected });
    }
    pub fn denied(&mut self, toggle: Toggle, reason: impl Into<String>) {
        if !self.is_pending(toggle) {
            self.0.insert(toggle, ToggleReceipt::Denied(reason.into()));
        }
    }
    pub fn finish(&mut self, evidence: &ActionEvidence, current: &Snapshot) {
        let Some((toggle, expected)) = self.0.iter().find_map(|(&toggle, receipt)| match receipt {
            ToggleReceipt::Pending { id, expected } if *id == evidence.result.id => {
                Some((toggle, *expected))
            }
            _ => None,
        }) else {
            return;
        };
        let confirmed = |snapshot: &Snapshot| toggle_value(&snapshot.settings, toggle) == expected;
        let receipt = match &evidence.result.outcome {
            Ok(ActionOutcome::PreviewRecorded) => ToggleReceipt::Preview,
            Ok(ActionOutcome::EngineAccepted)
                if evidence
                    .snapshot_after_ack
                    .as_deref()
                    .is_some_and(confirmed)
                    && confirmed(current) =>
            {
                ToggleReceipt::Confirmed { expected }
            }
            Ok(ActionOutcome::EngineAccepted) => ToggleReceipt::Unconfirmed,
            Err(e) => ToggleReceipt::Denied(e.clone()),
        };
        self.0.insert(toggle, receipt);
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsView {
    pub confirmed: Settings,
    pub api_running: bool,
    pub api_port: u16,
}
impl SettingsView {
    pub fn from_snapshot(snapshot: &Snapshot) -> Self {
        Self {
            confirmed: snapshot.settings.clone(),
            api_running: snapshot.api.running,
            api_port: snapshot.api.port,
        }
    }
    pub fn toggle_value(&self, t: Toggle) -> bool {
        toggle_value(&self.confirmed, t)
    }
    /// A checkbox change emits exactly one scoped patch; no UI-owned copy of the rest of Settings is written.
    pub fn set_toggle(&self, t: Toggle, value: bool) -> Option<Op> {
        if self.toggle_value(t) == value {
            return None;
        }
        let mut patch = SettingsPatch::default();
        match t {
            Toggle::AutoRecord => patch.auto_record = Some(value),
            Toggle::NotifyUnlocks => patch.notify_unlocks = Some(value),
            Toggle::LiveScoring => patch.live_scoring = Some(value),
            Toggle::MinimizeToTray => patch.minimize_to_tray = Some(value),
            Toggle::ApiEnabled => patch.api_enabled = Some(value),
        };
        Some(Op::UpdateSettings(Box::new(patch)))
    }
    pub fn set_opacity(&self, window: bool, value: f32) -> Option<Op> {
        if !value.is_finite() {
            return None;
        }
        let value = value.clamp(MIN_OPACITY, 1.0);
        let old = if window {
            self.confirmed.window_opacity
        } else {
            self.confirmed.hud_opacity
        };
        if (old - value).abs() < 0.0001 {
            return None;
        }
        let mut patch = SettingsPatch::default();
        if window {
            patch.window_opacity = Some(value)
        } else {
            patch.hud_opacity = Some(value)
        }
        Some(Op::UpdateSettings(Box::new(patch)))
    }
    /// Only permit the exact current Rune theme catalogue IDs supplied by the shell.
    /// An unknown value from a future app version is preserved until an explicit selection.
    pub fn set_theme(&self, id: &str, catalogue: &[&str]) -> Option<Op> {
        if !catalogue.contains(&id)
            || id == self.confirmed.theme
            || (id == "aurora" && self.confirmed.theme.is_empty())
        {
            return None;
        }
        Some(Op::UpdateSettings(Box::new(SettingsPatch {
            theme: Some(id.into()),
            ..Default::default()
        })))
    }
    #[cfg(test)]
    pub fn set_api_port(&self, input: &str) -> Option<Op> {
        let port = input.trim().parse::<u16>().ok()?;
        if port == 0 || port == self.confirmed.api_port {
            return None;
        }
        Some(Op::UpdateSettings(Box::new(SettingsPatch {
            api_port: Some(port),
            ..Default::default()
        })))
    }
}
fn toggle_value(settings: &Settings, toggle: Toggle) -> bool {
    match toggle {
        Toggle::AutoRecord => settings.auto_record,
        Toggle::NotifyUnlocks => settings.notify_unlocks,
        Toggle::LiveScoring => settings.live_scoring,
        Toggle::MinimizeToTray => settings.minimize_to_tray,
        Toggle::ApiEnabled => settings.api_enabled,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn patch(op: Option<Op>) -> SettingsPatch {
        match op.unwrap() {
            Op::UpdateSettings(p) => *p,
            _ => panic!("wrong op"),
        }
    }
    #[test]
    fn feedback_correlates_receipt_id_and_requires_post_ack_and_current_readback() {
        use crate::core_bridge::ActionResult;
        use std::sync::Arc;
        let mut feedback = ToggleFeedback::default();
        let mut before = Snapshot::default();
        before.settings.auto_record = false;
        let mut after = before.clone();
        after.settings.auto_record = true;
        let evidence = |id, outcome, snapshot: Option<Snapshot>| ActionEvidence {
            result: ActionResult {
                id: ActionId(id),
                outcome,
            },
            snapshot_after_ack: snapshot.map(Arc::new),
            session_observation: None,
            device_action: None,
            command_ack: None,
        };
        feedback.begin(Toggle::AutoRecord, ActionId(1), true);
        feedback.finish(
            &evidence(9, Ok(ActionOutcome::EngineAccepted), Some(after.clone())),
            &after,
        );
        assert!(feedback.is_pending(Toggle::AutoRecord));
        feedback.finish(
            &evidence(1, Ok(ActionOutcome::EngineAccepted), Some(after.clone())),
            &before,
        );
        assert_eq!(
            feedback.receipt(Toggle::AutoRecord),
            Some(&ToggleReceipt::Unconfirmed)
        );
        feedback.begin(Toggle::AutoRecord, ActionId(2), true);
        feedback.finish(
            &evidence(2, Ok(ActionOutcome::EngineAccepted), Some(before.clone())),
            &after,
        );
        assert_eq!(
            feedback.receipt(Toggle::AutoRecord),
            Some(&ToggleReceipt::Unconfirmed)
        );
        feedback.begin(Toggle::AutoRecord, ActionId(3), true);
        feedback.finish(
            &evidence(3, Ok(ActionOutcome::EngineAccepted), Some(after.clone())),
            &after,
        );
        assert_eq!(
            feedback.receipt(Toggle::AutoRecord),
            Some(&ToggleReceipt::Confirmed { expected: true })
        );
        feedback.begin(Toggle::LiveScoring, ActionId(4), false);
        feedback.finish(
            &evidence(4, Ok(ActionOutcome::PreviewRecorded), None),
            &after,
        );
        assert_eq!(
            feedback.receipt(Toggle::LiveScoring),
            Some(&ToggleReceipt::Preview)
        );
        feedback.begin(Toggle::NotifyUnlocks, ActionId(5), false);
        feedback.finish(&evidence(5, Err("fixture denied".into()), None), &after);
        assert_eq!(
            feedback.receipt(Toggle::NotifyUnlocks),
            Some(&ToggleReceipt::Denied("fixture denied".into()))
        );
        assert_eq!(
            feedback.receipt(Toggle::AutoRecord),
            Some(&ToggleReceipt::Confirmed { expected: true })
        );
    }
    #[test]
    fn toggles_do_not_copy_other_fields() {
        let v = SettingsView::from_snapshot(&Snapshot::default());
        let p = patch(v.set_toggle(Toggle::AutoRecord, !v.confirmed.auto_record));
        assert_eq!(p.auto_record, Some(!v.confirmed.auto_record));
        assert!(p.emergency_cutoff.is_none() && p.live_scoring.is_none() && p.theme.is_none());
        assert!(
            v.set_toggle(Toggle::AutoRecord, v.confirmed.auto_record)
                .is_none()
        );
    }
    #[test]
    fn opacity_is_bounded_and_separate() {
        let v = SettingsView::from_snapshot(&Snapshot::default());
        assert!(v.set_opacity(true, f32::NAN).is_none());
        let p = patch(v.set_opacity(false, 0.0));
        assert_eq!(p.hud_opacity, Some(MIN_OPACITY));
        assert!(p.window_opacity.is_none());
    }
    #[test]
    fn theme_only_updates_explicit_known_selection() {
        let mut snap = Snapshot::default();
        let ids = ["aurora", "nord"];
        let v = SettingsView::from_snapshot(&snap);
        assert!(v.set_theme("aurora", &ids).is_none());
        assert!(v.set_theme("unknown", &ids).is_none());
        let p = patch(v.set_theme("nord", &ids));
        assert_eq!(p.theme.as_deref(), Some("nord"));
        assert!(p.hud_opacity.is_none());
        snap.settings.theme = "future-theme".into();
        let v = SettingsView::from_snapshot(&snap);
        assert_eq!(
            patch(v.set_theme("aurora", &ids)).theme.as_deref(),
            Some("aurora")
        );
    }
    #[test]
    fn validates_port_without_mutating_snapshot() {
        let v = SettingsView::from_snapshot(&Snapshot::default());
        for bad in ["", "0", "-1", "65536", "abc"] {
            assert!(v.set_api_port(bad).is_none())
        }
        let p = patch(v.set_api_port("9456"));
        assert_eq!(p.api_port, Some(9456));
        assert!(p.api_enabled.is_none());
        assert_eq!(v.confirmed.api_port, 8137);
    }
}
