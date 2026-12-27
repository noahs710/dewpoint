//! Pure local LED sequence draft transactions. No Op, device, or persistence.
use dewpoint_core::codec::ANIM_STEADY;
use dewpoint_core::led_show::{LedShow, LedStep};

#[derive(Debug, Clone, PartialEq)]
pub enum StepEdit {
    Append(LedStep),
    Replace { index: usize, step: LedStep },
    Remove(usize),
    Move { from: usize, to: usize },
    Loop(bool),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditError {
    StaleDraft,
    BuiltIn,
    Index,
    LastStep,
    InvalidSequence,
}

/// An editor event carries the exact displayed show. Retained pointer events
/// cannot mutate a different/reordered draft. Blank title/id is valid mid-edit;
/// save still requires LanternViewModel::request_save_show and core validation.
pub fn apply(current: &mut LedShow, expected: &LedShow, edit: StepEdit) -> Result<(), EditError> {
    if current != expected {
        return Err(EditError::StaleDraft);
    }
    if current.builtin {
        return Err(EditError::BuiltIn);
    }
    let mut candidate = current.clone();
    match edit {
        StepEdit::Append(mut step) => {
            step.color.anim = ANIM_STEADY;
            candidate.steps.push(step);
        }
        StepEdit::Replace { index, mut step } => {
            step.color.anim = ANIM_STEADY;
            *candidate.steps.get_mut(index).ok_or(EditError::Index)? = step;
        }
        StepEdit::Remove(index) => {
            if index >= candidate.steps.len() {
                return Err(EditError::Index);
            }
            if candidate.steps.len() == 1 {
                return Err(EditError::LastStep);
            }
            candidate.steps.remove(index);
        }
        StepEdit::Move { from, to } => {
            if from >= candidate.steps.len() || to >= candidate.steps.len() {
                return Err(EditError::Index);
            }
            if from != to {
                let moved = candidate.steps.remove(from);
                candidate.steps.insert(to, moved);
            }
        }
        StepEdit::Loop(on) => candidate.loop_forever = on,
    }
    // Validate actual core constraints without prematurely requiring field text.
    let mut sequence = candidate.clone();
    sequence.id = "local-draft".into();
    sequence.name = "Local draft".into();
    sequence.description.clear();
    sequence
        .validate()
        .map_err(|_| EditError::InvalidSequence)?;
    *current = candidate;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{codec::Rgb, lantern::LanternKind};
    fn step(h: f64) -> LedStep {
        LedStep {
            effect: LanternKind::Breathing,
            color: Rgb::steady(1, 2, 3),
            palette: None,
            speed: 1.0,
            intensity: 1.0,
            hold_s: h,
        }
    }
    fn draft() -> LedShow {
        LedShow {
            id: String::new(),
            name: String::new(),
            description: String::new(),
            steps: vec![step(4.0), step(5.0)],
            loop_forever: true,
            builtin: false,
            tags: vec!["test".into()],
            created_at: String::new(),
        }
    }
    fn edit(s: &mut LedShow, e: StepEdit) -> Result<(), EditError> {
        let observed = s.clone();
        apply(s, &observed, e)
    }
    #[test]
    fn structural_edits_preserve_title_identity_and_order() {
        let mut s = draft();
        edit(&mut s, StepEdit::Append(step(6.0))).unwrap();
        edit(&mut s, StepEdit::Move { from: 2, to: 0 }).unwrap();
        edit(&mut s, StepEdit::Remove(1)).unwrap();
        edit(&mut s, StepEdit::Loop(false)).unwrap();
        assert_eq!(
            s.steps.iter().map(|v| v.hold_s).collect::<Vec<_>>(),
            vec![6.0, 5.0]
        );
        assert!(s.id.is_empty() && s.name.is_empty() && !s.loop_forever);
        assert_eq!(s.tags, vec!["test"]);
    }
    #[test]
    fn stale_event_is_not_applied_to_reordered_draft() {
        let mut s = draft();
        let stale = s.clone();
        edit(&mut s, StepEdit::Move { from: 0, to: 1 }).unwrap();
        let before = s.clone();
        assert_eq!(
            apply(&mut s, &stale, StepEdit::Remove(0)),
            Err(EditError::StaleDraft)
        );
        assert_eq!(s, before);
    }
    #[test]
    fn last_step_bounds_and_bad_index_are_atomic() {
        let mut s = draft();
        edit(&mut s, StepEdit::Remove(1)).unwrap();
        let before = s.clone();
        assert_eq!(edit(&mut s, StepEdit::Remove(0)), Err(EditError::LastStep));
        assert_eq!(
            edit(&mut s, StepEdit::Move { from: 0, to: 1 }),
            Err(EditError::Index)
        );
        assert_eq!(s, before);
    }
    #[test]
    fn core_limits_and_nonfinite_are_atomic() {
        let mut s = draft();
        let before = s.clone();
        for h in [f64::NAN, f64::INFINITY, 0.2, 30.1] {
            assert_eq!(
                edit(&mut s, StepEdit::Append(step(h))),
                Err(EditError::InvalidSequence)
            );
        }
        assert_eq!(s, before);
        s.steps = vec![step(30.0); 20];
        let before = s.clone();
        assert_eq!(
            edit(&mut s, StepEdit::Append(step(0.3))),
            Err(EditError::InvalidSequence)
        );
        assert_eq!(s, before);
        s.steps = vec![step(0.3); 24];
        let before = s.clone();
        assert_eq!(
            edit(&mut s, StepEdit::Append(step(0.3))),
            Err(EditError::InvalidSequence)
        );
        assert_eq!(s, before);
    }
    #[test]
    fn builtins_require_copy_and_replace_rejects_unknown_palette() {
        let mut s = draft();
        s.builtin = true;
        let before = s.clone();
        assert_eq!(edit(&mut s, StepEdit::Loop(false)), Err(EditError::BuiltIn));
        assert_eq!(s, before);
        s.builtin = false;
        let before = s.clone();
        let mut bad = step(5.0);
        bad.palette = Some("not-a-known-palette".into());
        assert_eq!(
            edit(
                &mut s,
                StepEdit::Replace {
                    index: 0,
                    step: bad
                }
            ),
            Err(EditError::InvalidSequence)
        );
        assert_eq!(s, before);
    }
}
