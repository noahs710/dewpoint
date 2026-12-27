//! Local history destructive-action guard. No I/O, Store access or command dispatch.
//! Confirmation captures the exact displayed record (or complete visible list) and revalidates
//! current state at click. Incomplete/capped snapshots cannot authorize clear-all.
use crate::engine_session::SessionMode;
use dewpoint_core::{
    engine::Op,
    snapshot::{SessionSummary, Snapshot},
};
#[derive(Debug, Clone, PartialEq)]
enum Pending {
    Record(SessionSummary),
    Clear(Vec<SessionSummary>),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryDenied {
    NotOwned,
    Busy,
    ActiveSession,
    Missing,
    Ambiguous,
    Incomplete,
    Changed,
    NoConfirmation,
}
#[derive(Debug, Default)]
pub struct HistoryActions {
    pending: Option<Pending>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmationView {
    Record { title: String, id: String },
    Clear { count: usize },
}
fn admit(
    mode: Option<SessionMode>,
    live_launch: bool,
    s: &Snapshot,
    pending: usize,
) -> Result<(), HistoryDenied> {
    if !matches!(mode, Some(SessionMode::SimulatorOnly))
        && !(mode == Some(SessionMode::CallerOwnedStore) && live_launch)
    {
        return Err(HistoryDenied::NotOwned);
    }
    if pending != 0 {
        return Err(HistoryDenied::Busy);
    }
    if s.live.heating || s.session.active || s.curve_run.is_some() {
        return Err(HistoryDenied::ActiveSession);
    }
    Ok(())
}
fn unique<'a>(s: &'a Snapshot, id: &str) -> Result<&'a SessionSummary, HistoryDenied> {
    if id.is_empty() {
        return Err(HistoryDenied::Missing);
    }
    let mut found = s.sessions.iter().filter(|r| r.id == id);
    let record = found.next().ok_or(HistoryDenied::Missing)?;
    if found.next().is_some() {
        return Err(HistoryDenied::Ambiguous);
    }
    Ok(record)
}
fn full(s: &Snapshot) -> bool {
    s.sessions.len() == s.stats.total_sessions as usize
        && s.sessions.iter().all(|r| !r.id.is_empty())
        && s.sessions
            .iter()
            .map(|r| r.id.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            == s.sessions.len()
}
impl HistoryActions {
    pub fn request_delete(
        &mut self,
        mode: Option<SessionMode>,
        live: bool,
        s: &Snapshot,
        pending: usize,
        id: &str,
    ) -> Result<(), HistoryDenied> {
        admit(mode, live, s, pending)?;
        if self.pending.is_some() {
            return Err(HistoryDenied::Busy);
        }
        let record = unique(s, id)?;
        self.pending = Some(Pending::Record(record.clone()));
        Ok(())
    }
    pub fn request_clear(
        &mut self,
        mode: Option<SessionMode>,
        live: bool,
        s: &Snapshot,
        pending: usize,
    ) -> Result<(), HistoryDenied> {
        admit(mode, live, s, pending)?;
        if self.pending.is_some() {
            return Err(HistoryDenied::Busy);
        }
        if !full(s) {
            return Err(HistoryDenied::Incomplete);
        }
        if s.sessions.is_empty() {
            return Err(HistoryDenied::Missing);
        }
        self.pending = Some(Pending::Clear(s.sessions.clone()));
        Ok(())
    }
    pub fn confirmation(&self) -> Option<ConfirmationView> {
        match self.pending.as_ref()? {
            Pending::Record(r) => Some(ConfirmationView::Record {
                title: r.title.clone(),
                id: r.id.clone(),
            }),
            Pending::Clear(v) => Some(ConfirmationView::Clear { count: v.len() }),
        }
    }
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    pub fn confirm(
        &mut self,
        mode: Option<SessionMode>,
        live: bool,
        s: &Snapshot,
        pending: usize,
    ) -> Result<Op, HistoryDenied> {
        let action = self.pending.take().ok_or(HistoryDenied::NoConfirmation)?;
        admit(mode, live, s, pending)?;
        match action {
            Pending::Record(old) => {
                if unique(s, &old.id)? == &old {
                    Ok(Op::DeleteSession { id: old.id })
                } else {
                    Err(HistoryDenied::Changed)
                }
            }
            Pending::Clear(old) => {
                if full(s) && s.sessions == old {
                    Ok(Op::ClearSessions)
                } else {
                    Err(HistoryDenied::Changed)
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::session::SessionRecord;
    fn fixture() -> Snapshot {
        let mut s = Snapshot::default();
        s.sessions = ["a", "b"]
            .iter()
            .map(|id| {
                SessionSummary::from(&SessionRecord::new(
                    *id,
                    "2000-01-01T00:00:00Z",
                    "2000-01-01T00:00:01Z",
                ))
            })
            .collect();
        s.stats.total_sessions = 2;
        s
    }
    #[test]
    fn requires_explicit_owner_and_confirm() {
        let s = fixture();
        let mut m = HistoryActions::default();
        assert_eq!(
            m.request_delete(None, false, &s, 0, "a"),
            Err(HistoryDenied::NotOwned)
        );
        assert_eq!(
            m.request_delete(Some(SessionMode::CallerOwnedStore), false, &s, 0, "a"),
            Err(HistoryDenied::NotOwned)
        );
        let mode = Some(SessionMode::SimulatorOnly);
        m.request_delete(mode, false, &s, 0, "a").unwrap();
        assert!(matches!(m.confirmation(),Some(ConfirmationView::Record{id,..})if id=="a"));
        assert!(matches!(m.confirm(mode,false,&s,0),Ok(Op::DeleteSession{id})if id=="a"));
        assert!(matches!(
            m.confirm(mode, false, &s, 0),
            Err(HistoryDenied::NoConfirmation)
        ));
    }
    #[test]
    fn clear_rejects_capped_or_changed_records() {
        let mut s = fixture();
        let mode = Some(SessionMode::SimulatorOnly);
        let mut m = HistoryActions::default();
        s.stats.total_sessions = 301;
        assert_eq!(
            m.request_clear(mode, false, &s, 0),
            Err(HistoryDenied::Incomplete)
        );
        s.stats.total_sessions = 2;
        m.request_clear(mode, false, &s, 0).unwrap();
        s.sessions.swap(0, 1);
        assert!(matches!(
            m.confirm(mode, false, &s, 0),
            Err(HistoryDenied::Changed)
        ));
        m.request_clear(mode, false, &s, 0).unwrap();
        assert!(matches!(
            m.confirm(mode, false, &s, 0),
            Ok(Op::ClearSessions)
        ));
    }
    #[test]
    fn cancellation_and_identity_change_do_not_delete() {
        let mut s = fixture();
        let mode = Some(SessionMode::SimulatorOnly);
        let mut m = HistoryActions::default();
        m.request_delete(mode, false, &s, 0, "a").unwrap();
        m.cancel();
        assert!(matches!(
            m.confirm(mode, false, &s, 0),
            Err(HistoryDenied::NoConfirmation)
        ));
        m.request_delete(mode, false, &s, 0, "a").unwrap();
        s.sessions[0].title = "changed".into();
        assert!(matches!(
            m.confirm(mode, false, &s, 0),
            Err(HistoryDenied::Changed)
        ));
    }
}
