//! Canonical readback rules; no device/Store access, no command execution.
use dewpoint_core::{engine::Op, led_show::LedShow, snapshot::Snapshot};

#[derive(Clone, Debug)]
pub struct Expected {
    op: Op,
    ids_before: Vec<String>,
}
impl Expected {
    pub fn new(op: &Op, s: &Snapshot) -> Option<Self> {
        if !matches!(
            op,
            Op::SaveLedShow { .. }
                | Op::DeleteLedShow { .. }
                | Op::SetLedSchedule { .. }
                | Op::SetAutoSessionLed { .. }
        ) {
            return None;
        }
        Some(Self {
            op: op.clone(),
            ids_before: s.led.shows.iter().map(|x| x.id.clone()).collect(),
        })
    }
    fn show_match<'a>(&self, s: &'a Snapshot, wanted: &LedShow) -> Option<&'a LedShow> {
        let mut rows = s.led.shows.iter().filter(|actual| {
            if actual.builtin || actual.created_at.trim().is_empty() {
                return false;
            }
            if wanted.id.is_empty() {
                if self.ids_before.contains(&actual.id) {
                    return false;
                }
            } else if actual.id != wanted.id {
                return false;
            }
            let mut canonical = wanted.sanitized();
            canonical.id = actual.id.clone();
            if canonical.created_at.trim().is_empty() {
                canonical.created_at = actual.created_at.clone();
            }
            canonical == **actual
        });
        let only = rows.next()?;
        (rows.next().is_none() && s.led.shows.iter().filter(|x| x.id == only.id).count() == 1)
            .then_some(only)
    }
    /// Return true only if equivalent exact canonical state is present both
    /// immediately after the successful operation and in the current snapshot.
    pub fn confirmed(&self, after: &Snapshot, now: &Snapshot) -> bool {
        match &self.op {
            Op::SaveLedShow { show } => self
                .show_match(after, show)
                .zip(self.show_match(now, show))
                .is_some_and(|(a, b)| a == b),
            Op::DeleteLedShow { id } => {
                self.ids_before.contains(id)
                    && [after, now]
                        .into_iter()
                        .all(|s| s.led.shows.iter().all(|x| &x.id != id))
            }
            Op::SetLedSchedule { schedule } => {
                after.led.schedule == *schedule && now.led.schedule == *schedule
            }
            Op::SetAutoSessionLed { on } => {
                after.led.auto_session_led == *on && now.led.auto_session_led == *on
            }
            _ => false,
        }
    }
    pub fn closes_show(&self) -> bool {
        matches!(self.op, Op::SaveLedShow { .. } | Op::DeleteLedShow { .. })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::led_show::builtin_shows;
    fn item(id: &str) -> LedShow {
        let mut s = builtin_shows().remove(0);
        s.id = id.into();
        s.builtin = false;
        s.created_at = "fixture".into();
        s
    }
    #[test]
    fn new_show_unique_canonical_id_and_exact_current() {
        let mut before = Snapshot::default();
        before.led.shows.clear();
        let mut requested = item("");
        requested.created_at.clear();
        let e = Expected::new(&Op::SaveLedShow { show: requested }, &before).unwrap();
        let mut after = before.clone();
        after.led.shows.push(item("actual-id"));
        assert!(e.confirmed(&after, &after));
        let mut current = after.clone();
        current.led.shows[0].id = "changed-id".into();
        assert!(!e.confirmed(&after, &current));
        current = after.clone();
        current.led.shows.push(item("duplicate"));
        assert!(!e.confirmed(&current, &current));
    }
    #[test]
    fn preexisting_content_not_evidence_for_new_save() {
        let mut before = Snapshot::default();
        before.led.shows.clear();
        before.led.shows.push(item("already"));
        let mut request = item("");
        request.created_at.clear();
        let e = Expected::new(&Op::SaveLedShow { show: request }, &before).unwrap();
        assert!(!e.confirmed(&before, &before));
    }
    #[test]
    fn edits_and_deletes_are_exact() {
        let mut before = Snapshot::default();
        before.led.shows.clear();
        before.led.shows.push(item("x"));
        let mut changed = before.led.shows[0].clone();
        changed.name = "Modified".into();
        let e = Expected::new(
            &Op::SaveLedShow {
                show: changed.clone(),
            },
            &before,
        )
        .unwrap();
        let mut after = before.clone();
        after.led.shows[0] = changed;
        assert!(e.confirmed(&after, &after));
        assert!(!e.confirmed(&after, &before));
        let del = Expected::new(&Op::DeleteLedShow { id: "x".into() }, &after).unwrap();
        let mut gone = after.clone();
        gone.led.shows.clear();
        assert!(del.confirmed(&gone, &gone));
        assert!(!del.confirmed(&gone, &after));
    }
    #[test]
    fn preferences_compare_post_ack_and_current() {
        let mut before = Snapshot::default();
        before.led.shows.clear();
        let mut schedule = before.led.schedule.clone();
        schedule.start_hm = "23:00".into();
        schedule.end_hm = "03:00".into();
        schedule.enabled = true;
        let e = Expected::new(
            &Op::SetLedSchedule {
                schedule: schedule.clone(),
            },
            &before,
        )
        .unwrap();
        let mut after = before.clone();
        after.led.schedule = schedule;
        assert!(e.confirmed(&after, &after));
        assert!(!e.confirmed(&after, &before));
        let opposite = !before.led.auto_session_led;
        let e = Expected::new(&Op::SetAutoSessionLed { on: opposite }, &before).unwrap();
        after.led.auto_session_led = opposite;
        assert!(e.confirmed(&after, &after));
        assert!(!e.confirmed(&after, &before));
    }
}
