//! Explicit local transfer dialogs. No service, filesystem or physical device operation.
use crate::{
    DIM, MUTED, State, TEXT, c, ca,
    core_bridge::{ActionEvidence, ActionId, ActionOutcome},
    label,
    navigation_model::Overlay,
    palette::Palette,
};
use dewpoint_core::{
    curve::{Curve, MAX_SHARE_CODE_BYTES},
    engine::Op,
    snapshot::Snapshot,
};
use rune::{El, TextEdit, TextStyle, col, el, row};
const MAX_CODE: usize = MAX_SHARE_CODE_BYTES;
#[derive(Clone, Debug)]
struct PendingImport {
    id: ActionId,
    expected: Curve,
}
#[derive(Default, Debug)]
pub struct CurveTransfer {
    pub input: TextEdit,
    share_generation: u64,
    pending: Option<PendingImport>,
    pub note: Option<String>,
}
fn candidate(s: &Snapshot, raw: &str) -> Result<Curve, String> {
    Curve::prepare_import_code(raw, &s.curves).map_err(|e| e.to_string())
}
fn matches_curve(expected: &Curve, actual: &Curve) -> bool {
    let mut actual = actual.clone();
    actual.created_at.clear();
    actual == *expected
}
fn unique_match<'a>(s: &'a Snapshot, expected: &Curve) -> Option<&'a Curve> {
    let mut rows = s.curves.iter().filter(|c| c.id == expected.id);
    let first = rows.next()?;
    (rows.next().is_none() && matches_curve(expected, first)).then_some(first)
}
impl CurveTransfer {
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn finish(&mut self, e: &ActionEvidence, current: &Snapshot) -> Option<String> {
        if self.pending.as_ref().is_none_or(|p| p.id != e.result.id) {
            return None;
        }
        let p = self.pending.take().unwrap();
        match &e.result.outcome {
            Ok(ActionOutcome::EngineAccepted)
                if e.snapshot_after_ack
                    .as_deref()
                    .and_then(|s| unique_match(s, &p.expected))
                    .is_some()
                    && unique_match(current, &p.expected).is_some() =>
            {
                self.note = Some("Imported curve confirmed.".into());
                self.input = TextEdit::new("");
                Some(p.expected.id)
            }
            Ok(ActionOutcome::EngineAccepted) => {
                self.note =
                    Some("Import accepted but exact canonical readback was not confirmed.".into());
                None
            }
            Err(e) => {
                self.note = Some(e.clone());
                None
            }
            _ => {
                self.note = Some("No saved import was confirmed.".into());
                None
            }
        }
    }
}
impl State {
    pub(crate) fn open_curve_import(&mut self) {
        if self.curve_transfer.pending()
            || self.curve_model.draft().is_some()
            || self.curve_model.is_pending()
        {
            return;
        }
        self.curve_transfer.input = TextEdit::new("");
        self.curve_transfer.note = None;
        self.overlay(Overlay::CurveImport);
    }
    fn import_curve_code(&mut self) {
        if self.navigation.overlay != Overlay::CurveImport
            || !self.can_curve_persist()
            || self.bridge.pending_count() != 0
            || self.curve_transfer.pending()
        {
            return;
        }
        let s = self.bridge.snapshot();
        let expected = match candidate(&s, &self.curve_transfer.input.text) {
            Ok(c) => c,
            Err(e) => {
                self.curve_transfer.note = Some(e);
                return;
            }
        };
        let op = Op::ImportCurve {
            code: self.curve_transfer.input.text.clone(),
        };
        match self.bridge.dispatch(op) {
            Ok(id) => {
                self.curve_transfer.pending = Some(PendingImport { id, expected });
                self.curve_transfer.note = Some("Waiting for confirmed readback...".into());
                self.last_action = None;
                self.refresh();
            }
            Err(e) => self.curve_transfer.note = Some(e.to_string()),
        }
    }
    /// One click, plain importable code, confirmed clipboard feedback only.
    pub(crate) fn copy_selected_curve_code(&mut self, tx: &mut rune::Tx) {
        if self.navigation.overlay != Overlay::None
            || self.curve_transfer.pending()
            || self.curve_model.draft().is_some()
            || self.curve_model.is_pending()
        {
            return;
        }
        let snapshot = self.bridge.snapshot();
        let Some(curve) = self.curve_model.selected(&snapshot).cloned() else {
            return;
        };
        if let Err(e) = curve.validate() {
            self.action_note = Some(format!("Curve cannot be shared: {e}"));
            return;
        }
        let code = curve.share_code();
        if Curve::from_share_code(&code).is_err() {
            self.action_note = Some("Share code could not be validated.".into());
            return;
        }
        let Some(generation) = self.curve_transfer.share_generation.checked_add(1) else {
            self.action_note = Some("Could not start a new clipboard request.".into());
            return;
        };
        self.curve_transfer.share_generation = generation;
        self.action_note = None;
        tx.copy_then(code, move |state: &mut State, result, _| {
            if state.curve_transfer.share_generation != generation {
                return;
            }
            match result {
                Ok(()) => {
                    // Preserve the existing local share achievement after an
                    // actual clipboard acknowledgment, never on click alone.
                    if state.can_curve_persist() && state.bridge.pending_count() == 0 {
                        let current = state.bridge.snapshot();
                        if current.curves.iter().any(|c| c == &curve) {
                            let _ = state.submit_preview_or_attached(Op::MarkCurveShared { id: curve.id.clone() });
                        }
                    }
                    state.action_note = Some("Curve code copied.".into());
                }
                Err(e) => {
                    state.action_note = Some(format!("Could not copy curve code: {e}"));
                }
            }
        });
    }
}
fn panel() -> El {
    col()
        .w(568.)
        .padding(24.)
        .gap(10.)
        .radius(28.)
        .fill(ca(0x151627, 240. / 255.))
        .border(1., ca(0xffffff, 0.14))
        .shadow(24., 72., ca(0, 190. / 255.))
}
fn button(p: Palette, key: &'static str, title: &str, enabled: bool) -> El {
    el().key(key)
        .role("button")
        .focusable(enabled)
        .aria_disabled(!enabled)
        .disabled(!enabled)
        .h(40.)
        .px(18.)
        .center()
        .radius(10.)
        .fill(ca(p.primary, if enabled { 0.19 } else { 0.06 }))
        .child(label(title, 13., 600., if enabled { TEXT } else { DIM }))
}
pub fn import_view(p: Palette, s: &State) -> El {
    let preview = candidate(&s.bridge.snapshot(), &s.curve_transfer.input.text).ok();
    let enabled = s.can_curve_persist()
        && !s.curve_transfer.pending()
        && s.bridge.pending_count() == 0
        && preview.is_some();
    let input = crate::text_fields::multiline(&s.curve_transfer.input, TextStyle::new(12., 400.))
        .key("curve-import-input")
        .label("Share code")
        .max_len(MAX_CODE)
        .h(100.)
        .w_full()
        .radius(10.)
        .fill(ca(p.base, 0.60))
        .border(1., ca(p.tint, 0.2))
        .focus_border(c(p.primary))
        .color(c(TEXT))
        .disabled(s.curve_transfer.pending())
        .on_edit_opt(|s: &mut State| {
            if s.navigation.overlay == Overlay::CurveImport && !s.curve_transfer.pending() {
                Some(&mut s.curve_transfer.input)
            } else {
                None
            }
        });
    let info = s
        .curve_transfer
        .note
        .clone()
        .or_else(|| preview.map(|c| format!("Detected: {} · {:.0}s", c.name, c.duration_s)))
        .unwrap_or_else(|| "Share codes start with DEW1- and carry a checksum.".into());
    panel()
        .child(label("Import curve", 21., 600., TEXT))
        .child(label(
            "Paste a Dewpoint share code to import a heat curve.",
            12.5,
            400.,
            MUTED,
        ))
        .child(input)
        .child(label(info, 12., 400., MUTED))
        .child(
            row()
                .gap(8.)
                .child(
                    button(p, "curve-import-confirm", "Import", enabled)
                        .on_press(|s: &mut State| s.import_curve_code()),
                )
                .child(
                    button(p, "curve-import-cancel", "Cancel", true)
                        .on_press(|s: &mut State| s.overlay(Overlay::None)),
                ),
        )
}
#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use std::time::{Duration, Instant};
    fn click(rt: &mut Runtime<State>, key: &str) {
        rt.frame(0.0);
        let (x, y) = rt.find(key).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
    }
    #[test]
    fn actual_import_code_typing_and_canonical_owned_readback() {
        let (mut state, owner) = State::from_owned_session(
            crate::engine_session::EngineSession::from_caller_store(
                dewpoint_core::store::Store::load_in_memory(),
            )
            .unwrap(),
        );
        state.live_launch = true;
        let mut rt = Runtime::new(state, crate::view, (1440., 900.), Env::new(true, 1.));
        rt.update(|s, _| s.page(1));
        let mut sample = Curve::builtin_presets()[0].clone();
        sample.name = "Synthetic transfer curve".into();
        let code = sample.share_code();
        let expected = candidate(&rt.state.bridge.snapshot(), &code).unwrap();
        let count = rt.state.bridge.snapshot().curves.len();
        click(&mut rt, "curve-import");
        click(&mut rt, "curve-import-input");
        rt.key(KeyEvent {
            key: Key::Text(code.clone()),
            mods: Mods::NONE,
        });
        rt.frame(0.0);
        assert_eq!(rt.state.curve_transfer.input.text, code);
        assert_eq!(rt.state.bridge.snapshot().curves.len(), count);
        click(&mut rt, "curve-import-confirm");
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            rt.update(|s, _| {
                s.refresh();
            });
            rt.frame(0.0);
            if !rt.state.curve_transfer.pending() {
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            unique_match(&rt.state.bridge.snapshot(), &expected).is_some(),
            "{:?}",
            rt.state.curve_transfer.note
        );
        assert_eq!(
            rt.state.curve_model.selected_id(),
            Some(expected.id.as_str())
        );
        assert_eq!(rt.state.navigation.overlay, Overlay::None);
        let saved = unique_match(&rt.state.bridge.snapshot(), &expected).unwrap().share_code();
        click(&mut rt, "curve-share");
        assert_eq!(rt.state.navigation.overlay, Overlay::None);
        let write = rt.take_copy_request().expect("one click should request a clipboard write");
        assert_eq!(write.content().text(), saved);
        let copy_id = write.id().expect("confirmed copy request");
        assert!(!rt.state.action_note.as_deref().is_some_and(|note| note == "Curve code copied."));
        assert_eq!(rt.state.bridge.snapshot().stats.counters.curves_shared, 0);
        assert!(rt.complete_copy(copy_id, Ok(())));
        rt.frame(0.);
        assert_eq!(rt.state.action_note.as_deref(), Some("Curve code copied."));
        assert!(rt.take_copy_request().is_none());
        assert!(rt.state.bridge.snapshot().device.is_none());
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        drop(rt);
        let _ = owner.shutdown(Duration::from_secs(2));
    }
    #[test]
    fn one_click_share_does_not_claim_failed_clipboard_write() {
        let mut snap = Snapshot::default();
        snap.curves = Curve::builtin_presets();
        // Geometry-only starters intentionally do not select pristine legacy
        // factory records. Use a saved custom fixture to exercise Share.
        let mut saved = snap.curves[0].clone();
        saved.builtin = false;
        saved.id = "clipboard-fixture".into();
        saved.name = "Clipboard fixture".into();
        let expected_code = saved.share_code();
        snap.curves.push(saved);
        let mut state = State::from_preview_snapshot(snap);
        state.page(1);
        assert_eq!(state.curve_model.selected_id(), Some("clipboard-fixture"));
        let mut rt = Runtime::new(state, crate::view, (1440., 900.), Env::new(true, 1.));
        click(&mut rt, "curve-share");
        let write = rt.take_copy_request().expect("explicit copy request");
        assert_eq!(write.content().text(), expected_code);
        assert!(!rt.state.action_note.as_deref().is_some_and(|note| note == "Curve code copied."));
        assert_eq!(rt.state.navigation.overlay, Overlay::None);
        assert!(rt.complete_copy(write.id().unwrap(), Err(rune::CopyError::Failed("fixture refused".into()))));
        rt.frame(0.);
        assert!(rt.state.action_note.as_deref().unwrap().contains("Could not copy curve code"));
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert_eq!(rt.state.bridge.snapshot().stats.counters.curves_shared, 0);
    }

    #[test]
    fn invalid_oversize_and_duplicate_imports_fail_or_get_distinct_identity() {
        let mut s = Snapshot::default();
        let c = Curve::builtin_presets()[0].clone();
        let code = c.share_code();
        assert!(candidate(&s, "DEW1-nope").is_err());
        assert!(candidate(&s, &"x".repeat(MAX_CODE + 1)).is_err());
        let first = candidate(&s, &code).unwrap();
        s.curves.push(first.clone());
        let next = candidate(&s, &code).unwrap();
        assert_ne!(first.id, next.id);
        assert_ne!(first.name, next.name);
    }
}
