//! Shared render-bound physical control key for Dashboard and HUD. No dispatch.
//! A current-state UI check is only the first gate; the serialized core owns
//! final identity, guard, real wire/safety re-read, and operation admission.
use crate::{
    control_intents::{
        ControlAction, ControlIntents, ControlMode, Denied, HandlerGuard, MAX_TELEMETRY_AGE_MS,
        SetpointDraft, Step,
    },
    engine_session::SessionMode,
};
use dewpoint_core::{
    engine::{Op, PhysicalControlGuard, PhysicalControlScope, PhysicalDeviceScope},
    fields::EMERGENCY_TEMP_F,
    snapshot::Snapshot,
};

#[derive(Debug, Clone)]
pub struct RenderControl {
    intents: ControlIntents,
    device: PhysicalDeviceScope,
    rendered_ms: u64,
    rendered_stale: bool,
    rendered_scan: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TargetEdit {
    Current,
    Minus,
    Plus,
    Preset(f64),
    Reset,
}
fn explicit(mode: Option<SessionMode>, live_launch: bool, closed: bool) -> bool {
    mode == Some(SessionMode::CallerOwnedStore) && live_launch && !closed
}
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}
impl RenderControl {
    pub fn capture(
        mode: Option<SessionMode>,
        live_launch: bool,
        closed: bool,
        snap: &Snapshot,
    ) -> Option<Self> {
        if !explicit(mode, live_launch, closed) {
            return None;
        }
        let device = PhysicalDeviceScope::from_snapshot(snap)?;
        let intents = ControlIntents::capture(ControlMode::CallerOwnedStore, snap).ok()?;
        Some(Self {
            intents,
            device,
            rendered_ms: snap.live.updated_ms,
            rendered_stale: snap.live.stale,
            rendered_scan: snap.scan.scanning,
        })
    }
    fn check_render(
        &self,
        mode: Option<SessionMode>,
        live_launch: bool,
        closed: bool,
        current: &Snapshot,
        now: u64,
        pending_nonstop: bool,
        stop: bool,
    ) -> Result<(), Denied> {
        if !explicit(mode, live_launch, closed) {
            return Err(Denied::ModeDeviceMismatch);
        }
        if !self.device.matches_snapshot(current) {
            return Err(Denied::ChangedDevice);
        }
        if stop {
            return Ok(());
        }
        if pending_nonstop || self.rendered_scan || current.scan.scanning {
            return Err(Denied::Busy);
        }
        if self.rendered_stale
            || self.rendered_ms == 0
            || now
                .checked_sub(self.rendered_ms)
                .is_none_or(|age| age > MAX_TELEMETRY_AGE_MS)
            || current.live.updated_ms < self.rendered_ms
        {
            return Err(Denied::StaleTelemetry);
        }
        Ok(())
    }
    pub fn plan(
        &self,
        mode: Option<SessionMode>,
        live_launch: bool,
        closed: bool,
        current: &Snapshot,
        now: u64,
        pending_nonstop: bool,
        intent: ControlAction,
    ) -> Result<(PhysicalControlScope, Op), Denied> {
        let stop = intent == ControlAction::Stop;
        self.check_render(
            mode,
            live_launch,
            closed,
            current,
            now,
            pending_nonstop,
            stop,
        )?;
        let plan = self.intents.request(
            ControlMode::CallerOwnedStore,
            current,
            now,
            pending_nonstop,
            intent,
        )?;
        // UI admission mirrors strict thermal check where the host requires it;
        // do not let missing/nonfinite raw heater readings look verified.
        if matches!(
            &plan.op,
            Op::Start { .. } | Op::StartTimed { .. } | Op::Boost | Op::AddTemp { .. } | Op::AddTime { .. }
        ) {
            if !current.live.temp_f.is_finite() {
                return Err(Denied::ChamberTooHot);
            }
            if current.settings.emergency_cutoff {
                let limit = current.settings.emergency_cutoff_f;
                if !limit.is_finite() {
                    return Err(Denied::InvalidThermalLimit);
                }
                let limit = if limit > 400. {
                    limit
                } else {
                    EMERGENCY_TEMP_F
                };
                if current.live.temp_f >= limit { return Err(Denied::ChamberTooHot); }
                crate::control_intents::secondary_thermal_guard(current, limit)?;
            }
        }
        let guard = match plan.guard {
            HandlerGuard::EmergencyStop => PhysicalControlGuard::EmergencyStop,
            HandlerGuard::Idle {
                expected_active_slot,
                expected_profile,
            } => PhysicalControlGuard::Idle {
                expected_active_slot,
                expected_profile,
            },
            HandlerGuard::ProfileHeating {
                expected_active_slot,
                expected_profile,
                expected_session_started_at,
                expected_target_f,
                expected_total_s,
            } => PhysicalControlGuard::ProfileHeating {
                expected_active_slot,
                expected_profile,
                expected_session_started_at,
                expected_target_f,
                expected_total_s,
            },
        };
        // Timestamp belongs to the rendered affordance, NEVER refreshed on click.
        Ok((
            PhysicalControlScope::new(self.device.clone(), guard, self.rendered_ms),
            plan.op,
        ))
    }
    pub fn permits(
        &self,
        mode: Option<SessionMode>,
        live_launch: bool,
        closed: bool,
        current: &Snapshot,
        now: u64,
        pending_nonstop: bool,
        intent: ControlAction,
    ) -> bool {
        self.plan(
            mode,
            live_launch,
            closed,
            current,
            now,
            pending_nonstop,
            intent,
        )
        .is_ok()
    }
    /// Changes a local target draft only. Existing draft is validated against
    /// the current profile and device; stale drafts never migrate onto a new slot.
    pub fn edit_target(
        &self,
        mode: Option<SessionMode>,
        live_launch: bool,
        closed: bool,
        current: &Snapshot,
        now: u64,
        pending_nonstop: bool,
        existing: Option<&SetpointDraft>,
        edit: TargetEdit,
    ) -> Result<SetpointDraft, Denied> {
        self.check_render(
            mode,
            live_launch,
            closed,
            current,
            now,
            pending_nonstop,
            false,
        )?;
        let baseline = self.intents.setpoint_draft(
            ControlMode::CallerOwnedStore,
            current,
            now,
            pending_nonstop,
        )?;
        if edit == TargetEdit::Reset {
            let mut draft = baseline;
            if let Some(original) = current.reset_target_f {
                draft.set(original)?;
            }
            return Ok(draft);
        }
        let mut draft = if let Some(old) = existing {
            let mut reset = old.clone();
            reset.reset();
            if reset != baseline {
                return Err(Denied::ChangedProfile);
            }
            old.clone()
        } else {
            baseline
        };
        match edit {
            TargetEdit::Minus => draft.step(Step::Minus)?,
            TargetEdit::Plus => draft.step(Step::Plus)?,
            TargetEdit::Preset(v) => draft.set(v)?,
            TargetEdit::Reset | TargetEdit::Current => draft.reset(),
        }
        Ok(draft)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{
        fields::{ChamberType, Family, OpState},
        snapshot::{ConnStatus, DeviceInfo},
    };
    const T: u64 = 10000;
    fn fixture() -> Snapshot {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("fixture-id".into());
        s.device = Some(DeviceInfo {
            serial: "fixture-serial".into(),
            family: Family::Peak,
            chamber: ChamberType::Xl,
            ..Default::default()
        });
        s.active_slot = Some(0);
        s.live.state = OpState::Idle;
        s.live.temp_display_epoch = Some(3);
        s.live.updated_ms = T;
        s.live.temp_f = 70.;
        s.live.heater_raw_f = Some(70.);
        s.live.heater_raw_status = dewpoint_core::snapshot::HeaterRawStatus::Measured;
        s.live.battery_pct = 100.;
        s
    }
    #[test]
    fn stop_same_identity_even_stale_but_never_crosses_device() {
        let mut s = fixture();
        let mode = Some(SessionMode::CallerOwnedStore);
        assert!(RenderControl::capture(None, false, false, &s).is_none());
        assert!(
            RenderControl::capture(Some(SessionMode::SimulatorOnly), true, false, &s).is_none()
        );
        let key = RenderControl::capture(mode, true, false, &s).unwrap();
        s.live.stale = true;
        s.scan.scanning = true;
        assert!(matches!(
            key.plan(mode, true, false, &s, T + 5000, true, ControlAction::Stop),
            Ok((_, Op::Stop))
        ));
        s.connection.device_id = Some("other".into());
        assert!(
            key.plan(mode, true, false, &s, T, true, ControlAction::Stop)
                .is_err()
        );
    }
    #[test]
    fn reset_uses_pre_edit_target_but_requires_explicit_apply() {
        let mut s = fixture();
        s.profiles[0].temp_f = 485.00001;
        s.reset_target_f = Some(460.0);
        let mode = Some(SessionMode::CallerOwnedStore);
        let key = RenderControl::capture(mode, true, false, &s).unwrap();
        let draft = key.edit_target(mode, true, false, &s, T, false, None, TargetEdit::Reset).unwrap();
        assert_eq!(draft.value_f(), 460.0);
        assert_eq!(s.profiles[0].temp_f, 485.00001);
        assert!(matches!(key.plan(mode, true, false, &s, T, false, ControlAction::ApplyTarget(draft)),
            Ok((_, Op::QuickTemp { temp_f: 460.0 }))));
    }
    #[test]
    fn fresh_start_select_and_target_draft_bind_rendered_identity() {
        let s = fixture();
        let mode = Some(SessionMode::CallerOwnedStore);
        let key = RenderControl::capture(mode, true, false, &s).unwrap();
        assert!(matches!(
            key.plan(mode, true, false, &s, T, false, ControlAction::Start),
            Ok((_, Op::Start { slot: Some(0) }))
        ));
        assert!(matches!(
            key.plan(
                mode,
                true,
                false,
                &s,
                T,
                false,
                ControlAction::SelectSlot(1)
            ),
            Ok((_, Op::SelectSlot { slot: 1 }))
        ));
        let draft = key
            .edit_target(
                mode,
                true,
                false,
                &s,
                T,
                false,
                None,
                TargetEdit::Preset(500.),
            )
            .unwrap();
        assert!(matches!(
            key.plan(
                mode,
                true,
                false,
                &s,
                T,
                false,
                ControlAction::ApplyTarget(draft.clone())
            ),
            Ok((_, Op::QuickTemp { temp_f: 500. }))
        ));
        let mut changed = s.clone();
        changed.active_slot = Some(1);
        assert!(
            key.plan(
                mode,
                true,
                false,
                &changed,
                T,
                false,
                ControlAction::ApplyTarget(draft)
            )
            .is_err()
        );
        let mut later = s.clone();
        later.live.updated_ms = T + 4001;
        assert!(
            key.plan(
                mode,
                true,
                false,
                &later,
                T + 4001,
                false,
                ControlAction::Start
            )
            .is_err()
        );
    }
    #[test]
    fn relative_controls_require_same_session_and_rendered_target() {
        let mut s = fixture();
        let mode = Some(SessionMode::CallerOwnedStore);
        s.session.active = true;
        s.session.started_at = Some("fixture-start".into());
        s.live.heating = true;
        s.live.state = OpState::Active;
        s.live.target_f = 490.;
        s.live.total_s = 45.;
        s.live.elapsed_s = 10.;
        let key = RenderControl::capture(mode, true, false, &s).unwrap();
        assert!(matches!(
            key.plan(mode, true, false, &s, T, false, ControlAction::Boost),
            Ok((_, Op::Boost))
        ));
        s.live.target_f = 500.;
        assert!(
            key.plan(
                mode,
                true,
                false,
                &s,
                T,
                false,
                ControlAction::AdjustTemp(Step::Plus)
            )
            .is_err()
        );
    }
}
