//! Presentation-only feedback. Pending, accepted and verified are separate states.
//! No operation is issued from this module, and dismissing feedback never changes an operation.
use crate::{
    action_receipts::Finished,
    core_bridge::{ActionId, ActionOutcome, ActionResult},
    curve_view_model, profile_view_model,
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pending,
    Confirmed,
    Accepted,
    Preview,
    Denied,
    Notice,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Pending => "Working…",
            Self::Confirmed => "Done",
            Self::Accepted => "Sent",
            Self::Preview => "Preview only",
            Self::Denied => "Couldn't do that",
            Self::Notice => "Update",
        }
    }
    fn duration(self) -> Option<f64> {
        match self {
            Self::Pending => None,
            Self::Denied | Self::Notice => Some(7.0),
            _ => Some(4.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: Kind,
    pub message: String,
    pub receipt: Option<ActionId>,
}

pub fn candidate(
    pending: usize,
    service_pending: bool,
    receipt: Option<&ActionResult>,
    tracked: Option<&Finished>,
    note: Option<&str>,
) -> Option<Notice> {
    if pending != 0 || service_pending {
        return Some(Notice {
            kind: Kind::Pending,
            message: if service_pending {
                "Working on a service request...".into()
            } else if pending > 1 {
                format!("Finishing {pending} actions...")
            } else {
                "Waiting for your device...".into()
            },
            receipt: None,
        });
    }
    if let Some(receipt) = receipt {
        let (mut kind, message) = match (&receipt.outcome, tracked) {
            (Err(err), _) => (Kind::Denied, err.clone()),
            (Ok(ActionOutcome::PreviewRecorded), _) => (
                Kind::Preview,
                "Nothing was changed; this is a preview.".into(),
            ),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Curve(curve_view_model::Receipt::Saved(_))),
            ) => (Kind::Confirmed, "Curve saved.".into()),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Curve(curve_view_model::Receipt::Deleted(_))),
            ) => (
                Kind::Confirmed,
                "Curve deleted.".into(),
            ),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Profile(profile_view_model::Receipt::Confirmed)),
            ) => (
                Kind::Confirmed,
                "Profile saved.".into(),
            ),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(Finished::Profile(profile_view_model::Receipt::ConfirmedNewerDraftRetained)),
            ) => (
                Kind::Confirmed,
                "Profile saved. Your newer draft was kept.".into(),
            ),
            (
                Ok(ActionOutcome::EngineAccepted),
                Some(
                    Finished::Curve(curve_view_model::Receipt::Failure(err))
                    | Finished::Profile(profile_view_model::Receipt::Failure(err)),
                ),
            ) => (Kind::Denied, err.clone()),
            (Ok(ActionOutcome::EngineAccepted), Some(_)) => (
                Kind::Accepted,
                "Sent, but the change is not confirmed yet. Check the device.".into(),
            ),
            (Ok(ActionOutcome::EngineAccepted), None) => (
                Kind::Accepted,
                "Request accepted. Check the device to confirm it changed.".into(),
            ),
        };
        let message = match note.filter(|n| !n.is_empty() && *n != message) {
            Some(note) => {
                // Older UI note sources do not carry an action ID. Don't label a new
                // uncorrelated note as a confirmed success merely because an old receipt exists.
                kind = Kind::Notice;
                note.to_owned()
            }
            None => message,
        };
        return Some(Notice {
            kind,
            message,
            receipt: Some(receipt.id),
        });
    }
    note.filter(|s| !s.is_empty()).map(|message| Notice {
        kind: Kind::Notice,
        message: message.into(),
        receipt: None,
    })
}

#[derive(Debug, Default)]
pub struct Feedback {
    observed: Option<Notice>,
    visible: bool,
    expires: Option<f64>,
}

impl Feedback {
    pub fn visible(&self) -> Option<&Notice> {
        self.visible.then_some(self.observed.as_ref()).flatten()
    }
    pub fn dismiss(&mut self) {
        self.visible = false;
        self.expires = None;
    }
    /// The Rune frame clock is monotonic. An unchanged acknowledged receipt cannot restart its timer.
    pub fn observe(&mut self, next: Option<Notice>, now: f64) -> (bool, Option<Duration>) {
        if !now.is_finite() {
            return (false, None);
        }
        let mut changed = false;
        if self.observed != next {
            self.expires = next
                .as_ref()
                .and_then(|n| n.kind.duration())
                .map(|seconds| now + seconds);
            self.visible = next.is_some();
            self.observed = next;
            changed = true;
        }
        if self.visible && self.expires.is_some_and(|end| now >= end) {
            self.dismiss();
            changed = true;
        }
        let wake = self
            .expires
            .map(|end| Duration::from_secs_f64((end - now).clamp(0.001, 7.0)));
        (changed, wake)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn accepted(id: u64) -> ActionResult {
        ActionResult {
            id: ActionId(id),
            outcome: Ok(ActionOutcome::EngineAccepted),
        }
    }
    #[test]
    fn pending_cannot_claim_success_and_generic_ack_is_not_verified() {
        let receipt = accepted(1);
        let verified = Finished::Profile(profile_view_model::Receipt::Confirmed);
        assert_eq!(
            candidate(1, true, None, None, None).unwrap().message,
            "Working on a service request..."
        );
        assert_eq!(
            candidate(1, false, None, None, None).unwrap().message,
            "Waiting for your device..."
        );
        assert_eq!(
            candidate(1, false, Some(&receipt), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Pending
        );
        assert_eq!(
            candidate(0, true, Some(&receipt), None, None).unwrap().kind,
            Kind::Pending
        );
        assert_eq!(
            candidate(0, false, Some(&receipt), None, None)
                .unwrap()
                .kind,
            Kind::Accepted
        );
        assert_eq!(
            candidate(0, false, Some(&receipt), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Confirmed
        );
        let failed = ActionResult {
            id: ActionId(2),
            outcome: Err("rejected".into()),
        };
        assert_eq!(
            candidate(0, false, Some(&failed), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Denied
        );
        let preview = ActionResult {
            id: ActionId(3),
            outcome: Ok(ActionOutcome::PreviewRecorded),
        };
        assert_eq!(
            candidate(0, false, Some(&preview), Some(&verified), None)
                .unwrap()
                .kind,
            Kind::Preview
        );
    }
    #[test]
    fn timer_does_not_redisplay_same_receipt_and_pending_does_not_expire() {
        let mut model = Feedback::default();
        let pending = candidate(1, false, None, None, None);
        assert_eq!(model.observe(pending.clone(), 0.0), (true, None));
        assert_eq!(model.observe(pending, 20.0), (false, None));
        assert_eq!(model.visible().unwrap().kind, Kind::Pending);
        let one = candidate(0, false, Some(&accepted(1)), None, None);
        assert!(model.observe(one.clone(), 21.0).0);
        assert!(model.observe(one.clone(), 25.0).0);
        assert!(model.visible().is_none());
        assert!(!model.observe(one, 27.0).0);
        let two = candidate(0, false, Some(&accepted(2)), None, None);
        assert!(model.observe(two.clone(), 28.0).0);
        model.dismiss();
        assert!(!model.observe(two, 28.1).0);
        assert!(model.visible().is_none());
    }
}
