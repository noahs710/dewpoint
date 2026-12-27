//! Pure preference intent and exact observed input-catalogue logic. No device or host I/O.
use crate::service_lifecycle::InputReceipt;
use dewpoint_core::{
    engine::{Op, SettingsPatch},
    snapshot::Snapshot,
    store::VoiceInput,
};
use dewpoint_voice::InputDevice;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Catalog {
    Idle,
    Pending,
    Confirmed(Vec<InputDevice>),
    Unavailable(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inputs {
    generation: u64,
    pub catalog: Catalog,
}
impl Default for Inputs {
    fn default() -> Self {
        Self {
            generation: 0,
            catalog: Catalog::Idle,
        }
    }
}
impl Inputs {
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn begin(&mut self) -> bool {
        if matches!(self.catalog, Catalog::Pending) {
            return false;
        }
        let Some(g) = self.generation.checked_add(1) else {
            self.catalog = Catalog::Unavailable("Input catalogue expired".into());
            return false;
        };
        self.generation = g;
        self.catalog = Catalog::Pending;
        true
    }
    pub fn complete(&mut self, receipt: Option<InputReceipt>) {
        if !matches!(self.catalog, Catalog::Pending) {
            return;
        }
        self.catalog = match receipt {
            Some(InputReceipt::Confirmed(devices)) => {
                let valid = devices.len() <= 256
                    && devices.iter().all(|d| {
                        !d.id.trim().is_empty()
                            && d.id.len() <= 4096
                            && !d.id.chars().any(char::is_control)
                            && !d.name.trim().is_empty()
                            && d.name.len() <= 1024
                            && !d.name.chars().any(char::is_control)
                            && devices
                                .iter()
                                .filter(|x| x.id.eq_ignore_ascii_case(&d.id))
                                .count()
                                == 1
                    });
                if valid {
                    Catalog::Confirmed(devices)
                } else {
                    Catalog::Unavailable(
                        "Input catalogue invalid or ambiguous; refresh before choosing".into(),
                    )
                }
            }
            Some(InputReceipt::Failed(e)) => {
                Catalog::Unavailable(format!("Input enumeration failed: {e}"))
            }
            _ => Catalog::Unavailable("Input enumeration not confirmed".into()),
        };
    }
    /// An exact old-generation token must never select a replaced endpoint.
    pub fn choice(
        &self,
        expected_generation: u64,
        choice: Option<&InputDevice>,
    ) -> Option<Option<VoiceInput>> {
        if expected_generation != self.generation {
            return None;
        }
        let Catalog::Confirmed(rows) = &self.catalog else {
            return None;
        };
        match choice {
            None => Some(None),
            Some(d) => rows.iter().find(|r| *r == d).map(|r| {
                Some(VoiceInput {
                    id: r.id.clone(),
                    name: r.name.clone(),
                })
            }),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Preference {
    Port {
        before: u16,
        after: u16,
    },
    Voice {
        before: Option<VoiceInput>,
        after: Option<VoiceInput>,
    },
}
impl Preference {
    pub fn port(s: &Snapshot, base: u16, input: &str) -> Option<Self> {
        if s.settings.api_port != base || s.api.running {
            return None;
        }
        let digits = input.trim();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let after = digits.parse::<u16>().ok()?;
        (after >= 1024 && after != base).then_some(Self::Port {
            before: base,
            after,
        })
    }
    pub fn voice(
        s: &Snapshot,
        base: &Option<VoiceInput>,
        after: Option<VoiceInput>,
    ) -> Option<Self> {
        (s.settings.voice_input == *base && after != *base).then_some(Self::Voice {
            before: base.clone(),
            after,
        })
    }
    pub fn op(&self) -> Op {
        let mut patch = SettingsPatch::default();
        match self {
            Self::Port { after, .. } => patch.api_port = Some(*after),
            Self::Voice { after, .. } => patch.voice_input = Some(after.clone()),
        };
        Op::UpdateSettings(Box::new(patch))
    }
    pub fn confirmed(&self, post: &Snapshot, current: &Snapshot) -> bool {
        match self {
            Self::Port { after, .. } => [post, current]
                .iter()
                .all(|s| s.settings.api_port == *after && !s.api.running),
            Self::Voice { after, .. } => [post, current]
                .iter()
                .all(|s| s.settings.voice_input == *after),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn dev(id: &str, name: &str) -> InputDevice {
        InputDevice {
            id: id.into(),
            name: name.into(),
            is_default: false,
        }
    }
    #[test]
    fn only_exact_confirmed_generation_and_endpoint() {
        let mut m = Inputs::default();
        let a = dev("same", "A");
        assert!(m.choice(0, Some(&a)).is_none());
        assert!(m.begin());
        let g = m.generation();
        m.complete(Some(InputReceipt::Confirmed(vec![
            a.clone(),
            dev("other", "A"),
        ])));
        assert_eq!(
            m.choice(g, Some(&a)),
            Some(Some(VoiceInput {
                id: "same".into(),
                name: "A".into()
            }))
        );
        assert_eq!(m.choice(g, None), Some(None));
        assert!(m.choice(g, Some(&dev("same", "other name"))).is_none());
        assert!(m.begin());
        m.complete(Some(InputReceipt::Confirmed(vec![a.clone()])));
        assert!(m.choice(g, Some(&a)).is_none());
    }
    #[test]
    fn duplicates_invalid_and_failed_receipts_never_select() {
        let mut m = Inputs::default();
        let a = dev("x", "A");
        assert!(m.begin());
        m.complete(Some(InputReceipt::Confirmed(vec![
            a.clone(),
            dev("X", "B"),
        ])));
        assert!(m.choice(m.generation(), None).is_none());
        assert!(m.begin());
        m.complete(Some(InputReceipt::Failed("fixture".into())));
        assert!(m.choice(m.generation(), Some(&a)).is_none());
        assert!(m.begin());
        m.complete(None);
        assert!(m.choice(m.generation(), None).is_none());
    }
    #[test]
    fn confirmed_empty_does_not_invent_named_input() {
        let mut m = Inputs::default();
        assert!(m.begin());
        m.complete(Some(InputReceipt::Confirmed(vec![])));
        assert!(
            m.choice(m.generation(), Some(&dev("none", "fake")))
                .is_none()
        );
        assert_eq!(m.choice(m.generation(), None), Some(None));
    }
    #[test]
    fn port_guards_range_current_state_and_exact_patch() {
        let mut s = Snapshot::default();
        s.settings.api_port = 8137;
        for bad in ["0", "1023", "65536", "-1", "+2048", "x", "8137"] {
            assert!(Preference::port(&s, 8137, bad).is_none());
        }
        assert!(Preference::port(&s, 8000, "8199").is_none());
        s.api.running = true;
        assert!(Preference::port(&s, 8137, "8199").is_none());
        s.api.running = false;
        let p = Preference::port(&s, 8137, " 8199 ").unwrap();
        match p.op() {
            Op::UpdateSettings(p) => {
                assert_eq!(p.api_port, Some(8199));
                assert!(
                    p.voice_input.is_none()
                        && p.api_enabled.is_none()
                        && p.emergency_cutoff.is_none()
                );
            }
            _ => panic!(),
        };
        let mut after = s.clone();
        after.settings.api_port = 8199;
        assert!(p.confirmed(&after, &after));
        assert!(!p.confirmed(&after, &s));
        after.api.running = true;
        assert!(!p.confirmed(&after, &after));
    }
    #[test]
    fn voice_patch_does_not_start_anything() {
        let before = Snapshot::default();
        let selected = Some(VoiceInput {
            id: "fixture".into(),
            name: "Fixture mic".into(),
        });
        let p = Preference::voice(&before, &None, selected.clone()).unwrap();
        match p.op() {
            Op::UpdateSettings(p) => {
                assert_eq!(p.voice_input, Some(selected.clone()));
                assert!(
                    p.api_enabled.is_none() && p.api_port.is_none() && p.emergency_cutoff.is_none()
                );
            }
            _ => panic!(),
        };
        let mut after = before.clone();
        after.settings.voice_input = selected;
        assert!(p.confirmed(&after, &after));
        assert!(!p.confirmed(&after, &before));
        assert!(Preference::voice(&after, &None, None).is_none());
    }
}
