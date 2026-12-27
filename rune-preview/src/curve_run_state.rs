//! Explicit modal owner for scoped saved-curve runs; no direct physical call.
use crate::{
    State,
    core_bridge::ActionEvidence,
    curve_run_confirmation::{CurveRunReview, CurveRunToken},
    navigation_model::Overlay,
};
use dewpoint_core::{curve::Curve, snapshot::Snapshot};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
impl State {
    pub(crate) fn request_curve_edit(&mut self) {
        let current = self.bridge.snapshot();
        match self.curve_model.begin_edit(&current) {
            Ok(()) => {
                self.curve_text.sync(&self.curve_model);
                self.action_note = None;
            }
            Err(error) => self.action_note = Some(format!("Curve could not be edited: {error:?}")),
        }
    }
    pub(crate) fn request_curve_run(&mut self, displayed: Arc<Snapshot>, expected: Curve) {
        if self.page != 1
            || self.navigation.overlay != Overlay::None
            || self.curve_model.draft().is_some()
            || self.curve_model.is_pending()
        {
            self.action_note = Some("Curve run unavailable. Close the existing dialog or draft and wait for pending changes to finish.".into());
            return;
        }
        let current = self.bridge.snapshot();
        if self.curve_model.selected(&current) != Some(&expected) {
            self.action_note =
                Some("Selected curve changed. Review the current saved curve.".into());
            return;
        }
        match self.curve_run_confirmation.request(
            &self.bridge,
            self.live_launch,
            &displayed,
            &expected,
            Instant::now(),
        ) {
            Ok(review) => {
                self.curve_review_last_seconds = Some(review.expires_in_s);
                self.overlay(Overlay::CurveRunConfirm);
                self.action_note = None;
            }
            Err(e) => self.action_note = Some(e),
        }
    }
    pub(crate) fn confirm_curve_run(&mut self, token: CurveRunToken) {
        if self.navigation.overlay != Overlay::CurveRunConfirm {
            self.action_note = Some("This curve confirmation is no longer current. Review before running again.".into());
            return;
        }
        match self.curve_run_confirmation.confirm(
            &mut self.bridge,
            self.live_launch,
            token,
            Instant::now(),
        ) {
            Ok(id) => {
                self.curve_scope_pending = Some(id);
                self.last_action = None;
                self.action_note = Some("Scoped curve request awaiting core verification.".into());
                self.overlay(Overlay::None);
                self.refresh();
            }
            Err(e) => {
                self.action_note = Some(e);
                if self.curve_run_confirmation.review(Instant::now()).is_none() {
                    self.overlay(Overlay::None);
                }
            }
        }
    }
    pub(crate) fn cancel_curve_run(&mut self, token: CurveRunToken) {
        if self.navigation.overlay == Overlay::CurveRunConfirm
            && self.curve_run_confirmation.cancel(token)
        {
            self.overlay(Overlay::None);
        }
    }
    pub(crate) fn curve_review(&self) -> Option<CurveRunReview> {
        self.curve_run_confirmation.review(Instant::now())
    }
    pub(crate) fn poll_curve_review(&mut self, tx: &mut rune::Tx) -> bool {
        if self.navigation.overlay != Overlay::CurveRunConfirm {
            return false;
        }
        let Some(review) = self.curve_review() else {
            self.overlay(Overlay::None);
            return true;
        };
        let changed = self.curve_review_last_seconds != Some(review.expires_in_s);
        self.curve_review_last_seconds = Some(review.expires_in_s);
        if !review.expired {
            tx.wake_after(Duration::from_secs(1));
        }
        changed
    }
    pub(crate) fn curve_scope_receipt(&mut self, e: &ActionEvidence) {
        if self.curve_scope_pending != Some(e.result.id) {
            return;
        }
        self.curve_scope_pending = None;
        self.action_note = Some(match &e.result.outcome {
            Ok(crate::core_bridge::ActionOutcome::EngineAccepted) => {
                "Scoped curve request accepted; device telemetry remains authoritative.".into()
            }
            Err(e) => format!("Curve run not confirmed: {e}"),
            _ => "No curve run was confirmed.".into(),
        });
    }
}
