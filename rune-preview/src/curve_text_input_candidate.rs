//! Isolated Rune curve text-field candidate. It contains no storage or device actions.
//! Integration contract: keep one CurveTextEditor in State, sync after every
//! begin/cancel/confirmed receipt and before rendering. The callback adapters
//! revalidate generation and pending draft state against the actual CurveViewModel.
use crate::{
    MUTED, TEXT, c, ca,
    curve_view_model::{CurveViewModel, Denied},
    label,
    palette::Palette,
};
use dewpoint_core::curve::{CURVE_DESC_MAX, CURVE_NAME_MAX};
use rune::{El, TextEdit, TextStyle, col, text_input};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveField {
    Name,
    Description,
}
/// Toolkit state only. The CurveViewModel remains authoritative for draft values.
pub struct CurveTextEditor {
    name: TextEdit,
    description: TextEdit,
    active: bool,
    generation: u64,
    error: Option<String>,
}
impl std::fmt::Debug for CurveTextEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CurveTextEditor")
            .field("active", &self.active)
            .field("generation", &self.generation)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}
impl Default for CurveTextEditor {
    fn default() -> Self {
        Self {
            name: TextEdit::new(""),
            description: TextEdit::new(""),
            active: false,
            generation: 0,
            error: None,
        }
    }
}
impl CurveTextEditor {
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    fn bump(&mut self) -> bool {
        if let Some(next) = self.generation.checked_add(1) {
            self.generation = next;
            true
        } else {
            self.active = false;
            self.error = Some("Curve text binding generations exhausted".into());
            false
        }
    }
    /// Save controls must check this in addition to the existing CurveViewModel
    /// validation and owned-simulator admission. Do not save old model metadata
    /// while an unaccepted text value remains visible.
    pub fn permit_save(&self, model: &CurveViewModel) -> bool {
        self.active
            && self.error.is_none()
            && !model.is_pending()
            && model
                .draft()
                .is_some_and(|d| d.name == self.name.text && d.description == self.description.text)
            && model.validate_draft().is_ok()
    }
    /// Call on begin/new/duplicate, cancel, and matching async completion. No
    /// caret reset occurs when model values and text agree (normal input path).
    pub fn sync(&mut self, model: &CurveViewModel) {
        match model.draft() {
            Some(d) => {
                if !self.active {
                    if !self.bump() {
                        return;
                    }
                    self.active = true;
                    self.name = TextEdit::new(d.name.clone());
                    self.description = TextEdit::new(d.description.clone());
                    self.error = None;
                } else {
                    if self.name.text != d.name {
                        self.name = TextEdit::new(d.name.clone());
                    }
                    if self.description.text != d.description {
                        self.description = TextEdit::new(d.description.clone());
                    }
                }
            }
            None if self.active => {
                let _ = self.bump();
                self.active = false;
                self.name = TextEdit::new("");
                self.description = TextEdit::new("");
                self.error = None;
            }
            None => {}
        }
    }
    /// Drop stale field events after the draft closed/reopened or a save is pending.
    pub fn edit_mut(
        &mut self,
        model: &CurveViewModel,
        generation: u64,
        field: CurveField,
    ) -> Option<&mut TextEdit> {
        if !self.active
            || self.generation != generation
            || model.draft().is_none()
            || model.is_pending()
        {
            return None;
        }
        Some(match field {
            CurveField::Name => &mut self.name,
            CurveField::Description => &mut self.description,
        })
    }
    /// Called only after user input changed the TextEdit. Invalid edits remain
    /// visible as explicit validation errors and never create a save operation.
    pub fn changed(
        &mut self,
        model: &mut CurveViewModel,
        generation: u64,
        field: CurveField,
    ) -> Result<(), Denied> {
        if !self.active || self.generation != generation || model.draft().is_none() {
            return Err(Denied::NoDraft);
        }
        if model.is_pending() {
            return Err(Denied::Busy);
        }
        let result = match field {
            CurveField::Name => model.set_name(&self.name.text),
            CurveField::Description => model.set_description(&self.description.text),
        };
        self.error = result
            .as_ref()
            .err()
            .map(|e| format!("Text field rejected: {e:?}"));
        result
    }
}
/// Accessors are deliberately supplied by the shell's State, not retained as a
/// closure over a snapshot. They must use `edit_mut`/`changed` above for live guards.
pub fn fields<S: 'static>(
    p: Palette,
    editor: &CurveTextEditor,
    pending: bool,
    access: fn(&mut S, u64, CurveField) -> Option<&mut TextEdit>,
    changed: fn(&mut S, u64, CurveField),
) -> El {
    let generation = editor.generation();
    let enabled = editor.active() && !pending;
    let name = text_input(&editor.name, TextStyle::new(14.0, 600.0))
        .key("curve-name-input")
        .label("Curve name")
        .single_line()
        .max_len(CURVE_NAME_MAX)
        .required(true)
        .invalid(editor.name.text.trim().is_empty())
        .w_full()
        .h(38.0)
        .px(10.0)
        .radius(8.0)
        .fill(ca(p.base, 0.52))
        .border(1.0, ca(p.tint, 0.18))
        .focus_border(c(p.primary))
        .color(c(TEXT))
        .disabled(!enabled)
        .on_edit_opt(move |s: &mut S| access(s, generation, CurveField::Name))
        .on_input_change(move |s: &mut S, _| changed(s, generation, CurveField::Name));
    let description = text_input(&editor.description, TextStyle::new(12.0, 400.0))
        .key("curve-description-input")
        .label("Curve description")
        .max_len(CURVE_DESC_MAX)
        .w_full()
        .h(58.0)
        .padding(8.0)
        .radius(8.0)
        .fill(ca(p.base, 0.52))
        .border(1.0, ca(p.tint, 0.18))
        .focus_border(c(p.primary))
        .color(c(TEXT))
        .disabled(!enabled)
        .on_edit_opt(move |s: &mut S| access(s, generation, CurveField::Description))
        .on_input_change(move |s: &mut S, _| changed(s, generation, CurveField::Description));
    let mut body = col()
        .w_full()
        .gap(5.0)
        .child(label("CURVE NAME", 10.0, 600.0, MUTED))
        .child(name)
        .child(label("DESCRIPTION", 10.0, 600.0, MUTED))
        .child(description);
    if let Some(error) = editor.error() {
        body = body.child(label(error, 11.0, 500.0, 0xffaa88));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::Snapshot;
    #[test]
    fn draft_transition_and_stale_text_event() {
        let snap = Snapshot::default();
        let mut model = CurveViewModel::default();
        let mut editor = CurveTextEditor::default();
        editor.sync(&model);
        assert!(!editor.active());
        model.begin_new(&snap).unwrap();
        editor.sync(&model);
        let token = editor.generation();
        assert_eq!(editor.name.text, model.draft().unwrap().name);
        editor
            .edit_mut(&model, token, CurveField::Name)
            .unwrap()
            .text = "My local curve".into();
        editor.changed(&mut model, token, CurveField::Name).unwrap();
        editor
            .edit_mut(&model, token, CurveField::Description)
            .unwrap()
            .text = "A local note".into();
        editor
            .changed(&mut model, token, CurveField::Description)
            .unwrap();
        editor.sync(&model);
        assert_eq!(model.draft().unwrap().name, "My local curve");
        assert_eq!(model.draft().unwrap().description, "A local note");
        model.cancel().unwrap();
        editor.sync(&model);
        model.begin_new(&snap).unwrap();
        editor.sync(&model);
        assert!(editor.edit_mut(&model, token, CurveField::Name).is_none());
        assert_ne!(model.draft().unwrap().name, "My local curve");
    }
    #[test]
    fn text_pending_and_validation_guards() {
        let snap = Snapshot::default();
        let mut model = CurveViewModel::default();
        let mut editor = CurveTextEditor::default();
        model.begin_new(&snap).unwrap();
        editor.sync(&model);
        let g = editor.generation();
        editor.edit_mut(&model, g, CurveField::Name).unwrap().text = "".into();
        editor.changed(&mut model, g, CurveField::Name).unwrap();
        assert!(model.validate_draft().is_err());
        assert!(!editor.permit_save(&model));
        editor.edit_mut(&model, g, CurveField::Name).unwrap().text = "Valid".into();
        editor.changed(&mut model, g, CurveField::Name).unwrap();
        assert!(editor.permit_save(&model));
        let (token, _) = model.request_save(&snap).unwrap();
        assert!(editor.edit_mut(&model, g, CurveField::Name).is_none());
        assert_eq!(
            editor.changed(&mut model, g, CurveField::Name),
            Err(Denied::Busy)
        );
        model.finish(token, Err("test failure".into()), &snap);
        editor.sync(&model);
        assert!(editor.active());
        assert_eq!(editor.name.text, "Valid");
    }
}
