//! Pure mapping of verified UI events to optional one-shot app cues.
use crate::action_feedback::{Kind, Notice};
use dewpoint_core::snapshot::{ConnStatus,Snapshot};
use dewpoint_rune_preview::app_sound::Cue;

pub fn notification(notice:&Notice)->Option<Cue> {
    match notice.kind {
        Kind::Denied => Some(Cue::Warning),
        // A receipt must have been confirmed; never play a reward cue for
        // heater/session state, pending, unverified or preview operations.
        Kind::Confirmed if notice.receipt.is_some() && matches!(notice.message.as_str(),
            "Curve saved."|"Profile saved."|"Profile saved. Your newer draft was kept.") => Some(Cue::Saved),
        _=>None,
    }
}

#[derive(Debug,Default)]
pub struct NoticeSound(Option<Notice>);
impl NoticeSound {
    /// Observe even while muted so a previous receipt cannot replay on enable.
    /// Another poll of the identical event (or same receipt and category) is quiet.
    pub fn observe(&mut self, notice:Option<&Notice>)->Option<Cue> {
        let n=notice?;
        let cue=notification(n)?;
        if self.0.as_ref().is_some_and(|old| old==n ||
            (n.receipt.is_some() && old.receipt==n.receipt && notification(old)==Some(cue))) {
            return None;
        }
        self.0=Some(n.clone());
        Some(cue)
    }
}

pub fn connection(old:&Snapshot,next:&Snapshot)->Option<Cue> {
    let connected=|s:&Snapshot|s.carta.as_ref().map_or(
        s.connection.status==ConnStatus::Connected,|c|c.connected);
    match (connected(old),connected(next)) {
        (false,true)=>Some(Cue::Connected),
        (true,false)=>Some(Cue::Disconnected),
        // Failed connection attempt is an important warning, not a
        // disconnect cue. Repeated Error snapshots do not play again.
        (false,false) if next.connection.status==ConnStatus::Error
            && old.connection.status!=ConnStatus::Error=>Some(Cue::Warning),
        _=>None,
    }
}

pub fn native_preview_available()->bool {
    cfg!(all(windows,not(test))) &&
        ["DEWPOINT_NO_AUDIO","DEWPOINT_NO_VOICE","DEWPOINT_ISOLATED_LAUNCH"]
        .into_iter().all(|name|std::env::var_os(name).is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_bridge::ActionId;
    fn notice(kind:Kind,message:&str,id:u64)->Notice {
        Notice{kind,message:message.into(),receipt:Some(ActionId(id))}
    }
    #[test]
    fn only_verified_saves_and_important_errors_trigger_and_receipts_dedup() {
        let mut state=NoticeSound::default();
        for n in [notice(Kind::Pending,"Waiting for device",1),notice(Kind::Preview,"No changes were made.",2),
            notice(Kind::Accepted,"Profile saved.",3),notice(Kind::Confirmed,"Session started",4),
            notice(Kind::Confirmed,"Heating stopped",5),notice(Kind::Confirmed,"Slot 2 selected",6)] {
            assert_eq!(state.observe(Some(&n)),None);
        }
        let save=notice(Kind::Confirmed,"Curve saved.",7);
        assert_eq!(state.observe(Some(&save)),Some(Cue::Saved));
        assert_eq!(state.observe(None),None);
        assert_eq!(state.observe(Some(&save)),None);
        let warning=notice(Kind::Denied,"Could not save",8);
        assert_eq!(state.observe(Some(&warning)),Some(Cue::Warning));
        assert_eq!(state.observe(Some(&notice(Kind::Denied,"Same error with context",8))),None);
    }
    #[test]
    fn genuine_connection_edges_only() {
        let mut state=Snapshot::default();
        let mut next=state.clone(); next.connection.status=ConnStatus::Connecting;
        assert_eq!(connection(&state,&next),None);
        state=next.clone(); next.connection.status=ConnStatus::Connected;
        assert_eq!(connection(&state,&next),Some(Cue::Connected));
        assert_eq!(connection(&next,&next),None);
        state=next.clone(); next.connection.status=ConnStatus::Disconnected;
        assert_eq!(connection(&state,&next),Some(Cue::Disconnected));
        state=next.clone(); next.connection.status=ConnStatus::Error;
        assert_eq!(connection(&state,&next),Some(Cue::Warning));
        assert_eq!(connection(&next,&next),None);
    }
    #[test]
    fn unit_tests_never_admit_native_audio() {
        assert!(!native_preview_available());
    }
}
