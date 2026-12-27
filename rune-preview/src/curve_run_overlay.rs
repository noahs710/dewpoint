//! Rune overlay and owned backend adapter. Parent owns state/navigation wiring.
use crate::{State,Palette,TEXT,MUTED,DIM,ca,label,mono,panel,core_bridge::ActionId,engine_session::SessionMode,ui_backend::UiBackend};
use crate::curve_run_confirmation::{ScopedCurveBackend,CurveRunReview};
use dewpoint_core::{curve::Curve,engine::{CurveRunScope,Op},snapshot::Snapshot};
use rune::{El,ScrollSpec,col,el,row};
use std::sync::Arc;
impl ScopedCurveBackend for UiBackend{
    fn owned_mode(&self)->Option<SessionMode>{UiBackend::owned_mode(self)}
    fn is_closed(&self)->bool{UiBackend::is_closed(self)}
    fn pending_count(&self)->usize{UiBackend::pending_count(self)}
    fn snapshot(&self)->Arc<Snapshot>{UiBackend::snapshot(self)}
    fn capture_curve_run(&self,displayed:&Snapshot,curve:&Curve)->Result<CurveRunScope,String>{UiBackend::capture_curve_run(self,displayed,curve)}
    fn dispatch_curve_run(&mut self,scope:CurveRunScope,op:Op)->Result<ActionId,String>{self.dispatch_curve_scoped(scope,op).map_err(|e|e.to_string())}
}
fn button(p:Palette,key:&str,title:&str,primary:bool,enabled:bool)->El{
    let ui=el().w(155.).h(40.).radius(20.).center().border(1.,ca(if primary{p.primary}else{p.tint},0.18))
        .fill(ca(if primary&&enabled{p.primary}else{p.tint},0.10)).key(key.to_owned()).role("button").label(title).disabled(!enabled)
        .child(label(title,13.,600.,if primary&&enabled{p.primary}else{MUTED}));
    if enabled{ui.focusable(true).hover(ca(p.primary,0.18))}else{ui}
}
pub fn confirmation_view(p:Palette,review:&CurveRunReview)->El{
    let token=review.token;
    let mut steps=col().gap(4.).h(160.).scroll(ScrollSpec::default());
    for k in review.curve.sorted(){steps=steps.child(row().justify_between().gap(8.).child(mono(format!("{:.1}s",k.t),12.,TEXT)).child(mono(format!("{:.0}°F",k.temp_f),12.,p.primary)).child(label(k.interp.label(),11.,400.,DIM)));}
    let confirm=button(p,"curve-run-confirm","Confirm Run",true,!review.expired);
    let confirm=if !review.expired{confirm.on_press(move|s:&mut State|s.confirm_curve_run(token))}else{confirm};
    panel(p).w(480.).padding(18.).gap(12.)
        .child(label("Run saved curve?",21.,600.,TEXT))
        .child(label(review.curve.name.clone(),18.,600.,p.primary))
        .child(label(format!("Device: {}",review.device_name),12.,500.,TEXT))
        .child(label(format!("{} keyframes · {:.1}s",review.curve.keyframes.len(),review.curve.duration_s),12.,500.,MUTED))
        .child(steps)
        .child(label("Confirming requests a physical curve run. The device, saved curve and scratch backup must still pass core verification before anything starts.",12.,400.,MUTED).wrap())
        .child(label(if review.expired{"Review expired. Cancel and reopen to review the latest curve.".into()}else{format!("Review expires in {}s.",review.expires_in_s)},12.,500.,if review.expired{0xffaa88}else{DIM}))
        .child(row().gap(8.).child(button(p,"curve-run-cancel","Cancel",false,true).on_press(move|s:&mut State|s.cancel_curve_run(token))).child(confirm))
}
