//! Local preview values for original Appearance opacity settings; not native alpha proof.
use dewpoint_core::store::{MIN_OPACITY, Settings};
#[derive(Clone, Debug, PartialEq)]
pub struct OpacityModel {
    draft: [f32; 2],
    confirmed: [f32; 2],
    drag: Option<(usize, f32)>,
}
fn clamp(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(MIN_OPACITY, 1.0)
    } else {
        1.0
    }
}
fn index(window: bool) -> usize {
    if window { 0 } else { 1 }
}
impl OpacityModel {
    pub fn new(s: &Settings) -> Self {
        let a = [clamp(s.window_opacity), clamp(s.hud_opacity)];
        Self {
            draft: a,
            confirmed: a,
            drag: None,
        }
    }
    pub fn value(&self, window: bool) -> f32 {
        self.draft[index(window)]
    }
    pub fn confirmed(&self, window: bool) -> f32 {
        self.confirmed[index(window)]
    }
    pub fn is_dragging(&self, window: bool) -> bool {
        self.drag.is_some_and(|(i, _)| i == index(window))
    }
    pub fn sync(&mut self, s: &Settings) {
        let next = [clamp(s.window_opacity), clamp(s.hud_opacity)];
        for i in 0..2 {
            if next[i] != self.confirmed[i] && !self.drag.is_some_and(|(d, _)| d == i) {
                self.draft[i] = next[i]
            }
        }
        self.confirmed = next;
    }
    pub fn begin(&mut self, window: bool) {
        let i = index(window);
        if self.drag.is_none() {
            self.drag = Some((i, self.draft[i]));
        }
    }
    pub fn drag_to(&mut self, window: bool, x: f32, width: f32) {
        let i = index(window);
        if !self.drag.is_some_and(|(d, _)| d == i)
            || !x.is_finite()
            || !width.is_finite()
            || width <= 0.0
        {
            return;
        }
        let min_pct = (MIN_OPACITY * 100.0).round() as f64;
        let percent = min_pct + ((x as f64) / (width as f64)).clamp(0.0, 1.0) * (100.0 - min_pct);
        self.draft[i] = clamp((percent.round() / 100.0) as f32);
    }
    pub fn end(&mut self, window: bool, cancelled: bool) -> Option<f32> {
        let i = index(window);
        let (d, before) = self.drag?;
        if d != i {
            return None;
        }
        self.drag = None;
        if cancelled {
            self.draft[i] = before;
            return None;
        }
        (self.draft[i] != before).then_some(self.draft[i])
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clamp_cancel_and_commit_are_local_until_explicit() {
        let s = Settings::default();
        let mut m = OpacityModel::new(&s);
        m.begin(true);
        m.drag_to(true, -10., 100.);
        assert_eq!(m.value(true), MIN_OPACITY);
        assert_eq!(m.confirmed(true), 1.);
        assert!(m.end(true, true).is_none());
        assert_eq!(m.value(true), 1.);
        m.begin(false);
        m.drag_to(false, 50., 100.);
        assert_eq!(m.end(false, false), Some(0.68));
        assert_eq!(m.confirmed(false), 1.);
    }
    #[test]
    fn invalid_drag_and_independent_confirmed_settings() {
        let mut s = Settings::default();
        let mut m = OpacityModel::new(&s);
        m.begin(true);
        m.drag_to(false, 0., 10.);
        m.drag_to(true, f32::NAN, 10.);
        assert_eq!(m.value(true), 1.);
        assert!(m.end(true, false).is_none());
        s.hud_opacity = 0.55;
        m.sync(&s);
        assert_eq!(m.value(false), 0.55);
        assert_eq!(m.value(true), 1.);
    }
}
