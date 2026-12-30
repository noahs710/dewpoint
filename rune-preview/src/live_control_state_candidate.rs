//! Isolated State wiring draft. Integrate only after the optional scoped
//! Engine/bridge API, explicit --live owner flag and physical admission tests
//! have been accepted. Never call from rendering, automatic polling or startup.
use crate::{
    State, engine_session::SessionMode, lantern_view_model::LanternViewModel,
    live_device_control_candidate as gate,
};
use dewpoint_core::{
    engine::{Op, PhysicalControlGuard, PhysicalControlScope, PhysicalDeviceScope},
    snapshot::Snapshot,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightingIntent {
    Select,
    Start,
    Stop,
    Params,
    Brightness,
    Stealth(bool),
    RunShow(String),
    StopShow,
}

impl State {
    fn live_device_context<'a>(&self, snapshot: &'a Snapshot) -> gate::Context<'a> {
        let owner = match self.bridge.owned_mode() {
            None => gate::Owner::Preview,
            Some(SessionMode::SimulatorOnly) => gate::Owner::SimulatorOnly,
            Some(SessionMode::CallerOwnedStore) if self.live_launch => gate::Owner::ExplicitLive,
            Some(SessionMode::CallerOwnedStore) => gate::Owner::StoreNotAuthorized,
        };
        gate::Context {
            owner,
            closed: self.bridge.is_closed(),
            pending: self.bridge.pending_count(),
            snapshot,
        }
    }

    /// Render obtains an identity-bound key only in the confirmed explicit
    /// physical branch. The key is a stale-click discriminator, not a lease.
    pub(crate) fn live_device_control_key(&self, snapshot: &Snapshot) -> Option<gate::ControlKey> {
        let key = gate::capture(self.live_device_context(snapshot)).ok()?;
        key.physical().then_some(key)
    }

    fn checked_live_scope(
        &self,
        expected: &gate::ControlKey,
        snapshot: &Snapshot,
    ) -> Result<PhysicalDeviceScope, String> {
        if !expected.physical() {
            return Err("Physical device action requires explicit live ownership.".into());
        }
        gate::recheck(expected, self.live_device_context(snapshot))
            .map_err(|d| format!("Live device action not admitted: {d:?}"))?;
        PhysicalDeviceScope::from_snapshot(snapshot)
            .ok_or_else(|| "Physical device identity not verified.".into())
    }

    fn submit_live_scoped(&mut self, scope: PhysicalDeviceScope, op: Op) -> Result<(), String> {
        // New optional UiBackend method must fail closed for Preview,
        // SimulatorOnly, closed owner or a missing Engine scoped route.
        let _id = self
            .bridge
            .dispatch_scoped(scope, op)
            .map_err(|e| e.to_string())?;
        self.action_note = None;
        self.last_action = None;
        self.last_tracked = None;
        self.refresh();
        Ok(())
    }

    /// Called only by an explicit physical Select button carrying the exact
    /// render-time ControlKey, never by selecting a local profile draft.
    pub(crate) fn request_live_profile_select(&mut self, expected: &gate::ControlKey, slot: u8) {
        let snap = self.bridge.snapshot();
        let result = (|| -> Result<(), String> {
            let scope = self.checked_live_scope(expected, &snap)?;
            let op = self
                .profile_model
                .request_select(&snap, slot)
                .map_err(|d| format!("Profile select unavailable: {d:?}"))?;
            if !gate::profile_operation(&op) {
                return Err("Profile selection did not produce an admitted operation.".into());
            }
            gate::authorize(
                expected,
                self.live_device_context(&self.bridge.snapshot()),
                &op,
            )
            .map_err(|d| format!("Live device action changed: {d:?}"))?;
            // SelectSlot is a control-scoped operation (Idle guard on the
            // active slot + exact target profile), exactly as Control Deck
            // dispatches it. The plain device-scope route rejects it.
            let mut matching = snap.profiles.iter().filter(|p| p.slot == slot);
            let expected_profile = matching
                .next()
                .filter(|_| matching.next().is_none())
                .ok_or("Saved slot is not uniquely available on the device.")?
                .clone();
            let control_scope = PhysicalControlScope::new(
                scope,
                PhysicalControlGuard::Idle {
                    expected_active_slot: snap.active_slot,
                    expected_profile,
                },
                snap.live.updated_ms,
            );
            let id = self
                .bridge
                .dispatch_control_scoped(control_scope, op)
                .map_err(|e| e.to_string())?;
            self.physical_pending.insert(id);
            self.action_note = None;
            self.last_action = None;
            self.last_tracked = None;
            self.refresh();
            Ok(())
        })();
        if let Err(e) = result {
            self.action_note = Some(e);
        }
    }

    /// Explicit physical Save. Retain canonical readback tracking and failure
    /// draft handling; no auto-select and no optimistic saved-state changes.
    pub(crate) fn request_live_profile_save(&mut self, expected: &gate::ControlKey, slot: u8) {
        let snap = self.bridge.snapshot();
        let scope = match self.checked_live_scope(expected, &snap) {
            Ok(scope) => scope,
            Err(e) => {
                self.action_note = Some(e);
                return;
            }
        };
        if !self
            .profile_text
            .permit_save(&self.profile_model, &snap, slot)
        {
            self.action_note =
                Some("Complete and validate profile draft text before saving.".into());
            return;
        }
        let (token, op) = match self.profile_model.request_live_save(&snap, slot) {
            Ok(req) => req,
            Err(e) => {
                self.action_note = Some(format!("Profile save unavailable: {e:?}"));
                return;
            }
        };
        let now = self.bridge.snapshot();
        if !matches!(op, Op::SaveProfileIfCurrent { .. })
            || gate::authorize(expected, self.live_device_context(&now), &op).is_err()
        {
            let message =
                "Device identity or admission changed before save; draft retained.".to_string();
            let _ = self
                .profile_model
                .complete_save(token, Err(message.clone()), &now);
            self.action_note = Some(message);
            return;
        }
        if !self.profile_model.pending_save_matches(token, &now) {
            let message = "Saved slot changed before save; no write was queued. Review the draft.".to_string();
            let _ = self.profile_model.complete_save(token, Err(message.clone()), &now);
            self.action_note = Some(message);
            return;
        }
        let id = match self.bridge.dispatch_scoped(scope, op.clone()) {
            Ok(id) => id,
            Err(e) => {
                let _ = self
                    .profile_model
                    .complete_save(token, Err(e.to_string()), &now);
                self.action_note = Some(e.to_string());
                return;
            }
        };
        if let Err(e) = self.action_tracker.profile(id, token, &op) {
            let _ = self.profile_model.complete_save(
                token,
                Err(format!("Untracked profile action: {e:?}")),
                &now,
            );
            self.action_note = Some(
                "Save admitted but receipt tracking failed; verify readback before retry.".into(),
            );
            return;
        }
        self.action_note = None;
        self.last_action = None;
        self.last_tracked = None;
        self.refresh();
    }

    /// Receives a UI intent, not a caller-built raw op. The existing lantern
    /// model validates current capability, catalogue IDs, draft fields and
    /// exact connection before producing its existing core operation.
    pub(crate) fn request_live_lighting(
        &mut self,
        expected: &gate::ControlKey,
        intent: LightingIntent,
    ) {
        let snap = self.bridge.snapshot();
        let outcome = (|| -> Result<(), String> {
            let scope = self.checked_live_scope(expected, &snap)?;
            let op = match intent {
                LightingIntent::Select => self.lantern_model.request_select(&snap),
                LightingIntent::Start => self.lantern_model.request_start(&snap),
                LightingIntent::Stop => LanternViewModel::request_stop(&snap),
                LightingIntent::Params => self.lantern_model.request_params(&snap),
                LightingIntent::Brightness => self.lantern_model.request_brightness(&snap),
                LightingIntent::Stealth(on) => LanternViewModel::request_stealth(&snap, on),
                LightingIntent::RunShow(id) => LanternViewModel::request_run_show(&snap, &id),
                LightingIntent::StopShow => LanternViewModel::request_stop_show(&snap),
            }
            .map_err(|d| format!("Lighting action unavailable: {d:?}"))?;
            if !gate::lighting_operation(&op) {
                return Err("Lighting intent did not produce an admitted operation.".into());
            }
            gate::authorize(
                expected,
                self.live_device_context(&self.bridge.snapshot()),
                &op,
            )
            .map_err(|d| format!("Device action changed: {d:?}"))?;
            self.submit_live_scoped(scope, op)
        })();
        if let Err(e) = outcome {
            self.action_note = Some(e);
        }
    }
}
