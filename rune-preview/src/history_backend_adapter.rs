// Promote alongside the owned bridge methods listed in README; not active yet.
use crate::history_scoped_actions::ScopedHistoryBackend;
use crate::{core_bridge::ActionId, engine_session::SessionMode, ui_backend::UiBackend};
use dewpoint_core::{
    engine::{HistoryClearEvidence, HistoryScope, Op},
    session::SessionRecord,
    snapshot::Snapshot,
};
use std::sync::Arc;

impl ScopedHistoryBackend for UiBackend {
    fn owned_mode(&self) -> Option<SessionMode> {
        UiBackend::owned_mode(self)
    }
    fn is_closed(&self) -> bool {
        UiBackend::is_closed(self)
    }
    fn pending_count(&self) -> usize {
        UiBackend::pending_count(self)
    }
    fn snapshot(&self) -> Arc<Snapshot> {
        UiBackend::snapshot(self)
    }
    fn capture_record(&self, displayed: &SessionRecord) -> Result<HistoryScope, String> {
        self.capture_history_delete(displayed)
    }
    fn capture_clear(&self) -> Result<HistoryClearEvidence, String> {
        self.capture_history_clear()
    }
    fn dispatch_history(&mut self, scope: HistoryScope, op: Op) -> Result<ActionId, String> {
        self.dispatch_history_scoped(scope, op)
            .map_err(|e| e.to_string())
    }
}
