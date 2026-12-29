//! Rune overlay and owned backend adapter. Parent owns state/navigation wiring.
use crate::{State,Palette,TEXT,MUTED,DIM,label,mono,core_bridge::ActionId,engine_session::SessionMode,ui_backend::UiBackend};
use crate::curve_run_confirmation::{ScopedCurveBackend,CurveRunReview};
use dewpoint_core::{curve::Curve,engine::{CurveRunScope,Op},snapshot::Snapshot};
use rune::{El,ScrollSpec,col,row};
use std::sync::Arc;
use crate::overlays::{sheet_action, sheet_list_row, sheet_separator, sheet_title, SheetAction};
impl ScopedCurveBackend for UiBackend{
    fn owned_mode(&self)->Option<SessionMode>{UiBackend::owned_mode(self)}
    fn is_closed(&self)->bool{UiBackend::is_closed(self)}
    fn pending_count(&self)->usize{UiBackend::pending_count(self)}
    fn snapshot(&self)->Arc<Snapshot>{UiBackend::snapshot(self)}
    fn capture_curve_run(&self,displayed:&Snapshot,curve:&Curve)->Result<CurveRunScope,String>{UiBackend::capture_curve_run(self,displayed,curve)}
    fn dispatch_curve_run(&mut self,scope:CurveRunScope,op:Op)->Result<ActionId,String>{self.dispatch_curve_scoped(scope,op).map_err(|e|e.to_string())}
}
pub fn confirmation_view(p: Palette, review: &CurveRunReview) -> El {
    let token = review.token;
    let mut steps = col().w_full().min_w(0.).gap(3.).h(160.).scroll(ScrollSpec::default());
    for k in review.curve.sorted() {
        steps = steps.child(sheet_list_row().padding(7.)
            .child(mono(format!("{:.1}s", k.t), 12., TEXT).w(70.))
            .child(mono(format!("{:.0}°F", k.temp_f), 12., TEXT).grow(1.).min_w(0.))
            .child(label(k.interp.label(), 12., 400., MUTED).wrap()));
    }
    let confirm = sheet_action(p, "curve-run-confirm", "Run Curve", SheetAction::Primary, !review.expired);
    let confirm = if review.expired { confirm } else { confirm.on_press(move |s: &mut State| s.confirm_curve_run(token)) };
    col().w(480.).padding(20.).gap(12.)
        .child(sheet_title("Run saved curve?", "Review the selected curve and device before heating."))
        .child(label(review.curve.name.clone(), 16., 650., TEXT).wrap_anywhere().min_w(0.))
        .child(sheet_list_row().flex_wrap()
            .child(label(format!("Device: {}", review.device_name), 13., 500., TEXT).grow(1.).min_w(0.).wrap_anywhere())
            .child(label(format!("{} keyframes · {:.1}s", review.curve.keyframes.len(), review.curve.duration_s), 12., 500., MUTED).wrap()))
        .child(row().gap(8.).center_y().w_full()
            .child(label("Time", 11.5, 600., MUTED).w(70.))
            .child(label("Target", 11.5, 600., MUTED).grow(1.))
            .child(label("Interpolation", 11.5, 600., MUTED)))
        .child(steps)
        .child(sheet_separator())
        .child(label("The device, saved curve and scratch backup must still pass core verification before anything starts.", 12.5, 400., MUTED).wrap())
        .child(label(if review.expired { "Review expired. Cancel and reopen to review the latest curve.".into() }
            else { format!("Review expires in {}s.", review.expires_in_s) },
            12., 500., if review.expired { 0xffaa88 } else { DIM }).wrap().role("status"))
        .child(row().gap(8.).w_full().justify_end().flex_wrap()
            .child(sheet_action(p, "curve-run-cancel", "Cancel", SheetAction::Secondary, true)
                .on_press(move |s: &mut State| s.cancel_curve_run(token)))
            .child(confirm))
}
