//! Correlates explicit UI save/delete requests with bridge acknowledgements and post-command evidence.
//! No dispatch, Store mutation, retry or physical operation is performed by this module.
use crate::{
    core_bridge::{ActionId, ActionOutcome, ActionResult},
    curve_view_model::{CurveToken, CurveViewModel, Receipt as CurveReceipt},
    profile_view_model::{ProfileViewModel, Receipt as ProfileReceipt, SaveToken},
};
use dewpoint_core::{curve::Curve, engine::Op, profile::Profile, snapshot::Snapshot};
use std::collections::BTreeMap;
#[derive(Debug)]
enum Pending {
    Profile { token: SaveToken, slot: u8 },
    CurveSave { token: CurveToken, id: String },
    CurveDelete { token: CurveToken, id: String },
}
#[derive(Debug, Default)]
pub struct ActionTracker {
    pending: BTreeMap<ActionId, Pending>,
}
#[derive(Debug, PartialEq, Eq)]
pub enum TrackError {
    DuplicateId,
    WrongOperation,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Finished {
    Profile(ProfileReceipt),
    Curve(CurveReceipt),
    Ignored,
}
fn unique_profile(s: &Snapshot, slot: u8) -> Option<&Profile> {
    let mut m = s.profiles.iter().filter(|p| p.slot == slot);
    let f = m.next()?;
    m.next().is_none().then_some(f)
}
fn unique_curve<'a>(s: &'a Snapshot, id: &str) -> Option<&'a Curve> {
    let mut m = s.curves.iter().filter(|c| c.id == id);
    let f = m.next()?;
    m.next().is_none().then_some(f)
}
fn outcome(result: &ActionResult, post: Option<&Snapshot>) -> Result<(), String> {
    match &result.outcome {
        Ok(ActionOutcome::EngineAccepted) if post.is_some() => Ok(()),
        Ok(ActionOutcome::EngineAccepted) => Err(
            "Accepted but no post-command readback was captured; verify before retrying.".into(),
        ),
        Ok(ActionOutcome::PreviewRecorded) => {
            Err("Preview request recorded; no save was applied.".into())
        }
        Err(e) => Err(e.clone()),
    }
}
impl ActionTracker {
    fn insert(&mut self, id: ActionId, p: Pending) -> Result<(), TrackError> {
        use std::collections::btree_map::Entry;
        match self.pending.entry(id) {
            Entry::Occupied(_) => Err(TrackError::DuplicateId),
            Entry::Vacant(e) => {
                e.insert(p);
                Ok(())
            }
        }
    }
    pub fn profile(&mut self, id: ActionId, token: SaveToken, op: &Op) -> Result<(), TrackError> {
        match op {
            Op::SaveProfileIfCurrent { profile, expected } if profile.slot != expected.slot =>
                Err(TrackError::WrongOperation),
            Op::SaveProfile { profile } | Op::SaveProfileIfCurrent { profile, .. } => self.insert(
                id,
                Pending::Profile {
                    token,
                    slot: profile.slot,
                },
            ),
            _ => Err(TrackError::WrongOperation),
        }
    }
    pub fn curve(&mut self, id: ActionId, token: CurveToken, op: &Op) -> Result<(), TrackError> {
        match op {
            Op::SaveCurve { curve } => self.insert(
                id,
                Pending::CurveSave {
                    token,
                    id: curve.id.clone(),
                },
            ),
            Op::DeleteCurve { id: curve_id } => self.insert(
                id,
                Pending::CurveDelete {
                    token,
                    id: curve_id.clone(),
                },
            ),
            _ => Err(TrackError::WrongOperation),
        }
    }
    pub fn finish(
        &mut self,
        result: &ActionResult,
        post: Option<&Snapshot>,
        latest: &Snapshot,
        profiles: &mut ProfileViewModel,
        curves: &mut CurveViewModel,
    ) -> Finished {
        let Some(p) = self.pending.remove(&result.id) else {
            return Finished::Ignored;
        };
        let status = outcome(result, post);
        match p {
            Pending::Profile { token, slot } => {
                let canonical = status.and_then(|()| {
                    post.and_then(|s| unique_profile(s, slot))
                        .cloned()
                        .ok_or("Post-command flash slot readback is missing or ambiguous.".into())
                });
                Finished::Profile(profiles.complete_save(token, canonical, latest))
            }
            Pending::CurveSave { token, id } => {
                let verified = status.and_then(|()| {
                    let post_value = post.and_then(|s| unique_curve(s, &id));
                    if post_value.is_some() && post_value == unique_curve(latest, &id) {
                        Ok(())
                    } else {
                        Err("Curve readback is missing or changed since command completion.".into())
                    }
                });
                Finished::Curve(curves.finish(token, verified, latest))
            }
            Pending::CurveDelete { token, id } => {
                let verified=status.and_then(|()|if post.is_some_and(|s|!s.curves.iter().any(|c|c.id==id))&&!latest.curves.iter().any(|c|c.id==id){Ok(())}else{Err("Curve deletion is not confirmed by post-command and current snapshots.".into())});
                Finished::Curve(curves.finish(token, verified, latest))
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn draft() -> (Snapshot, CurveViewModel, CurveToken, Op) {
        let mut s = Snapshot::default();
        s.curves = Curve::builtin_presets();
        let mut vm = CurveViewModel::default();
        vm.begin_new(&s).unwrap();
        vm.set_name("Evidence test curve").unwrap();
        let (token, op) = vm.request_save(&s).unwrap();
        (s, vm, token, op)
    }
    #[test]
    fn conditional_live_profile_save_tracks_exact_slot_readback() {
        use dewpoint_core::snapshot::{ConnStatus, DeviceInfo};
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("test-fixture".into());
        s.device = Some(DeviceInfo { serial: "test-fixture".into(), ..Default::default() });
        s.live.temp_display_epoch = Some(1);
        let mut model = ProfileViewModel::default();
        model.sync(&s);
        model.edit_fields(0, |p| p.name = "Saved draft".into()).unwrap();
        let (token, op) = model.request_live_save(&s, 0).unwrap();
        let mut tracker = ActionTracker::default();
        let id = ActionId(8);
        let wrong = Op::SaveProfileIfCurrent {
            profile: s.profiles[0].clone(),
            expected: s.profiles[1].clone(),
        };
        assert_eq!(tracker.profile(id, token, &wrong), Err(TrackError::WrongOperation));
        tracker.profile(id, token, &op).unwrap();
        s.profiles[0].name = "Saved draft".into();
        let result = ActionResult { id, outcome: Ok(ActionOutcome::EngineAccepted) };
        assert_eq!(
            tracker.finish(&result, Some(&s), &s, &mut model, &mut CurveViewModel::default()),
            Finished::Profile(ProfileReceipt::Confirmed)
        );
        assert_eq!(model.draft(0), Some(&s.profiles[0]));
    }

    #[test]
    fn preview_receipt_never_accepts_invented_save() {
        let (s, mut vm, t, op) = draft();
        let mut tr = ActionTracker::default();
        let id = ActionId(1);
        tr.curve(id, t, &op).unwrap();
        let r = ActionResult {
            id,
            outcome: Ok(ActionOutcome::PreviewRecorded),
        };
        assert!(matches!(
            tr.finish(&r, Some(&s), &s, &mut ProfileViewModel::default(), &mut vm),
            Finished::Curve(CurveReceipt::Failure(_))
        ));
        assert!(vm.draft().is_some());
        assert_eq!(
            tr.finish(&r, None, &s, &mut ProfileViewModel::default(), &mut vm),
            Finished::Ignored
        );
    }
    #[test]
    fn only_matched_authoritative_post_and_current_are_accepted() {
        let (mut s, mut vm, t, op) = draft();
        let mut tr = ActionTracker::default();
        let id = ActionId(2);
        tr.curve(id, t, &op).unwrap();
        assert_eq!(tr.curve(id, t, &op), Err(TrackError::DuplicateId));
        let other = ActionResult {
            id: ActionId(3),
            outcome: Ok(ActionOutcome::EngineAccepted),
        };
        assert_eq!(
            tr.finish(
                &other,
                Some(&s),
                &s,
                &mut ProfileViewModel::default(),
                &mut vm
            ),
            Finished::Ignored
        );
        if let Op::SaveCurve { curve } = &op {
            let mut committed = curve.clone();
            committed.created_at = "2026-12-26T22:00:00-05:00".into();
            s.curves.push(committed)
        } else {
            panic!()
        };
        let r = ActionResult {
            id,
            outcome: Ok(ActionOutcome::EngineAccepted),
        };
        assert!(matches!(
            tr.finish(&r, Some(&s), &s, &mut ProfileViewModel::default(), &mut vm),
            Finished::Curve(CurveReceipt::Saved(_))
        ));
        assert!(vm.draft().is_none());
    }
    #[test]
    fn profile_receipt_rejects_changed_readback_and_keeps_local_draft() {
        use dewpoint_core::profile::ProfileLightingFormat;
        use dewpoint_core::snapshot::{ConnStatus, DeviceInfo};
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture-only".into());
        s.device = Some(DeviceInfo {
            serial: "test-only".into(),
            ..Default::default()
        });
        s.live.temp_display_epoch = Some(1);
        s.profiles[0].lighting_format = ProfileLightingFormat::CborMood;
        let mut vm = ProfileViewModel::default();
        vm.sync(&s);
        vm.edit_fields(0, |p| p.name = "My draft".into()).unwrap();
        let (t, op) = vm.request_save(&s, 0).unwrap();
        let mut tr = ActionTracker::default();
        let id = ActionId(7);
        tr.profile(id, t, &op).unwrap();
        let mut post = s.clone();
        post.profiles[0].name = "Canonical".into();
        let mut latest = post.clone();
        latest.profiles[0].name = "External update".into();
        let ack = ActionResult {
            id,
            outcome: Ok(ActionOutcome::EngineAccepted),
        };
        assert_eq!(
            tr.finish(
                &ack,
                Some(&post),
                &latest,
                &mut vm,
                &mut CurveViewModel::default()
            ),
            Finished::Profile(ProfileReceipt::Unconfirmed)
        );
        assert_eq!(vm.draft(0).unwrap().name, "My draft");
    }
    #[test]
    fn later_state_cannot_substitute_for_missing_post_command_evidence() {
        let (post, mut vm, t, op) = draft();
        let mut latest = post.clone();
        if let Op::SaveCurve { curve } = &op {
            latest.curves.push(curve.clone())
        };
        let mut tr = ActionTracker::default();
        let id = ActionId(4);
        tr.curve(id, t, &op).unwrap();
        let r = ActionResult {
            id,
            outcome: Ok(ActionOutcome::EngineAccepted),
        };
        assert!(matches!(
            tr.finish(
                &r,
                Some(&post),
                &latest,
                &mut ProfileViewModel::default(),
                &mut vm
            ),
            Finished::Curve(CurveReceipt::Failure(_))
        ));
        assert!(vm.draft().is_some());
    }
}
