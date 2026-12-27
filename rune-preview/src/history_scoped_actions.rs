//! Optional Rune local history confirmation model. The only mutation pathway is
//! ScopedHistoryBackend::dispatch_history, which must preserve the captured core
//! HistoryScope through the owned bridge. No fallback to unscoped Op dispatch.
use crate::{core_bridge::ActionId, engine_session::SessionMode};
use dewpoint_core::{
    engine::{HistoryClearEvidence, HistoryScope, Op},
    session::SessionRecord,
    snapshot::{SessionSummary, Snapshot},
};
use std::{fmt, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfirmationId(u64);
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmationView {
    Record {
        token: ConfirmationId,
        title: String,
        id: String,
        mode: SessionMode,
    },
    Clear {
        token: ConfirmationId,
        count: usize,
        not_in_snapshot: usize,
        mode: SessionMode,
    },
}
impl ConfirmationView {
    pub fn token(&self) -> ConfirmationId {
        match self {
            Self::Record { token, .. } | Self::Clear { token, .. } => *token,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryDenied {
    NotOwned,
    Busy,
    ActiveSession,
    Missing,
    Ambiguous,
    Incomplete,
    Changed,
    NoConfirmation,
    OldConfirmation,
    SequenceExhausted,
    Backend(String),
}
impl fmt::Display for HistoryDenied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Backend(e) => write!(f, "History action declined or not submitted: {e}"),
            Self::NotOwned => f.write_str("History action requires an explicitly owned session."),
            Self::Busy => {
                f.write_str("Wait for the pending action or dismiss the current confirmation.")
            }
            Self::ActiveSession => {
                f.write_str("History cannot be changed while recording or a curve is active.")
            }
            Self::Missing => f.write_str("The selected full historical record is missing."),
            Self::Ambiguous => f.write_str("The selected historical identity is ambiguous."),
            Self::Incomplete => {
                f.write_str("Complete authoritative history could not be captured.")
            }
            Self::Changed => {
                f.write_str("History changed; review the latest scope and confirm again.")
            }
            Self::NoConfirmation => f.write_str("There is no current confirmation."),
            Self::OldConfirmation => f.write_str("This confirmation is no longer current."),
            Self::SequenceExhausted => f.write_str("Confirmation sequence is exhausted."),
        }
    }
}
impl std::error::Error for HistoryDenied {}

/// Implement once in the owned UI backend. Capture methods must forward to
/// Engine::history_delete_scope/history_clear_evidence on the SAME owned Engine.
/// dispatch_history must enqueue only call_history_scoped, never Engine::call.
pub trait ScopedHistoryBackend {
    fn owned_mode(&self) -> Option<SessionMode>;
    fn is_closed(&self) -> bool;
    fn pending_count(&self) -> usize;
    fn snapshot(&self) -> Arc<Snapshot>;
    fn capture_record(&self, displayed: &SessionRecord) -> Result<HistoryScope, String>;
    fn capture_clear(&self) -> Result<HistoryClearEvidence, String>;
    fn dispatch_history(&mut self, scope: HistoryScope, op: Op) -> Result<ActionId, String>;
}

enum Pending {
    Record {
        token: ConfirmationId,
        mode: SessionMode,
        summary: SessionSummary,
        scope: HistoryScope,
    },
    Clear {
        token: ConfirmationId,
        mode: SessionMode,
        count: usize,
        visible_prefix: Vec<SessionSummary>,
        scope: HistoryScope,
    },
}
impl Pending {
    fn mode(&self) -> SessionMode {
        match self {
            Self::Record { mode, .. } | Self::Clear { mode, .. } => *mode,
        }
    }
    fn token(&self) -> ConfirmationId {
        match self {
            Self::Record { token, .. } | Self::Clear { token, .. } => *token,
        }
    }
}
// HistoryScope is deliberately not cloneable or printable.
pub struct ScopedHistoryActions {
    pending: Option<Pending>,
    next: u64,
}
impl Default for ScopedHistoryActions {
    fn default() -> Self {
        Self {
            pending: None,
            next: 1,
        }
    }
}
impl fmt::Debug for ScopedHistoryActions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopedHistoryActions")
            .field("has_confirmation", &self.pending.is_some())
            .finish_non_exhaustive()
    }
}
fn admit<B: ScopedHistoryBackend>(
    b: &B,
    live_launch: bool,
    s: &Snapshot,
) -> Result<SessionMode, HistoryDenied> {
    if b.is_closed() {
        return Err(HistoryDenied::NotOwned);
    }
    let mode = match b.owned_mode() {
        Some(SessionMode::SimulatorOnly) => SessionMode::SimulatorOnly,
        Some(SessionMode::CallerOwnedStore) if live_launch => SessionMode::CallerOwnedStore,
        _ => return Err(HistoryDenied::NotOwned),
    };
    if b.pending_count() != 0 {
        return Err(HistoryDenied::Busy);
    }
    if s.live.heating || s.live.state.is_heating() || s.session.active || s.curve_run.is_some() {
        return Err(HistoryDenied::ActiveSession);
    }
    Ok(mode)
}
fn unique<'a>(s: &'a Snapshot, id: &str) -> Result<&'a SessionSummary, HistoryDenied> {
    if id.trim().is_empty() {
        return Err(HistoryDenied::Missing);
    }
    let mut found = s.sessions.iter().filter(|r| r.id == id);
    let r = found.next().ok_or(HistoryDenied::Missing)?;
    if found.next().is_some() {
        return Err(HistoryDenied::Ambiguous);
    }
    Ok(r)
}
fn visible_matches(s: &Snapshot, all: &[SessionSummary]) -> bool {
    s.stats.total_sessions as usize == all.len()
        && s.sessions.len() == all.len().min(300)
        && s.sessions.as_slice() == &all[..s.sessions.len()]
}
impl ScopedHistoryActions {
    fn token(&mut self) -> Result<ConfirmationId, HistoryDenied> {
        let token = ConfirmationId(self.next);
        self.next = self
            .next
            .checked_add(1)
            .ok_or(HistoryDenied::SequenceExhausted)?;
        Ok(token)
    }
    pub fn request_delete<B: ScopedHistoryBackend>(
        &mut self,
        b: &B,
        live_launch: bool,
        selected_id: &str,
        displayed: &SessionRecord,
    ) -> Result<ConfirmationId, HistoryDenied> {
        if self.pending.is_some() {
            return Err(HistoryDenied::Busy);
        }
        let s = b.snapshot();
        let mode = admit(b, live_launch, &s)?;
        if selected_id != displayed.id {
            return Err(HistoryDenied::Changed);
        }
        let summary = unique(&s, selected_id)?;
        if *summary != SessionSummary::from(displayed) {
            return Err(HistoryDenied::Changed);
        }
        // Full record evidence is captured BEFORE confirmation. The host hashes
        // the entire authoritative selected record, not merely the summary.
        let scope = b
            .capture_record(displayed)
            .map_err(HistoryDenied::Backend)?;
        let token = self.token()?;
        self.pending = Some(Pending::Record {
            token,
            mode,
            summary: summary.clone(),
            scope,
        });
        Ok(token)
    }
    pub fn request_clear<B: ScopedHistoryBackend>(
        &mut self,
        b: &B,
        live_launch: bool,
    ) -> Result<ConfirmationId, HistoryDenied> {
        if self.pending.is_some() {
            return Err(HistoryDenied::Busy);
        }
        let s = b.snapshot();
        let mode = admit(b, live_launch, &s)?;
        // Never construct a clear scope from Snapshot's capped list.
        if s.stats.total_sessions == 0 {
            return Err(HistoryDenied::Missing);
        }
        let evidence = b.capture_clear().map_err(HistoryDenied::Backend)?;
        if evidence.sessions.is_empty() {
            return Err(HistoryDenied::Missing);
        }
        if !visible_matches(&s, &evidence.sessions) {
            return Err(HistoryDenied::Changed);
        }
        let count = evidence.sessions.len();
        let scope = evidence.into_scope();
        let token = self.token()?;
        self.pending = Some(Pending::Clear {
            token,
            mode,
            count,
            visible_prefix: s.sessions.clone(),
            scope,
        });
        Ok(token)
    }
    pub fn confirmation(&self) -> Option<ConfirmationView> {
        match self.pending.as_ref()? {
            Pending::Record {
                token,
                mode,
                summary,
                ..
            } => Some(ConfirmationView::Record {
                token: *token,
                title: summary.title.clone(),
                id: summary.id.clone(),
                mode: *mode,
            }),
            Pending::Clear {
                token,
                mode,
                count,
                visible_prefix,
                ..
            } => Some(ConfirmationView::Clear {
                token: *token,
                count: *count,
                not_in_snapshot: count.saturating_sub(visible_prefix.len()),
                mode: *mode,
            }),
        }
    }
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    /// Caller must also check that the actual confirmation overlay is open.
    /// The handler should capture token from the rendered modal, not look up the
    /// current token at click time. Every valid confirm consumes the scope once,
    /// even on queue refusal. No recapture/retry/replay.
    pub fn confirm<B: ScopedHistoryBackend>(
        &mut self,
        b: &mut B,
        live_launch: bool,
        token: ConfirmationId,
    ) -> Result<ActionId, HistoryDenied> {
        let p = self.pending.as_ref().ok_or(HistoryDenied::NoConfirmation)?;
        if p.token() != token {
            return Err(HistoryDenied::OldConfirmation);
        }
        let p = self.pending.take().expect("checked confirmation");
        let s = b.snapshot();
        let mode = admit(b, live_launch, &s)?;
        if mode != p.mode() {
            return Err(HistoryDenied::NotOwned);
        }
        let (scope, op) = match p {
            Pending::Record { summary, scope, .. } => {
                if unique(&s, &summary.id)? != &summary {
                    return Err(HistoryDenied::Changed);
                }
                (scope, Op::DeleteSession { id: summary.id })
            }
            Pending::Clear {
                count,
                visible_prefix,
                scope,
                ..
            } => {
                if s.stats.total_sessions as usize != count || s.sessions != visible_prefix {
                    return Err(HistoryDenied::Changed);
                }
                // Hidden changes cannot be detected from this snapshot. The Host
                // checks every captured fingerprint under the mutation lock.
                (scope, Op::ClearSessions)
            }
        };
        b.dispatch_history(scope, op)
            .map_err(HistoryDenied::Backend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{engine::Engine, store::Store};
    struct FakeOwned {
        engine: Engine,
        mode: Option<SessionMode>,
        closed: bool,
        pending: usize,
        captures: std::cell::Cell<usize>,
        queued: Option<(HistoryScope, Op)>,
    }
    fn record(id: &str) -> SessionRecord {
        SessionRecord::new(id, "2000-01-01T00:00:00Z", "2000-01-01T00:00:45Z")
    }
    fn new_engine(records: Vec<SessionRecord>) -> Engine {
        let mut store = Store::load_in_memory();
        store.data.sessions = records;
        Engine::spawn(store)
    }
    fn owned(records: Vec<SessionRecord>) -> FakeOwned {
        FakeOwned {
            engine: new_engine(records),
            mode: Some(SessionMode::SimulatorOnly),
            closed: false,
            pending: 0,
            captures: std::cell::Cell::new(0),
            queued: None,
        }
    }
    impl ScopedHistoryBackend for FakeOwned {
        fn owned_mode(&self) -> Option<SessionMode> {
            self.mode
        }
        fn is_closed(&self) -> bool {
            self.closed
        }
        fn pending_count(&self) -> usize {
            self.pending
        }
        fn snapshot(&self) -> Arc<Snapshot> {
            self.engine.snapshot()
        }
        fn capture_record(&self, d: &SessionRecord) -> Result<HistoryScope, String> {
            self.captures.set(self.captures.get() + 1);
            self.engine
                .history_delete_scope(d)
                .map_err(|e| e.to_string())
        }
        fn capture_clear(&self) -> Result<HistoryClearEvidence, String> {
            self.captures.set(self.captures.get() + 1);
            self.engine
                .history_clear_evidence()
                .map_err(|e| e.to_string())
        }
        fn dispatch_history(&mut self, s: HistoryScope, o: Op) -> Result<ActionId, String> {
            if self.queued.is_some() {
                return Err("queue already occupied".into());
            }
            self.queued = Some((s, o));
            Ok(ActionId(42))
        }
    }
    impl FakeOwned {
        async fn apply(&mut self) -> Result<(), String> {
            let (s, o) = self.queued.take().expect("queued scope");
            self.engine
                .call_history_scoped(s, o)
                .await
                .map_err(|e| e.to_string())
        }
    }
    #[tokio::test]
    async fn confirms_same_capture_once_and_never_reacquires() {
        let r = record("a");
        let mut b = owned(vec![r.clone(), record("b")]);
        let mut a = ScopedHistoryActions::default();
        let t = a.request_delete(&b, false, "a", &r).unwrap();
        assert_eq!(b.captures.get(), 1);
        assert!(b.queued.is_none());
        assert_eq!(a.confirm(&mut b, false, t).unwrap(), ActionId(42));
        assert_eq!(b.captures.get(), 1);
        assert_eq!(
            a.confirm(&mut b, false, t),
            Err(HistoryDenied::NoConfirmation)
        );
        b.apply().await.unwrap();
        assert_eq!(b.engine.store_data().sessions.len(), 1);
        assert_eq!(b.engine.snapshot().sessions[0].id, "b");
    }
    #[tokio::test]
    async fn modal_token_and_owner_gates_are_fail_closed() {
        let r = record("a");
        let mut b = owned(vec![r.clone()]);
        let mut a = ScopedHistoryActions::default();
        b.mode = Some(SessionMode::CallerOwnedStore);
        assert_eq!(
            a.request_delete(&b, false, "a", &r),
            Err(HistoryDenied::NotOwned)
        );
        let old = a.request_delete(&b, true, "a", &r).unwrap();
        a.cancel();
        let current = a.request_delete(&b, true, "a", &r).unwrap();
        assert_ne!(old, current);
        assert_eq!(
            a.confirm(&mut b, true, old),
            Err(HistoryDenied::OldConfirmation)
        );
        assert!(b.queued.is_none());
        assert!(a.confirmation().is_some());
        b.closed = true;
        assert_eq!(
            a.confirm(&mut b, true, current),
            Err(HistoryDenied::NotOwned)
        );
        assert!(a.confirmation().is_none());
        assert!(b.queued.is_none());
    }
    #[tokio::test]
    async fn exact_full_record_capture_refuses_modified_non_summary_field() {
        let r = record("a");
        let b = owned(vec![r.clone()]);
        let mut a = ScopedHistoryActions::default();
        let mut changed = r.clone();
        changed.device_serial = "different".into();
        assert_eq!(SessionSummary::from(&r), SessionSummary::from(&changed));
        assert!(matches!(
            a.request_delete(&b, false, "a", &changed),
            Err(HistoryDenied::Backend(_))
        ));
        assert!(a.confirmation().is_none());
    }
    #[tokio::test]
    async fn scope_rejects_wrong_engine_even_when_visible_snapshot_is_identical() {
        let r = record("a");
        let mut b = owned(vec![r.clone()]);
        let mut a = ScopedHistoryActions::default();
        let t = a.request_delete(&b, false, "a", &r).unwrap();
        b.engine = new_engine(vec![r.clone()]);
        a.confirm(&mut b, false, t).unwrap();
        assert!(b.apply().await.is_err());
        assert_eq!(b.engine.store_data().sessions.len(), 1);
        assert_eq!(b.captures.get(), 1);
    }
    #[tokio::test]
    async fn hidden_record_counts_are_complete_and_stale_core_scope_cannot_clear() {
        let records = (0..301).map(|i| record(&format!("session-{i}"))).collect();
        let mut b = owned(records);
        let mut a = ScopedHistoryActions::default();
        let t = a.request_clear(&b, false).unwrap();
        assert!(matches!(
            a.confirmation(),
            Some(ConfirmationView::Clear {
                count: 301,
                not_in_snapshot: 1,
                ..
            })
        ));
        a.confirm(&mut b, false, t).unwrap();
        // An independently submitted synthetic legacy delete after confirmation
        // invalidates the queued scope even though the UI did not recapture it.
        b.engine
            .call(Op::DeleteSession {
                id: "session-300".into(),
            })
            .await
            .unwrap();
        assert!(b.apply().await.is_err());
        assert_eq!(b.engine.store_data().sessions.len(), 300);
        assert_eq!(b.captures.get(), 1);
    }
    #[tokio::test]
    async fn stale_visible_list_and_busy_state_prevent_queueing() {
        let r = record("a");
        let mut b = owned(vec![r.clone(), record("b")]);
        let mut a = ScopedHistoryActions::default();
        let t = a.request_clear(&b, false).unwrap();
        b.engine
            .call(Op::DeleteSession { id: "b".into() })
            .await
            .unwrap();
        assert_eq!(a.confirm(&mut b, false, t), Err(HistoryDenied::Changed));
        assert!(b.queued.is_none());
        let t = a.request_delete(&b, false, "a", &r).unwrap();
        b.pending = 1;
        assert_eq!(a.confirm(&mut b, false, t), Err(HistoryDenied::Busy));
        assert!(b.queued.is_none());
        assert!(a.confirmation().is_none());
    }
}
