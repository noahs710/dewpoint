//! Single-use confirmation of an exact saved Heat Curve Studio curve.
//! No device dispatch except the scoped callback after explicit confirmation.
use crate::{core_bridge::ActionId, engine_session::SessionMode};
use dewpoint_core::{curve::Curve,engine::{CurveRunScope,Op,PhysicalDeviceScope},fields::OpState, snapshot::Snapshot};
use std::{sync::Arc,time::{Duration,Instant,SystemTime,UNIX_EPOCH}};

const REVIEW_MAX:Duration=Duration::from_secs(30);
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub struct CurveRunToken(u64);
#[derive(Clone,Debug)]pub struct CurveRunReview {
    pub token:CurveRunToken,
    pub curve:Curve,
    pub device_name:String,
    pub expires_in_s:u64,
    pub expired:bool,
}
pub trait ScopedCurveBackend {
    fn owned_mode(&self)->Option<SessionMode>;
    fn is_closed(&self)->bool;
    fn pending_count(&self)->usize;
    fn snapshot(&self)->Arc<Snapshot>;
    fn capture_curve_run(&self,displayed:&Snapshot,curve:&Curve)->Result<CurveRunScope,String>;
    fn dispatch_curve_run(&mut self,scope:CurveRunScope,op:Op)->Result<ActionId,String>;
}
struct Pending {
    token:CurveRunToken,
    opened:Instant,
    displayed:Arc<Snapshot>,
    curve:Curve,
    device:PhysicalDeviceScope,
    scope:CurveRunScope,
}
#[derive(Default)]pub struct CurveRunConfirmation{pending:Option<Pending>,sequence:u64}
impl std::fmt::Debug for CurveRunConfirmation {fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
    f.debug_struct("CurveRunConfirmation").field("has_review",&self.pending.is_some()).finish_non_exhaustive()
}}
fn now_ms()->u64{SystemTime::now().duration_since(UNIX_EPOCH).map(|d|d.as_millis().min(u64::MAX as u128)as u64).unwrap_or(0)}
fn exact_curve(a:&Curve,b:&Curve)->bool{match(serde_json::to_vec(a),serde_json::to_vec(b)){(Ok(a),Ok(b))=>a==b,_=>false}}
fn unique_curve(s:&Snapshot,c:&Curve)->bool{
    let mut rows=s.curves.iter().filter(|row|row.id==c.id);
    rows.next().is_some_and(|row|exact_curve(row,c))&&rows.next().is_none()
}
fn ready(s:&Snapshot)->bool{
    !s.live.stale && s.live.updated_ms!=0&&now_ms().checked_sub(s.live.updated_ms).is_some_and(|age|age<=4000)
        && !s.live.heating && !s.session.active && !s.session.curve_run && s.curve_run.is_none()
        && !s.scan.scanning && matches!(s.live.state,OpState::Idle|OpState::TempSelect)
}
/// Explain the exact snapshot-only readiness checks used by Curve Run. This
/// does not admit a request or replace the scoped core wire validation.
pub fn snapshot_run_denial(s: &Snapshot) -> Option<&'static str> {
    if s.scan.scanning { return Some("Run unavailable while scanning for a device."); }
    if PhysicalDeviceScope::from_snapshot(s).is_none() { return Some("Run requires a verified physical device connection."); }
    if s.live.stale || s.live.updated_ms == 0 || now_ms().checked_sub(s.live.updated_ms).is_none_or(|age| age > 4000) {
        return Some("Run unavailable: waiting for fresh device telemetry.");
    }
    if s.live.heating || s.session.active || s.session.curve_run || s.curve_run.is_some() {
        return Some("Run unavailable while another session is active.");
    }
    if !matches!(s.live.state, OpState::Idle | OpState::TempSelect) {
        return Some("Run requires the device to report idle or profile selection.");
    }
    if s.active_slot.is_none() { return Some("Run unavailable: current flash slot is unconfirmed."); }
    if s.settings.emergency_cutoff {
        let cutoff = s.settings.emergency_cutoff_f;
        if !cutoff.is_finite() { return Some("Run unavailable: invalid emergency cutoff."); }
        let limit = if cutoff > 400.0 { cutoff } else { dewpoint_core::fields::EMERGENCY_TEMP_F };
        if !s.live.temp_f.is_finite() || s.live.temp_f >= limit ||
            crate::control_intents::secondary_thermal_guard(s, limit).is_err() {
            return Some("Run unavailable: safe thermal readings not verified.");
        }
    }
    None
}
fn basis_matches(a:&Snapshot,b:&Snapshot)->bool{
    let Some(slot)=a.active_slot else{return false;};
    let profile=|s:&Snapshot,slot|s.profiles.iter().filter(|p|p.slot==slot).cloned().collect::<Vec<_>>();
    let active=profile(a,slot);let scratch=profile(a,3);
    a.active_slot==b.active_slot&&active.len()==1&&scratch.len()==1&&active==profile(b,slot)&&scratch==profile(b,3)
        && a.settings.curve_driver_live==b.settings.curve_driver_live
        && a.settings.emergency_cutoff==b.settings.emergency_cutoff
        && a.settings.emergency_cutoff_f==b.settings.emergency_cutoff_f
        && b.live.updated_ms>=a.live.updated_ms
}
/// UI-only render condition; core owns final admission and actual wire reads.
pub fn can_request(mode:Option<SessionMode>,live_launch:bool,closed:bool,pending:usize,s:&Snapshot)->bool{
    mode==Some(SessionMode::CallerOwnedStore)&&live_launch&&!closed&&pending==0
        &&PhysicalDeviceScope::from_snapshot(s).is_some()&&ready(s)&&snapshot_run_denial(s).is_none()
}
impl CurveRunConfirmation {
    pub fn request<B:ScopedCurveBackend>(&mut self,b:&B,live_launch:bool,displayed:&Snapshot,curve:&Curve,now:Instant)->Result<CurveRunReview,String>{
        if self.pending.is_some(){return Err("Dismiss the existing curve confirmation first.".into());}
        let current=b.snapshot();
        if !can_request(b.owned_mode(),live_launch,b.is_closed(),b.pending_count(),displayed)
            ||!can_request(b.owned_mode(),live_launch,b.is_closed(),b.pending_count(),&current){
            return Err(snapshot_run_denial(&current).or_else(|| snapshot_run_denial(displayed)).unwrap_or("Curve run requires an owned live session with no pending requests.").into());
        }
        let device=PhysicalDeviceScope::from_snapshot(displayed).ok_or("Physical device unavailable.")?;
        if !device.matches_snapshot(&current)||!basis_matches(displayed,&current)||!unique_curve(displayed,curve)||!unique_curve(&current,curve)||curve.validate().is_err(){return Err("The displayed saved curve or device state changed. Review again.".into());}
        let sequence=self.sequence.checked_add(1).ok_or("Curve confirmation sequence exhausted.")?;
        // Exactly one capture, before showing confirmation; no later refresh.
        let scope=b.capture_curve_run(displayed,curve)?;
        self.sequence=sequence;
        self.pending=Some(Pending{token:CurveRunToken(sequence),opened:now,displayed:Arc::new(displayed.clone()),curve:curve.clone(),device,scope});
        self.review(now).ok_or("Curve confirmation unavailable.".into())
    }
    pub fn review(&self,now:Instant)->Option<CurveRunReview>{
        let p=self.pending.as_ref()?;
        let remaining=now.checked_duration_since(p.opened).and_then(|age|REVIEW_MAX.checked_sub(age));
        let expired=remaining.is_none_or(|time|time.is_zero());
        let expires_in_s=remaining.map(|time|time.as_secs()+u64::from(time.subsec_nanos()!=0)).unwrap_or(0);
        let device_name=p.displayed.device.as_ref().map(|d|if !d.device_name.trim().is_empty(){d.device_name.clone()}else if !d.model.trim().is_empty(){d.model.clone()}else{"Connected physical device".into()}).unwrap_or_else(||"Connected physical device".into());
        Some(CurveRunReview{token:p.token,curve:p.curve.clone(),device_name,expires_in_s,expired})
    }
    pub fn confirm<B:ScopedCurveBackend>(&mut self,b:&mut B,live_launch:bool,token:CurveRunToken,now:Instant)->Result<ActionId,String>{
        let pending=self.pending.as_ref().ok_or("No current curve confirmation.")?;
        if pending.token!=token{return Err("This curve confirmation is no longer current.".into());}
        let p=self.pending.take().unwrap(); // consume on ANY matching-token confirmation
        if now.checked_duration_since(p.opened).is_none_or(|age|age>=REVIEW_MAX){return Err("Curve review expired; open a new confirmation.".into());}
        let current=b.snapshot();
        if !can_request(b.owned_mode(),live_launch,b.is_closed(),b.pending_count(),&current)
            ||!p.device.matches_snapshot(&current)||!basis_matches(&p.displayed,&current)||!unique_curve(&current,&p.curve){return Err("Curve or device state changed; review again. Nothing was requested.".into());}
        b.dispatch_curve_run(p.scope,Op::RunCurve{id:p.curve.id})
    }
    pub fn cancel(&mut self,token:CurveRunToken)->bool{
        if self.pending.as_ref().is_some_and(|p|p.token==token){self.pending=None;true}else{false}
    }
    pub fn dismiss(&mut self){self.pending=None;}
}

#[cfg(test)]mod tests{
    use super::*;
    use dewpoint_core::{engine::Engine,fields::{Family,ChamberType},snapshot::{ConnStatus,DeviceInfo},store::Store};
    struct Fake{engine:Engine,snapshot:Arc<Snapshot>,mode:Option<SessionMode>,closed:bool,queued:Option<(CurveRunScope,Op)>,captures:std::cell::Cell<u32>,pending:usize}
    impl ScopedCurveBackend for Fake{
        fn owned_mode(&self)->Option<SessionMode>{self.mode} fn is_closed(&self)->bool{self.closed}fn pending_count(&self)->usize{self.pending}
        fn snapshot(&self)->Arc<Snapshot>{self.snapshot.clone()}
        fn capture_curve_run(&self,s:&Snapshot,c:&Curve)->Result<CurveRunScope,String>{self.captures.set(self.captures.get()+1);self.engine.curve_run_scope(s,c).map_err(|e|e.to_string())}
        fn dispatch_curve_run(&mut self,scope:CurveRunScope,op:Op)->Result<ActionId,String>{self.queued=Some((scope,op));Ok(ActionId(7))}
    }
    fn fixture()->Fake{
        let engine=Engine::spawn(Store::load_in_memory()); // no connect or dispatch
        let mut s=Snapshot::default();s.curves=engine.store_data().all_curves();s.connection.status=ConnStatus::Connected;
        s.connection.device_id=Some("synthetic-test".into());s.device=Some(DeviceInfo{serial:"synthetic".into(),family:Family::Peak,chamber:ChamberType::Xl,..Default::default()});
        s.active_slot=Some(0);s.live.temp_display_epoch=Some(1);s.live.updated_ms=now_ms();s.live.state=OpState::Idle;s.live.temp_f=74.;s.live.heater_raw_f=Some(80.);s.live.heater_raw_status=dewpoint_core::snapshot::HeaterRawStatus::Measured;s.live.battery_pct=82.;
        Fake{engine,snapshot:Arc::new(s),mode:Some(SessionMode::CallerOwnedStore),closed:false,queued:None,captures:std::cell::Cell::new(0),pending:0}
    }
    fn open(m:&mut CurveRunConfirmation,b:&Fake,t:Instant)->CurveRunReview{m.request(b,true,&b.snapshot,&b.snapshot.curves[0],t).unwrap()}
    #[tokio::test] async fn run_denial_identifies_unconfirmed_slot_and_stale_telemetry() {
        let mut b = fixture();
        assert_eq!(snapshot_run_denial(&b.snapshot), None);
        Arc::make_mut(&mut b.snapshot).active_slot = None;
        assert!(snapshot_run_denial(&b.snapshot).unwrap().contains("flash slot"));
        Arc::make_mut(&mut b.snapshot).active_slot = Some(0);
        Arc::make_mut(&mut b.snapshot).live.stale = true;
        assert!(snapshot_run_denial(&b.snapshot).unwrap().contains("telemetry"));
        assert!(b.queued.is_none());
    }
    #[tokio::test]async fn confirm_captures_exactly_once_no_dispatch_before_confirm(){
        let mut b=fixture();let mut m=CurveRunConfirmation::default();let t=Instant::now();let review=open(&mut m,&b,t);
        assert_eq!(b.captures.get(),1);assert!(b.queued.is_none());assert_eq!(m.confirm(&mut b,true,review.token,t).unwrap(),ActionId(7));
        assert_eq!(b.captures.get(),1);assert!(matches!(b.queued.take().unwrap().1,Op::RunCurve{id} if id==review.curve.id));
        assert!(m.confirm(&mut b,true,review.token,t).is_err());assert!(b.queued.is_none()); // never execute queued op
    }
    #[tokio::test]async fn cancel_and_expired_token_never_dispatch(){
        let mut b=fixture();let mut m=CurveRunConfirmation::default();let t=Instant::now();let old=open(&mut m,&b,t);
        assert!(m.cancel(old.token));let new=open(&mut m,&b,t);assert_ne!(old.token,new.token);assert!(!m.cancel(old.token));
        assert!(m.confirm(&mut b,true,old.token,t).is_err());assert!(m.review(t).is_some());
        assert!(m.review(t+REVIEW_MAX).unwrap().expired);assert!(m.confirm(&mut b,true,new.token,t+REVIEW_MAX).is_err());
        assert!(m.review(t).is_none());assert!(b.queued.is_none());assert_eq!(b.captures.get(),2);
    }
    #[tokio::test]async fn navigation_dismiss_invalidates_scope_and_never_dispatches(){
        let mut b=fixture();let mut m=CurveRunConfirmation::default();let t=Instant::now();let review=open(&mut m,&b,t);
        m.dismiss();assert!(m.review(t).is_none());assert!(m.confirm(&mut b,true,review.token,t).is_err());assert!(b.queued.is_none());assert_eq!(b.captures.get(),1);
    }
    #[tokio::test]async fn changed_metadata_identity_or_mode_refuses_without_recapture(){
        for change in 0..4{let mut b=fixture();let mut m=CurveRunConfirmation::default();let t=Instant::now();let review=open(&mut m,&b,t);
            match change{0=>Arc::make_mut(&mut b.snapshot).curves[0].description.push('x'),1=>Arc::make_mut(&mut b.snapshot).live.temp_display_epoch=Some(2),2=>b.mode=Some(SessionMode::SimulatorOnly),_=>b.pending=1};
            assert!(m.confirm(&mut b,true,review.token,t).is_err());assert!(m.review(t).is_none());assert!(b.queued.is_none());assert_eq!(b.captures.get(),1);}
    }
    #[tokio::test]async fn preview_simulator_disconnected_or_no_live_intent_never_capture(){
        let mut b=fixture();let mut m=CurveRunConfirmation::default();let t=Instant::now();let s=b.snapshot.clone();let c=s.curves[0].clone();
        assert!(m.request(&b,false,&s,&c,t).is_err());b.mode=None;assert!(m.request(&b,true,&s,&c,t).is_err());b.mode=Some(SessionMode::SimulatorOnly);
        assert!(m.request(&b,true,&s,&c,t).is_err());b.mode=Some(SessionMode::CallerOwnedStore);Arc::make_mut(&mut b.snapshot).device.as_mut().unwrap().is_demo=true;
        assert!(m.request(&b,true,&s,&c,t).is_err());
        Arc::make_mut(&mut b.snapshot).device.as_mut().unwrap().is_demo=false;
        Arc::make_mut(&mut b.snapshot).carta=Some(dewpoint_core::snapshot::CartaPreviewInfo{name:"read-only".into(),model_hint:None,connected:true,stale:false,sample:None});
        assert!(m.request(&b,true,&s,&c,t).is_err());
        Arc::make_mut(&mut b.snapshot).carta=None;Arc::make_mut(&mut b.snapshot).connection.status=ConnStatus::Disconnected;
        assert!(m.request(&b,true,&s,&c,t).is_err());assert!(b.queued.is_none());assert_eq!(b.captures.get(),0);
    }
}
