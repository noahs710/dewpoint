//! Local UI ownership facade. Preview stays inert; owning a simulator needs an explicit owner.
//! The Rune State receives a handle, while the caller retains the only shutdown token outside
//! the event loop. No Drop implementation dispatches a hardware command or claims shutdown.
use crate::{
    core_bridge::{ActionEvidence, ActionId, BridgeMode, CoreBridge, DispatchError},
    engine_session::{EngineSession, SessionError, SessionMode, ShutdownReport},
};
use dewpoint_core::{
    display_temp::DisplayTemperatureState,
    engine::{
        CurveRunScope, HistoryClearEvidence, HistoryScope, Op, PhysicalControlScope,
        PhysicalDeviceScope,
    },
    snapshot::Snapshot,
};
#[cfg(test)]
use crate::core_bridge::ActionResult;
use std::{cell::RefCell, fmt, rc::Rc, sync::Arc, time::Duration};

#[derive(Debug)]
pub enum UiDispatchError {
    Bridge(DispatchError),
    Session(SessionError),
    OwnerClosed,
}
impl fmt::Display for UiDispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bridge(e) => e.fmt(f),
            Self::Session(e) => e.fmt(f),
            Self::OwnerClosed => f.write_str("The UI engine owner has been closed."),
        }
    }
}
impl std::error::Error for UiDispatchError {}

struct Slot {
    session: Option<EngineSession>,
    /// Read-only last observation, not a live connection after the owner is removed.
    last_observed: Arc<Snapshot>,
}

#[derive(Debug)]
pub struct SessionHandle {
    slot: Rc<RefCell<Slot>>,
    mode: SessionMode,
}
impl fmt::Debug for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Slot")
            .field("owned", &self.session.is_some())
            .finish_non_exhaustive()
    }
}
/// Distinct uncloneable token held outside the runtime; consuming shutdown cannot be raced by UI.
#[derive(Debug)]
pub struct SessionOwner {
    slot: Rc<RefCell<Slot>>,
}
impl SessionOwner {
    pub fn shutdown(self, budget: Duration) -> Option<ShutdownReport> {
        let session = {
            let mut slot = self.slot.borrow_mut();
            if let Some(s) = &slot.session {
                let latest = s.snapshot();
                slot.last_observed = latest;
            }
            slot.session.take()
        };
        session.map(|s| s.shutdown(budget))
    }
}

#[derive(Debug)]
pub enum UiBackend {
    Preview(CoreBridge),
    Owned(SessionHandle),
}
impl UiBackend {
    pub fn preview_with_snapshot(snapshot: Snapshot) -> Self {
        Self::Preview(CoreBridge::preview_with_snapshot(snapshot))
    }
    pub fn owned(session: EngineSession) -> (Self, SessionOwner) {
        let mode = session.mode();
        let observed = session.snapshot();
        let slot = Rc::new(RefCell::new(Slot {
            session: Some(session),
            last_observed: observed,
        }));
        (
            Self::Owned(SessionHandle {
                slot: slot.clone(),
                mode,
            }),
            SessionOwner { slot },
        )
    }
    pub fn install_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        if let Self::Owned(h) = self {
            if let Some(owner) = h.slot.borrow_mut().session.as_mut() {
                owner.install_wake(wake);
            }
        }
    }
    pub fn owned_mode(&self) -> Option<SessionMode> {
        match self {
            Self::Preview(_) => None,
            Self::Owned(h) => Some(h.mode),
        }
    }
    pub fn mode(&self) -> BridgeMode {
        match self {
            Self::Preview(x) => x.mode(),
            Self::Owned(_) => BridgeMode::Attached,
        }
    }
    pub fn is_closed(&self) -> bool {
        match self {
            Self::Preview(x) => x.is_closed(),
            Self::Owned(h) => h.slot.borrow().session.is_none(),
        }
    }
    pub(crate) fn owned_store_copy(&self) -> Option<dewpoint_core::store::StoreData> {
        match self {
            Self::Owned(h) => h.slot.borrow().session.as_ref()?.owned_store_copy(),
            _ => None,
        }
    }
    pub(crate) fn session_index(&self) -> Vec<dewpoint_core::session::SessionIndex> {
        match self {
            Self::Owned(h) => h.slot.borrow().session.as_ref().map(|s| s.session_index()).unwrap_or_default(),
            _ => Vec::new(),
        }
    }
    pub(crate) fn owned_session_detail(
        &self,
        id: &str,
    ) -> Option<dewpoint_core::session::SessionRecord> {
        match self {
            Self::Owned(h) => h.slot.borrow().session.as_ref()?.owned_session_detail(id),
            _ => None,
        }
    }
    pub(crate) fn has_live_services(&self) -> bool {
        match self {
            Self::Owned(h) => h
                .slot
                .borrow()
                .session
                .as_ref()
                .is_some_and(EngineSession::has_live_services),
            _ => false,
        }
    }
    pub(crate) fn service_pending(&self) -> bool {
        match self {
            Self::Owned(h) => h
                .slot
                .borrow()
                .session
                .as_ref()
                .is_some_and(EngineSession::service_pending),
            _ => false,
        }
    }
    pub(crate) fn request_service(
        &mut self,
        request: crate::live_service_host_candidate::HostRequest,
    ) -> Result<(), String> {
        match self {
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .ok_or("Owner closed")?
                .request_service(request),
            _ => Err("Preview cannot access services".into()),
        }
    }
    pub(crate) fn poll_service(
        &mut self,
    ) -> Option<
        Result<
            crate::live_service_host_candidate::HostReply,
            crate::live_service_host_candidate::HostError,
        >,
    > {
        match self {
            Self::Owned(h) => h.slot.borrow_mut().session.as_mut()?.poll_service(),
            _ => None,
        }
    }
    pub fn snapshot(&self) -> Arc<Snapshot> {
        match self {
            Self::Preview(x) => x.snapshot(),
            Self::Owned(h) => {
                let slot = h.slot.borrow();
                slot.session
                    .as_ref()
                    .map(EngineSession::snapshot)
                    .unwrap_or_else(|| slot.last_observed.clone())
            }
        }
    }
    pub fn temperature_display(&self) -> DisplayTemperatureState {
        match self {
            Self::Preview(x) => x.temperature_display(),
            Self::Owned(h) => h
                .slot
                .borrow()
                .session
                .as_ref()
                .map(EngineSession::temperature_display)
                .unwrap_or_default(),
        }
    }
    pub fn pending_count(&self) -> usize {
        match self {
            Self::Preview(x) => x.pending_count(),
            Self::Owned(h) => h
                .slot
                .borrow()
                .session
                .as_ref()
                .map(EngineSession::pending_count)
                .unwrap_or(0),
        }
    }
    /// An action revision is only valid for an explicitly owned, open session.
    /// Preview and a closed owner can never arm a physical voice confirmation.
    pub(crate) fn action_revision(&self)->Option<u64> {
        match self {
            Self::Owned(h)=>h.slot.borrow().session.as_ref()?.action_revision(),
            Self::Preview(_)=>None,
        }
    }

    pub(crate) fn pending_device(&self) -> Option<(ActionId, crate::core_bridge::PendingDevice)> {
        match self {
            Self::Preview(x) => x.pending_device(),
            Self::Owned(h) => h.slot.borrow().session.as_ref()?.pending_device(),
        }
    }

    pub fn dispatch(&mut self, op: Op) -> Result<ActionId, UiDispatchError> {
        match self {
            Self::Preview(x) => x.dispatch(op).map_err(UiDispatchError::Bridge),
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .ok_or(UiDispatchError::OwnerClosed)?
                .dispatch(op)
                .map_err(UiDispatchError::Session),
        }
    }
    pub(crate) fn dispatch_control_scoped(
        &mut self,
        scope: PhysicalControlScope,
        op: Op,
    ) -> Result<ActionId, UiDispatchError> {
        match self {
            Self::Preview(_) => Err(UiDispatchError::Bridge(
                DispatchError::PhysicalScopeRequiresOwnedLive,
            )),
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .ok_or(UiDispatchError::OwnerClosed)?
                .dispatch_control_scoped(scope, op)
                .map_err(UiDispatchError::Session),
        }
    }
    pub(crate) fn dispatch_curve_scoped(
        &mut self,
        scope: CurveRunScope,
        op: Op,
    ) -> Result<ActionId, UiDispatchError> {
        match self {
            Self::Preview(_) => Err(UiDispatchError::Bridge(
                DispatchError::PhysicalScopeRequiresOwnedLive,
            )),
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .ok_or(UiDispatchError::OwnerClosed)?
                .dispatch_curve_scoped(scope, op)
                .map_err(UiDispatchError::Session),
        }
    }
    pub(crate) fn capture_curve_run(
        &self,
        displayed: &Snapshot,
        curve: &dewpoint_core::curve::Curve,
    ) -> Result<CurveRunScope, String> {
        match self {
            Self::Preview(_) => Err("Preview has no curve owner".into()),
            Self::Owned(h) => h
                .slot
                .borrow()
                .session
                .as_ref()
                .ok_or("Owner closed")?
                .capture_curve_run(displayed, curve),
        }
    }
    pub(crate) fn dispatch_history_scoped(
        &mut self,
        scope: HistoryScope,
        op: Op,
    ) -> Result<ActionId, UiDispatchError> {
        match self {
            Self::Preview(_) => Err(UiDispatchError::Bridge(
                DispatchError::PhysicalScopeRequiresOwnedLive,
            )),
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .ok_or(UiDispatchError::OwnerClosed)?
                .dispatch_history_scoped(scope, op)
                .map_err(UiDispatchError::Session),
        }
    }
    pub(crate) fn capture_history_delete(
        &self,
        displayed: &dewpoint_core::session::SessionRecord,
    ) -> Result<HistoryScope, String> {
        match self {
            Self::Preview(_) => Err("Preview has no owned history".into()),
            Self::Owned(h) => h
                .slot
                .borrow()
                .session
                .as_ref()
                .ok_or("Owner closed")?
                .history_delete_scope(displayed),
        }
    }
    pub(crate) fn capture_history_clear(&self) -> Result<HistoryClearEvidence, String> {
        match self {
            Self::Preview(_) => Err("Preview has no owned history".into()),
            Self::Owned(h) => h
                .slot
                .borrow()
                .session
                .as_ref()
                .ok_or("Owner closed")?
                .history_clear_evidence(),
        }
    }
    pub fn dispatch_scoped(
        &mut self,
        scope: PhysicalDeviceScope,
        op: Op,
    ) -> Result<ActionId, UiDispatchError> {
        match self {
            Self::Preview(_) => Err(UiDispatchError::Bridge(
                DispatchError::PhysicalScopeRequiresOwnedLive,
            )),
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .ok_or(UiDispatchError::OwnerClosed)?
                .dispatch_scoped(scope, op)
                .map_err(UiDispatchError::Session),
        }
    }
    pub fn poll_evidence(&mut self) -> Vec<ActionEvidence> {
        match self {
            Self::Preview(x) => x.poll_evidence(),
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .map(EngineSession::poll_evidence)
                .unwrap_or_default(),
        }
    }
    #[cfg(test)]
    pub fn poll_completions(&mut self) -> Vec<ActionResult> {
        match self {
            Self::Preview(x) => x.poll_completions(),
            Self::Owned(h) => h
                .slot
                .borrow_mut()
                .session
                .as_mut()
                .map(EngineSession::poll_completions)
                .unwrap_or_default(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core_bridge::ActionOutcome, engine_session::DisconnectReceipt};
    use dewpoint_core::engine::SettingsPatch;
    #[test]
    fn helper_owner_uses_only_in_memory_and_closes_admission() {
        let (mut backend, owner) = UiBackend::owned(EngineSession::temporary_in_memory().unwrap());
        assert_eq!(backend.mode(), BridgeMode::Attached);
        assert_eq!(backend.owned_mode(), Some(SessionMode::SimulatorOnly));
        assert!(!backend.snapshot().scan.scanning);
        assert!(matches!(
            backend.dispatch(Op::Scan),
            Err(UiDispatchError::Session(
                SessionError::SimulatorPhysicalAction
            ))
        ));
        let old = backend.snapshot().settings.auto_record;
        let id = backend
            .dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
                auto_record: Some(!old),
                ..Default::default()
            })))
            .unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(2);
        let result = loop {
            if let Some(result) = backend.poll_completions().into_iter().find(|r| r.id == id) {
                break result;
            }
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(result.outcome, Ok(ActionOutcome::EngineAccepted));
        assert_eq!(backend.snapshot().settings.auto_record, !old);
        let report = owner.shutdown(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            report.disconnect,
            DisconnectReceipt::EngineAccepted { .. }
        ));
        assert!(backend.is_closed());
        assert!(matches!(
            backend.dispatch(Op::Disconnect),
            Err(UiDispatchError::OwnerClosed)
        ));
        assert_eq!(backend.pending_count(), 0);
    }
}
