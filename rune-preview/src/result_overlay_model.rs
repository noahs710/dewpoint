//! Session result modal state. Dismissal is tied to the exact observed record, not a global flag.
//! Preview closes locally, attached UI returns an explicit Op only on a matching current result.
use dewpoint_core::{engine::Op, snapshot::Snapshot};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultChoice {
    Nice,
    Sessions,
    Curves,
    Close,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResultOverlay {
    dismissed_record: Option<String>,
}
#[derive(Debug)]
pub struct ResultIntent {
    pub page: Option<usize>,
    pub operation: Option<Op>,
}
impl ResultOverlay {
    pub fn visible<'a>(&self, s: &'a Snapshot) -> Option<&'a str> {
        let id = s.last_result.as_ref()?.id.as_str();
        (!id.is_empty() && self.dismissed_record.as_deref() != Some(id)).then_some(id)
    }
    pub fn synchronize(&mut self, s: &Snapshot) {
        if self.dismissed_record.as_deref() != s.last_result.as_ref().map(|r| r.id.as_str()) {
            self.dismissed_record = None;
        }
    }
    pub fn choose(
        &mut self,
        s: &Snapshot,
        rendered_id: &str,
        c: ResultChoice,
        attached: bool,
    ) -> Option<ResultIntent> {
        if self.visible(s) != Some(rendered_id) {
            return None;
        }
        self.dismissed_record = Some(rendered_id.into());
        let page = match c {
            ResultChoice::Sessions => Some(4),
            ResultChoice::Curves => Some(1),
            _ => None,
        };
        Some(ResultIntent {
            page,
            operation: attached.then_some(Op::DismissResult),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::session::SessionRecord;
    fn fixture(id: &str) -> Snapshot {
        let mut s = Snapshot::default();
        s.last_result = Some(SessionRecord::new(
            id,
            "2026-12-26T22:00:00-05:00",
            "2026-12-26T22:01:00-05:00",
        ));
        s
    }
    #[test]
    fn preview_dismiss_is_local_and_navigation_exact() {
        let s = fixture("a");
        let mut m = ResultOverlay::default();
        assert_eq!(m.visible(&s), Some("a"));
        let i = m.choose(&s, "a", ResultChoice::Sessions, false).unwrap();
        assert_eq!(i.page, Some(4));
        assert!(i.operation.is_none());
        assert!(m.visible(&s).is_none());
        assert!(s.last_result.is_some());
    }
    #[test]
    fn incoming_new_result_is_not_dismissed_by_stale_click() {
        let s = fixture("a");
        let mut m = ResultOverlay::default();
        m.choose(&s, "a", ResultChoice::Nice, false).unwrap();
        let next = fixture("b");
        m.synchronize(&next);
        assert!(m.choose(&next, "a", ResultChoice::Close, true).is_none());
        assert_eq!(m.visible(&next), Some("b"));
    }
    #[test]
    fn attached_only_explicit_current_action_returns_dismiss() {
        let s = fixture("a");
        let mut m = ResultOverlay::default();
        let i = m.choose(&s, "a", ResultChoice::Curves, true).unwrap();
        assert_eq!(i.page, Some(1));
        assert!(matches!(i.operation, Some(Op::DismissResult)));
    }
}
