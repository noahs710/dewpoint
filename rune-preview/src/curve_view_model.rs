//! Toolkit-independent, snapshot-backed curve editor. This module only constructs
//! explicit local library SaveCurve/DeleteCurve operations. It never runs a curve,
//! touches hardware, accesses files or dispatches an operation.
use dewpoint_core::{
    curve::{CURVE_DESC_MAX, CURVE_NAME_MAX, KEYFRAME_MAX_T, Curve, Interp, Keyframe},
    curve_shapes::CurveShape,
    engine::Op,
    fields::{SAFE_TEMP_MAX_F, SAFE_TEMP_MIN_F, UI_DURATION_MAX_S, UI_DURATION_MIN_S},
    snapshot::Snapshot,
};

// Existing editable local New Curve placeholders. Starter shapes reuse these
// values but do not create a preset, save, or start a device session.
const NEW_DRAFT_LOW_F: f64 = 470.0;
const NEW_DRAFT_HIGH_F: f64 = 505.0;
const NEW_DRAFT_DURATION_S: f64 = 45.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurveToken(u64);
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denied {
    Busy,
    DraftOpen,
    NoDraft,
    MissingCurve,
    Builtin,
    Running,
    Changed,
    Unchanged,
    DuplicateName,
    Invalid(String),
    TokenExhausted,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receipt {
    Saved(String),
    Deleted(String),
    Failure(String),
    Unconfirmed,
    Ignored,
}
#[derive(Debug, Clone)]
struct Draft {
    curve: Curve,
    base: Option<Curve>,
    point: usize,
}

/// One local gesture owns a single point until commit or cancellation.
/// Keeping the original f64 data (not rounded display/pixel values) makes
/// cancellation exact, even for a previously saved high-precision curve.
#[derive(Debug, Clone)]
struct KeyframeDrag {
    index: usize,
    before: Keyframe,
    prior_point: usize,
}
#[derive(Debug, Clone)]
enum Action {
    Save(Curve),
    Delete(String),
}
#[derive(Debug, Clone)]
struct Pending {
    token: CurveToken,
    action: Action,
}
/// Only the latest confirmed snapshot owns the library. Drafts do not mutate it.
#[derive(Debug, Default)]
pub struct CurveViewModel {
    selected: Option<String>,
    draft: Option<Draft>,
    drag: Option<KeyframeDrag>,
    pending: Option<Pending>,
    next_token: u64,
}

fn find<'a>(s: &'a Snapshot, id: &str) -> Option<&'a Curve> {
    let mut iter = s.curves.iter().filter(|c| c.id == id);
    let first = iter.next()?;
    iter.next().is_none().then_some(first)
}
fn builtin_id(id: &str) -> bool {
    Curve::builtin_presets().iter().any(|c| c.id == id)
}
fn running(s: &Snapshot, id: &str) -> bool {
    s.curve_run.as_ref().is_some_and(|r| r.curve_id == id)
}
fn taken(s: &Snapshot, id: &str) -> bool {
    s.curves.iter().any(|c| c.id == id) || builtin_id(id)
}
fn name_taken(s: &Snapshot, name: &str, ignore: &str) -> bool {
    s.curves
        .iter()
        .chain(Curve::builtin_presets().iter())
        .any(|c| c.id != ignore && c.name.eq_ignore_ascii_case(name))
}
fn unique_name(s: &Snapshot, base: &str) -> String {
    for n in 1..=1000 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let limit = CURVE_NAME_MAX.saturating_sub(suffix.len());
        let base: String = base.trim().chars().take(limit).collect();
        let candidate = format!("{base}{suffix}");
        if !name_taken(s, &candidate, "") {
            return candidate;
        }
    }
    "New Curve".into() // save preflight still rejects a collision
}
fn unique_id(s: &Snapshot, name: &str) -> Result<String, Denied> {
    // Core's slug is used only for names with ASCII alphanumerics (the other
    // branch generates a random UUID; the view-model stays deterministic).
    let base = if name.bytes().any(|b| b.is_ascii_alphanumeric()) {
        dewpoint_core::curve::slug(name)
    } else {
        "curve".into()
    };
    for n in 1..=1000 {
        let id = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        if id.len() <= 48 && !taken(s, &id) {
            return Ok(id);
        }
    }
    Err(Denied::Invalid(
        "No unused curve identifier available".into(),
    ))
}
fn canonical(c: &Curve) -> Result<Curve, Denied> {
    c.validate().map_err(|e| Denied::Invalid(e.to_string()))?;
    c.clone()
        .validate_and_fix()
        .map_err(|e| Denied::Invalid(e.to_string()))
}
/// Geometry edits remain valid even while a name/description is being typed.
/// Geometry validation still uses the actual core rules; metadata is only
/// substituted on a throwaway validation copy.
fn geometry_valid(curve: &Curve) -> Result<(), Denied> {
    let mut probe = curve.clone();
    probe.id.clear();
    probe.name = "Geometry preview".into();
    probe.description.clear();
    probe.validate().map_err(|e| Denied::Invalid(e.to_string()))
}
fn matches_save(expected: &Curve, actual: &Curve) -> bool {
    if actual.builtin != expected.builtin {
        return false;
    }
    if !actual.builtin && actual.created_at.trim().is_empty() {
        return false;
    }
    let mut copy = actual.clone();
    if expected.created_at.trim().is_empty() {
        copy.created_at.clear();
    }
    copy == *expected
}
impl CurveViewModel {
    pub fn sync(&mut self, s: &Snapshot) {
        if self.pending.is_some() || self.draft.is_some() {
            return;
        }
        // The starter catalogue is now geometry-only. Keep old factory records
        // in core (imports/overrides/reset still rely on their stable IDs), but
        // don't implicitly select a pristine predefined heat profile.
        let factories = Curve::builtin_presets();
        let listed = |c: &Curve| !c.builtin || factories.iter()
            .find(|factory| factory.id == c.id).is_some_and(|factory| factory != c);
        if self
            .selected
            .as_deref()
            .and_then(|id| find(s, id))
            .is_none_or(|c| !listed(c))
        {
            self.selected = s
                .curves
                .iter()
                .find(|c| listed(c) && find(s, &c.id).is_some())
                .map(|c| c.id.clone());
        }
    }
    pub fn selected_id(&self) -> Option<&str> {
        self.selected.as_deref()
    }
    pub fn selected<'a>(&self, s: &'a Snapshot) -> Option<&'a Curve> {
        find(s, self.selected.as_deref()?)
    }
    pub fn draft(&self) -> Option<&Curve> {
        self.draft.as_ref().map(|d| &d.curve)
    }
    pub fn selected_keyframe(&self) -> Option<usize> {
        self.draft.as_ref().map(|d| d.point)
    }
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn is_dirty(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|d| d.base.as_ref() != Some(&d.curve))
    }
    pub fn preview_curve<'a>(&'a self, s: &'a Snapshot) -> Option<&'a Curve> {
        self.draft().or_else(|| self.selected(s))
    }
    pub fn preview_samples(&self, s: &Snapshot, count: usize) -> Result<Vec<(f64, f64)>, Denied> {
        let c = self.preview_curve(s).ok_or(Denied::MissingCurve)?;
        geometry_valid(c)?;
        if !(2..=2048).contains(&count) {
            return Err(Denied::Invalid("preview requires 2..2048 samples".into()));
        }
        // Retain exact keyframe times in addition to uniform samples so Hold
        // segments and endpoint values survive chart resolution.
        let mut times: Vec<f64> = (0..count)
            .map(|i| i as f64 * c.duration_s / (count - 1) as f64)
            .collect();
        times.extend(c.keyframes.iter().map(|k| k.t));
        for pair in c.sorted().windows(2) {
            if pair[0].interp == Interp::Hold {
                // Include a real sample just before the step so a chart that
                // joins points with lines does not draw a spurious broad ramp.
                let before = pair[1].t - ((pair[1].t - pair[0].t) * 1e-7);
                if before > pair[0].t && before < pair[1].t {
                    times.push(before);
                }
            }
        }
        times.sort_by(f64::total_cmp);
        times.dedup();
        Ok(times.into_iter().map(|t| (t, c.sample(t))).collect())
    }
    pub fn select(&mut self, s: &Snapshot, id: &str) -> Result<(), Denied> {
        self.open_guard()?;
        find(s, id).ok_or(Denied::MissingCurve)?;
        self.selected = Some(id.into());
        Ok(())
    }
    fn open_guard(&self) -> Result<(), Denied> {
        if self.pending.is_some() {
            return Err(Denied::Busy);
        }
        if self.draft.is_some() {
            return Err(Denied::DraftOpen);
        }
        Ok(())
    }
    pub fn begin_new(&mut self, s: &Snapshot) -> Result<(), Denied> {
        self.open_guard()?;
        let curve = Curve::new(
            "",
            unique_name(s, "New Curve"),
            vec![
                Keyframe::new(0.0, NEW_DRAFT_LOW_F, Interp::Smooth),
                Keyframe::new(20.0, NEW_DRAFT_HIGH_F, Interp::Linear),
            ],
            NEW_DRAFT_DURATION_S,
        );
        self.draft = Some(Draft {
            curve,
            base: None,
            point: 0,
        });
        Ok(())
    }
    /// Open a uniquely shape-named local draft with the same editable
    /// placeholders used by New Curve, without exposing an intermediate draft.
    pub fn begin_starter_shape(&mut self, s: &Snapshot, shape: CurveShape) -> Result<(), Denied> {
        let high = if shape == CurveShape::Level { NEW_DRAFT_LOW_F } else { NEW_DRAFT_HIGH_F };
        self.begin_from_shape(s, shape, NEW_DRAFT_LOW_F, high, NEW_DRAFT_DURATION_S)?;
        // The catalogue already describes the shape. Preserve the existing
        // starter's blank editable notes rather than filling them on selection.
        self.edit()?.curve.description.clear();
        Ok(())
    }
    /// Materialize a generic shape with explicit caller-provided parameters.
    /// This creates only an unsaved local draft: no identifier is allocated
    /// until explicit Save, and no existing curve is selected or changed.
    pub fn begin_from_shape(
        &mut self, s: &Snapshot, shape: CurveShape, low_f: f64, high_f: f64, duration_s: f64,
    ) -> Result<(), Denied> {
        self.open_guard()?;
        let mut curve = shape.materialize(low_f, high_f, duration_s)
            .map_err(|e| Denied::Invalid(e.to_string()))?;
        curve.name = unique_name(s, &curve.name);
        let curve = canonical(&curve)?;
        self.draft = Some(Draft { curve, base: None, point: 0 });
        Ok(())
    }
    /// Replace just the geometry of an open draft. Its name, notes, existing
    /// identifier, creation evidence and baseline for Save stay untouched.
    /// Used by the existing draft geometry regression; the current picker
    /// creates fresh drafts only.
    #[cfg(test)]
    pub fn apply_shape(
        &mut self, shape: CurveShape, low_f: f64, high_f: f64, duration_s: f64,
    ) -> Result<(), Denied> {
        self.update_geometry(|c, _| {
            let shape = shape.materialize(low_f, high_f, duration_s)
                .map_err(|e| Denied::Invalid(e.to_string()))?;
            c.duration_s = shape.duration_s;
            c.keyframes = shape.keyframes;
            Ok(0)
        })
    }
    fn edit_base<'a>(&self, s: &'a Snapshot) -> Result<&'a Curve, Denied> {
        self.open_guard()?;
        let base = self.selected(s).ok_or(Denied::MissingCurve)?;
        if base.builtin != builtin_id(&base.id) { return Err(Denied::Builtin); }
        if running(s, &base.id) {
            return Err(Denied::Running);
        }
        base.validate().map_err(|e| Denied::Invalid(e.to_string()))?;
        Ok(base)
    }
    pub fn edit_denial(&self, s: &Snapshot) -> Option<Denied> {
        self.edit_base(s).err()
    }
    pub fn begin_edit(&mut self, s: &Snapshot) -> Result<(), Denied> {
        let base = self.edit_base(s)?.clone();
        let curve = canonical(&base)?;
        self.draft = Some(Draft {
            curve,
            base: Some(base),
            point: 0,
        });
        Ok(())
    }
    pub fn begin_duplicate(&mut self, s: &Snapshot) -> Result<(), Denied> {
        self.open_guard()?;
        let mut curve = canonical(self.selected(s).ok_or(Denied::MissingCurve)?)?;
        curve.id.clear();
        curve.builtin = false;
        curve.created_at.clear();
        curve.name = unique_name(s, &format!("{} copy", curve.name));
        self.draft = Some(Draft {
            curve,
            base: None,
            point: 0,
        });
        Ok(())
    }
    pub fn cancel(&mut self) -> Result<(), Denied> {
        if self.pending.is_some() || self.drag.is_some() {
            return Err(Denied::Busy);
        }
        self.draft.take().ok_or(Denied::NoDraft)?;
        Ok(())
    }
    fn edit(&mut self) -> Result<&mut Draft, Denied> {
        if self.pending.is_some() || self.drag.is_some() {
            return Err(Denied::Busy);
        }
        self.draft.as_mut().ok_or(Denied::NoDraft)
    }
    pub fn set_name(&mut self, name: &str) -> Result<(), Denied> {
        if name.chars().count() > CURVE_NAME_MAX {
            return Err(Denied::Invalid("Curve name too long".into()));
        }
        self.edit()?.curve.name = name.into();
        Ok(())
    }
    pub fn set_description(&mut self, description: &str) -> Result<(), Denied> {
        if description.chars().count() > CURVE_DESC_MAX {
            return Err(Denied::Invalid("Curve description too long".into()));
        }
        self.edit()?.curve.description = description.into();
        Ok(())
    }
    pub fn select_keyframe(&mut self, index: usize) -> Result<(), Denied> {
        let d = self.edit()?;
        if index >= d.curve.keyframes.len() {
            return Err(Denied::Invalid("Keyframe unavailable".into()));
        }
        d.point = index;
        Ok(())
    }
    fn update_geometry<F>(&mut self, update: F) -> Result<(), Denied>
    where
        F: FnOnce(&mut Curve, usize) -> Result<usize, Denied>,
    {
        let d = self.edit()?;
        let mut curve = d.curve.clone();
        let point = update(&mut curve, d.point)?;
        geometry_valid(&curve)?;
        // The index returned by the closure belongs to its sorted output.
        d.curve = curve;
        d.point = point;
        Ok(())
    }
    /// Strict duration-only validation regression. UI uses proportional resize.
    #[cfg(test)]
    pub fn set_duration(&mut self, seconds: f64) -> Result<(), Denied> {
        self.update_geometry(|c, i| {
            c.duration_s = seconds;
            Ok(i)
        })
    }
    /// Resize an existing draft horizontally, retaining each relative keyframe
    /// position, all temperatures and interpolation modes. An invalid duration
    /// or unrepresentable/collapsed geometry changes nothing.
    pub fn rescale_duration(&mut self, seconds: f64) -> Result<(), Denied> {
        self.update_geometry(|c, i| {
            if !seconds.is_finite() || !(UI_DURATION_MIN_S..=UI_DURATION_MAX_S).contains(&seconds)
                || !c.duration_s.is_finite() || c.duration_s <= 0.0 {
                return Err(Denied::Invalid("Duration unavailable".into()));
            }
            let old = c.duration_s;
            if old != seconds {
                for point in &mut c.keyframes {
                    point.t = if point.t == old { seconds } else { (point.t / old * seconds).min(seconds) };
                }
                c.duration_s = seconds;
            }
            Ok(i)
        })
    }
    /// Capture exact draft geometry before a pointer gesture. No other editor
    /// mutation or Save may occur until this gesture commits or is cancelled.
    pub fn begin_keyframe_drag(&mut self, index: usize) -> Result<(), Denied> {
        let d = self.edit()?;
        let before = d.curve.keyframes.get(index).cloned()
            .ok_or_else(|| Denied::Invalid("Keyframe unavailable".into()))?;
        let prior_point = d.point;
        d.point = index;
        self.drag = Some(KeyframeDrag { index, before, prior_point });
        Ok(())
    }
    /// Pointer motion cannot reorder keyframes or change which keyframe owns
    /// the gesture. Constrain it to the representable interior between its
    /// neighbors and the established duration/temperature ranges. Unlike
    /// direct numeric edits, out-of-bounds pointer travel saturates at the edge.
    pub fn drag_keyframe(&mut self, index: usize, t: f64, temp_f: f64) -> Result<(), Denied> {
        if self.pending.is_some() {
            return Err(Denied::Busy);
        }
        let original_t = self.drag.as_ref().filter(|drag| drag.index == index)
            .map(|drag| drag.before.t).ok_or(Denied::Changed)?;
        if !t.is_finite() || !temp_f.is_finite() {
            return Err(Denied::Invalid("Keyframe values must be finite".into()));
        }
        let d = self.draft.as_mut().ok_or(Denied::NoDraft)?;
        let mut curve = d.curve.clone();
        // Keep a small, fixed separation from neighbors so ordinary drags
        // don't create two times that collapse when exported to hundredths.
        // Older curves with closer spacing retain their original allowable
        // interval; never force a temperature-only gesture to shift time.
        const DRAG_GAP_S: f64 = 0.05;
        let lower = index.checked_sub(1)
            .and_then(|i| curve.keyframes.get(i))
            .map_or(0.0, |p| (p.t + DRAG_GAP_S).min(original_t).max(p.t.next_up()));
        let endpoint = curve.duration_s.min(KEYFRAME_MAX_T);
        let upper = curve.keyframes.get(index + 1)
            .map_or(endpoint, |p| (p.t - DRAG_GAP_S).max(original_t).min(p.t.next_down()))
            .min(endpoint);
        if !lower.is_finite() || !upper.is_finite() || lower > upper {
            return Err(Denied::Invalid("No space between keyframes".into()));
        }
        let point = curve.keyframes.get_mut(index)
            .ok_or_else(|| Denied::Invalid("Keyframe unavailable".into()))?;
        point.t = t.clamp(lower, upper);
        point.temp_f = temp_f.clamp(SAFE_TEMP_MIN_F, SAFE_TEMP_MAX_F);
        geometry_valid(&curve)?;
        d.curve = curve;
        d.point = index;
        Ok(())
    }
    /// End a local drag. Cancellation restores the precise original values
    /// and selection, not a rounded inverse pointer transform.
    pub fn finish_keyframe_drag(&mut self, cancel: bool) -> Result<(), Denied> {
        let drag = self.drag.take().ok_or(Denied::Changed)?;
        let d = self.draft.as_mut().ok_or(Denied::NoDraft)?;
        if cancel {
            let point = d.curve.keyframes.get_mut(drag.index)
                .ok_or_else(|| Denied::Invalid("Keyframe unavailable".into()))?;
            *point = drag.before;
            d.point = drag.prior_point;
        }
        Ok(())
    }
    pub fn add_keyframe(&mut self, t: f64, temp_f: f64, interp: Interp) -> Result<(), Denied> {
        self.update_geometry(|c, _| {
            c.keyframes.push(Keyframe::new(t, temp_f, interp));
            c.keyframes = c.sorted();
            c.keyframes
                .iter()
                .position(|k| k.t == t)
                .ok_or_else(|| Denied::Invalid("Invalid keyframe time".into()))
        })
    }
    pub fn move_keyframe(&mut self, index: usize, t: f64, temp_f: f64) -> Result<(), Denied> {
        self.update_geometry(|c, _| {
            let point = c
                .keyframes
                .get_mut(index)
                .ok_or_else(|| Denied::Invalid("Keyframe unavailable".into()))?;
            point.t = t;
            point.temp_f = temp_f;
            c.keyframes = c.sorted();
            c.keyframes
                .iter()
                .position(|k| k.t == t)
                .ok_or_else(|| Denied::Invalid("Invalid keyframe time".into()))
        })
    }
    pub fn set_interpolation(&mut self, index: usize, interp: Interp) -> Result<(), Denied> {
        self.update_geometry(|c, _| {
            c.keyframes
                .get_mut(index)
                .ok_or_else(|| Denied::Invalid("Keyframe unavailable".into()))?
                .interp = interp;
            Ok(index)
        })
    }
    pub fn remove_keyframe(&mut self, index: usize) -> Result<(), Denied> {
        self.update_geometry(|c, _| {
            if index >= c.keyframes.len() {
                return Err(Denied::Invalid("Keyframe unavailable".into()));
            }
            c.keyframes.remove(index);
            Ok(index.min(c.keyframes.len().saturating_sub(1)))
        })
    }
    pub fn validate_draft(&self) -> Result<Curve, Denied> {
        canonical(self.draft().ok_or(Denied::NoDraft)?)
    }
    fn token(&mut self) -> Result<CurveToken, Denied> {
        self.next_token = self
            .next_token
            .checked_add(1)
            .ok_or(Denied::TokenExhausted)?;
        Ok(CurveToken(self.next_token))
    }
    pub fn request_save(&mut self, s: &Snapshot) -> Result<(CurveToken, Op), Denied> {
        if self.pending.is_some() || self.drag.is_some() {
            return Err(Denied::Busy);
        }
        let mut c = self.validate_draft()?;
        let d = self.draft.as_ref().ok_or(Denied::NoDraft)?;
        if let Some(base) = &d.base {
            if running(s, &base.id) {
                return Err(Denied::Running);
            }
            if find(s, &base.id) != Some(base) {
                return Err(Denied::Changed);
            }
            if canonical(base)? == c {
                return Err(Denied::Unchanged);
            }
        } else {
            c.id = unique_id(s, &c.name)?;
        }
        if name_taken(s, &c.name, &c.id) {
            return Err(Denied::DuplicateName);
        }
        c.builtin = d.base.as_ref().is_some_and(|b| b.builtin);
        c = canonical(&c)?;
        let token = self.token()?;
        self.pending = Some(Pending {
            token,
            action: Action::Save(c.clone()),
        });
        Ok((token, Op::SaveCurve { curve: c }))
    }
    pub fn request_delete(&mut self, s: &Snapshot) -> Result<(CurveToken, Op), Denied> {
        self.open_guard()?;
        let c = self.selected(s).ok_or(Denied::MissingCurve)?;
        if c.builtin || builtin_id(&c.id) {
            return Err(Denied::Builtin);
        }
        if running(s, &c.id) {
            return Err(Denied::Running);
        }
        let id = c.id.clone();
        let token = self.token()?;
        self.pending = Some(Pending {
            token,
            action: Action::Delete(id.clone()),
        });
        Ok((token, Op::DeleteCurve { id }))
    }
    /// Finish once the matched bridge response and its post-command snapshot
    /// have arrived. An acknowledgment without canonical readback is not success.
    pub fn finish(
        &mut self,
        token: CurveToken,
        result: Result<(), String>,
        latest: &Snapshot,
    ) -> Receipt {
        if self.pending.as_ref().map(|p| p.token) != Some(token) {
            return Receipt::Ignored;
        }
        let pending = self.pending.take().expect("token matched");
        if let Err(error) = result {
            return Receipt::Failure(error);
        }
        match pending.action {
            Action::Save(expected) => {
                if let Some(actual) = find(latest, &expected.id) {
                    if matches_save(&expected, actual) {
                        self.selected = Some(actual.id.clone());
                        self.draft = None;
                        return Receipt::Saved(actual.id.clone());
                    }
                }
                Receipt::Unconfirmed
            }
            Action::Delete(id) => {
                if latest.curves.iter().any(|c| c.id == id) {
                    return Receipt::Unconfirmed;
                }
                if self.selected.as_deref() == Some(id.as_str()) {
                    self.selected = None;
                }
                self.sync(latest);
                Receipt::Deleted(id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Snapshot {
        let mut s = Snapshot::default();
        s.curves = Curve::builtin_presets();
        let mut custom = Curve::new(
            "custom-one",
            "Custom One",
            vec![
                Keyframe::new(0.0, 430.0, Interp::Hold),
                Keyframe::new(20.0, 500.0, Interp::Linear),
            ],
            40.0,
        );
        custom.created_at = "2026-01-01T00:00:00Z".into();
        s.curves.push(custom);
        s
    }
    fn wanted(op: Op) -> Curve {
        if let Op::SaveCurve { curve } = op {
            curve
        } else {
            panic!("unexpected operation")
        }
    }
    #[test]
    fn builtin_editable_but_not_deletable_but_duplicate_is_separate() {
        let s = fixture();
        let mut vm = CurveViewModel::default();
        // Legacy factory records remain explicitly addressable for compatibility.
        vm.select(&s, &s.curves[0].id).unwrap();
        assert_eq!(vm.edit_denial(&s), None);
        vm.begin_edit(&s).unwrap();
        vm.set_name("Edited".into()).unwrap();
        let (token,op)=vm.request_save(&s).unwrap();
        let mut saved=s.clone();
        saved.curves[0]=wanted(op);
        assert!(saved.curves[0].builtin);
        assert_eq!(vm.finish(token,Ok(()),&saved),Receipt::Saved(s.curves[0].id.clone()));
        assert!(matches!(vm.request_delete(&s), Err(Denied::Builtin)));
        vm.begin_duplicate(&s).unwrap();
        assert!(vm.draft().unwrap().id.is_empty());
        assert!(!vm.draft().unwrap().builtin);
        let (_, op) = vm.request_save(&s).unwrap();
        let c = wanted(op);
        assert!(!taken(&s, &c.id));
    }
    #[test]
    fn catalogue_default_selects_custom_or_edited_override_not_pristine_factory_heat() {
        let mut s = Snapshot::default();
        s.curves = Curve::builtin_presets();
        let mut vm = CurveViewModel::default();
        vm.sync(&s);
        assert_eq!(vm.selected_id(), None);
        assert!(vm.preview_curve(&s).is_none());
        let factory = s.curves[0].clone();
        s.curves[0].description = "My edited override".into();
        vm.sync(&s);
        assert_eq!(vm.selected_id(), Some(factory.id.as_str()));
        s.curves[0] = factory;
        vm.sync(&s); // reset of a previously visible override
        assert_eq!(vm.selected_id(), None);
        let custom = fixture();
        vm.sync(&custom);
        assert_eq!(vm.selected_id(), Some("custom-one"));
    }
    #[test]
    fn generic_shape_starters_are_unsaved_explicit_drafts_and_never_mutate_library() {
        let s = fixture();
        let before = s.curves.clone();
        let lo = SAFE_TEMP_MIN_F;
        let hi = SAFE_TEMP_MAX_F;
        let mut vm = CurveViewModel::default();
        vm.select(&s, "custom-one").unwrap();
        for shape in CurveShape::ALL {
            let high = if shape == CurveShape::Level { lo } else { hi };
            vm.begin_from_shape(&s, shape, lo, high, 60.).unwrap();
            let c = vm.draft().unwrap();
            assert!(c.id.is_empty() && c.created_at.is_empty() && !c.builtin);
            assert_eq!(c.duration_s, 60.);
            assert!(c.validate().is_ok());
            assert_eq!(vm.selected_id(), Some("custom-one"));
            assert!(!vm.is_pending());
            assert_eq!(s.curves, before);
            assert!(matches!(vm.begin_from_shape(&s, shape, lo, high, 60.), Err(Denied::DraftOpen)));
            vm.cancel().unwrap();
        }
        assert!(vm.begin_from_shape(&s, CurveShape::Rise, hi, lo, 60.).is_err());
        assert!(vm.draft().is_none());
        // Saving through the existing explicit receipt path still allocates
        // a unique custom ID and waits for confirmed readback.
        vm.begin_from_shape(&s, CurveShape::Arch, lo, hi, 60.).unwrap();
        let (_, op) = vm.request_save(&s).unwrap();
        let saved = wanted(op);
        assert!(!saved.id.is_empty() && !taken(&s, &saved.id) && !saved.builtin);
        assert_eq!(s.curves, before);
    }
    #[test]
    fn applying_shape_and_duration_reshape_preserve_existing_saved_identity() {
        let s = fixture();
        let mut vm = CurveViewModel::default();
        vm.select(&s, "custom-one").unwrap();
        vm.begin_edit(&s).unwrap();
        let previous = vm.draft().unwrap().clone();
        let lo = SAFE_TEMP_MIN_F;
        let hi = SAFE_TEMP_MAX_F;
        assert!(vm.apply_shape(CurveShape::Valley, hi, lo, 60.).is_err());
        assert_eq!(vm.draft(), Some(&previous));
        vm.apply_shape(CurveShape::Valley, lo, hi, 60.).unwrap();
        let shaped = vm.draft().unwrap().clone();
        assert_eq!(shaped.id, previous.id);
        assert_eq!(shaped.name, previous.name);
        assert_eq!(shaped.description, previous.description);
        assert_eq!(shaped.tags, previous.tags);
        assert_eq!(shaped.created_at, previous.created_at);
        vm.rescale_duration(120.).unwrap();
        let scaled = vm.draft().unwrap().clone();
        for (a, b) in shaped.keyframes.iter().zip(&scaled.keyframes) {
            assert!((a.t / shaped.duration_s - b.t / scaled.duration_s).abs() < 1e-12);
            assert_eq!(a.temp_f, b.temp_f);
            assert_eq!(a.interp, b.interp);
        }
        assert!(vm.rescale_duration(f64::NAN).is_err());
        assert!(vm.rescale_duration(UI_DURATION_MIN_S - 1.).is_err());
        assert_eq!(vm.draft(), Some(&scaled));
        vm.rescale_duration(UI_DURATION_MIN_S).unwrap();
        assert!(vm.draft().unwrap().validate().is_ok());
        let (_, op) = vm.request_save(&s).unwrap();
        assert_eq!(wanted(op).id, previous.id);
        assert_eq!(s.curves.last(), Some(&previous));
    }
    #[test]
    fn keyframe_drag_is_atomic_stable_index_and_precisely_cancelable() {
        let s = fixture();
        let mut vm = CurveViewModel::default();
        vm.begin_new(&s).unwrap();
        vm.add_keyframe(10.123456789, 480.123456789, Interp::Hold).unwrap();
        vm.select_keyframe(0).unwrap();
        let previous = vm.draft().unwrap().clone();
        assert!(matches!(vm.drag_keyframe(1, 11., 500.), Err(Denied::Changed)));
        vm.begin_keyframe_drag(1).unwrap();
        assert!(vm.is_dragging());
        assert_eq!(vm.selected_keyframe(), Some(1));
        assert!(matches!(vm.begin_keyframe_drag(2), Err(Denied::Busy)));
        assert!(matches!(vm.drag_keyframe(2, 11., 500.), Err(Denied::Changed)));
        assert!(vm.drag_keyframe(1, f64::NAN, 500.).is_err());
        assert_eq!(vm.draft(), Some(&previous));
        vm.drag_keyframe(1, 999., SAFE_TEMP_MAX_F + 1.).unwrap();
        let moved = vm.draft().unwrap();
        assert!(moved.keyframes[1].t < moved.keyframes[2].t);
        assert_eq!(moved.keyframes[1].temp_f, SAFE_TEMP_MAX_F);
        assert_eq!(moved.keyframes[1].interp, Interp::Hold);
        assert_eq!(moved.keyframes[0], previous.keyframes[0]);
        assert_eq!(moved.keyframes[2], previous.keyframes[2]);
        assert_eq!(vm.selected_keyframe(), Some(1));
        assert!(matches!(vm.move_keyframe(1, 15., 500.), Err(Denied::Busy)));
        assert!(matches!(vm.rescale_duration(60.), Err(Denied::Busy)));
        assert!(matches!(vm.request_save(&s), Err(Denied::Busy)));
        assert!(matches!(vm.cancel(), Err(Denied::Busy)));
        vm.finish_keyframe_drag(true).unwrap();
        assert!(!vm.is_dragging());
        assert_eq!(vm.draft(), Some(&previous));
        assert_eq!(vm.selected_keyframe(), Some(0));
        vm.begin_keyframe_drag(1).unwrap();
        vm.drag_keyframe(1, -999., SAFE_TEMP_MIN_F - 1.).unwrap();
        let committed = vm.draft().unwrap().clone();
        assert!(committed.keyframes[1].t > committed.keyframes[0].t);
        assert_eq!(committed.keyframes[1].temp_f, SAFE_TEMP_MIN_F);
        vm.finish_keyframe_drag(false).unwrap();
        assert_eq!(vm.draft(), Some(&committed));
        assert_eq!(vm.selected_keyframe(), Some(1));
        assert!(matches!(vm.drag_keyframe(1, 11., 500.), Err(Denied::Changed)));
        assert!(!vm.is_pending());
    }
    #[test]
    fn edit_admission_matches_action_and_rejects_builtin_id_alias() {
        let mut s = fixture();
        let mut vm = CurveViewModel::default();
        vm.select(&s, "custom-one").unwrap();
        assert_eq!(vm.edit_denial(&s), None);
        vm.begin_edit(&s).unwrap();
        assert_eq!(vm.edit_denial(&s), Some(Denied::DraftOpen));
        vm.cancel().unwrap();
        s.curves.last_mut().unwrap().name.clear();
        assert!(matches!(vm.edit_denial(&s), Some(Denied::Invalid(_))));
        assert!(matches!(vm.begin_edit(&s), Err(Denied::Invalid(_))));
        s.curves[0].builtin = false;
        vm.select(&s, &s.curves[0].id).unwrap();
        assert_eq!(vm.edit_denial(&s), Some(Denied::Builtin));
        assert_eq!(vm.begin_edit(&s), Err(Denied::Builtin));
    }
    #[test]
    fn geometry_updates_are_atomic_and_follow_moved_keyframe() {
        let s = fixture();
        let mut vm = CurveViewModel::default();
        vm.begin_new(&s).unwrap();
        vm.add_keyframe(10.0, 480.0, Interp::Hold).unwrap();
        assert_eq!(vm.selected_keyframe(), Some(1));
        vm.move_keyframe(1, 30.0, 490.0).unwrap();
        assert_eq!(vm.selected_keyframe(), Some(2));
        let prior = vm.draft().unwrap().clone();
        assert!(vm.move_keyframe(2, 20.0, 490.0).is_err());
        assert!(vm.set_duration(15.0).is_err());
        assert!(vm.add_keyframe(f64::NAN, 500.0, Interp::Linear).is_err());
        assert_eq!(vm.draft(), Some(&prior));
        vm.remove_keyframe(2).unwrap();
        assert!(vm.remove_keyframe(1).is_err());
        assert_eq!(vm.draft().unwrap().keyframes.len(), 2);
    }
    #[test]
    fn canonical_preview_preserves_hold_and_real_endpoint() {
        let s = fixture();
        let mut vm = CurveViewModel::default();
        vm.select(&s, "custom-one").unwrap();
        let samples = vm.preview_samples(&s, 4).unwrap();
        assert!(samples.contains(&(20.0, 500.0)));
        assert!(
            samples
                .iter()
                .any(|(t, v)| *t > 19.999 && *t < 20.0 && *v == 430.0)
        );
        assert!(
            samples
                .iter()
                .filter(|(t, _)| *t < 20.0)
                .all(|(_, v)| *v == 430.0)
        );
        assert_eq!(samples.last().copied(), Some((40.0, 500.0)));
    }
    #[test]
    fn stale_edit_and_duplicate_name_fail_before_operation() {
        let mut s = fixture();
        let mut vm = CurveViewModel::default();
        vm.select(&s, "custom-one").unwrap();
        vm.begin_edit(&s).unwrap();
        vm.set_name(&s.curves[0].name).unwrap();
        assert!(matches!(vm.request_save(&s), Err(Denied::DuplicateName)));
        vm.set_name("Changed").unwrap();
        s.curves.last_mut().unwrap().description = "Other edit".into();
        assert!(matches!(vm.request_save(&s), Err(Denied::Changed)));
    }
    #[test]
    fn save_failure_and_ack_without_readback_keep_draft() {
        let s = fixture();
        let mut vm = CurveViewModel::default();
        vm.begin_new(&s).unwrap();
        let (t, _) = vm.request_save(&s).unwrap();
        assert!(matches!(vm.set_name("Busy"), Err(Denied::Busy)));
        assert_eq!(vm.finish(CurveToken(t.0 + 1), Ok(()), &s), Receipt::Ignored);
        assert_eq!(vm.finish(t, Ok(()), &s), Receipt::Unconfirmed);
        assert!(vm.draft().is_some());
        let (t, _) = vm.request_save(&s).unwrap();
        assert_eq!(
            vm.finish(t, Err("disk unavailable".into()), &s),
            Receipt::Failure("disk unavailable".into())
        );
        assert!(vm.draft().is_some());
    }
    #[test]
    fn matching_save_and_delete_receipts_require_snapshot_confirmation() {
        let mut s = fixture();
        let mut vm = CurveViewModel::default();
        vm.begin_new(&s).unwrap();
        vm.set_name("  Example  ").unwrap();
        let (t, op) = vm.request_save(&s).unwrap();
        let mut actual = wanted(op);
        assert_eq!(actual.name, "Example");
        actual.created_at = "2026-01-01T00:00:00Z".into();
        let id = actual.id.clone();
        s.curves.push(actual);
        assert_eq!(vm.finish(t, Ok(()), &s), Receipt::Saved(id.clone()));
        assert!(vm.draft().is_none());
        assert_eq!(vm.selected_id(), Some(id.as_str()));
        let (t, op) = vm.request_delete(&s).unwrap();
        assert!(matches!(op,Op::DeleteCurve{id:ref x} if x==&id));
        assert_eq!(vm.finish(t, Ok(()), &s), Receipt::Unconfirmed);
        let (t, _) = vm.request_delete(&s).unwrap();
        s.curves.retain(|c| c.id != id);
        assert_eq!(vm.finish(t, Ok(()), &s), Receipt::Deleted(id));
    }
}
