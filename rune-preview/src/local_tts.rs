//! Rune's optional local spoken-reply owner. No Microsoft speech synthesizer,
//! microphone, shell invocation, online voice, or automatic model download.
use std::{path::{Path,PathBuf},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}}};
use dewpoint_ai::{pocket_tts,tts};
const SEQ:Ordering=Ordering::SeqCst;
#[cfg(windows)]#[path="tts_pcm_stream.rs"]mod tts_pcm_stream;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]pub enum Provider{Kokoro,Pocket}
impl Provider{
    fn slot(self)->usize{match self{Self::Kokoro=>0,Self::Pocket=>1}}
    pub fn name(self)->&'static str{match self{Self::Kokoro=>"Kokoro",Self::Pocket=>"Pocket TTS"}}
    pub fn voice_names(self)->&'static[&'static str]{match self{Self::Kokoro=>tts::VOICE_NAMES,Self::Pocket=>pocket_tts::VOICE_NAMES}}
    pub fn download_bytes(self)->u64{match self{Self::Kokoro=>tts::DOWNLOAD_BYTES,Self::Pocket=>pocket_tts::DOWNLOAD_BYTES}}
    pub fn supported(self)->bool{match self{Self::Kokoro=>cfg!(all(windows,target_arch="x86_64")),Self::Pocket=>pocket_tts::supported()}}
    pub fn present(self)->bool{self.present_in(&dewpoint_ai::store::ai_dir())}
    fn present_in(self,dir:&Path)->bool{match self{Self::Kokoro=>tts::present_in(dir),Self::Pocket=>pocket_tts::present_in(dir)}}
    fn valid_voice(self,index:u64)->bool{match self{Self::Kokoro=>tts::voice_id(index).is_some(),Self::Pocket=>pocket_tts::voice_id(index).is_some()}}
    fn root(self,dir:&Path)->PathBuf{match self{Self::Kokoro=>tts::root(dir),Self::Pocket=>pocket_tts::root(dir)}}
    fn bundle_path(self,dir:&Path)->PathBuf{match self{Self::Kokoro=>tts::bundle_path(dir),Self::Pocket=>pocket_tts::bundle_path(dir)}}
    fn install(self,dir:&Path,progress:&mut dyn FnMut(u64),cancel:&dyn Fn()->bool)->Result<(),String>{match self{Self::Kokoro=>tts::install_in(dir,progress,cancel),Self::Pocket=>pocket_tts::install_in(dir,progress,cancel)}}
    fn verify(self,dir:&Path,cancel:&dyn Fn()->bool)->Result<Verified,String>{match self{Self::Kokoro=>tts::verify_in(dir,cancel).map(|v|Verified::Kokoro(Arc::new(v))),Self::Pocket=>pocket_tts::verify_in(dir,cancel).map(|v|Verified::Pocket(Arc::new(v)))}}
}
/// Legacy provider remains selected for old installs with no saved provider key.
/// No install or speech fallback occurs here, and previews should select Pocket
/// directly without touching the filesystem.
pub fn provider_from_preference(value:Option<&str>)->Provider{match value{Some("kokoro")=>Provider::Kokoro,Some("pocket")=>Provider::Pocket,None=>if Provider::Kokoro.present()&&!Provider::Pocket.present(){Provider::Kokoro}else{Provider::Pocket},_=>Provider::Pocket}}
#[derive(Clone)]enum Verified{Kokoro(Arc<tts::VerifiedBundle>),Pocket(Arc<pocket_tts::VerifiedBundle>)}
impl Verified{
    fn base(&self)->&Path{match self{Self::Kokoro(v)=>&v.base,Self::Pocket(v)=>&v.base}}
    #[cfg(windows)]fn synthesize(&self,text:&str,voice:u64,out:&Path,cancel:&dyn Fn()->bool)->Result<std::time::Duration,String>{match self{Self::Kokoro(v)=>tts::synthesize_wav(v,text,voice,out,cancel),Self::Pocket(v)=>pocket_tts::synthesize_wav(v,text,voice,out,cancel)}}
}
static INSTALLING:AtomicBool=AtomicBool::new(false);
static INSTALL_PROVIDER:AtomicU64=AtomicU64::new(0);
static INSTALL_CANCEL:AtomicBool=AtomicBool::new(false);
static PROGRESS:AtomicU64=AtomicU64::new(0);
static UPDATE:AtomicBool=AtomicBool::new(false);
static WAKE:Mutex<Option<Arc<dyn Fn()+Send+Sync>>>=Mutex::new(None);
static ERROR:Mutex<[Option<String>;2]>=Mutex::new([None,None]);
static VERIFIED:Mutex<[Option<Verified>;2]>=Mutex::new([None,None]);
static VERIFY_GATE:[Mutex<()>;2]=[Mutex::new(()),Mutex::new(())];
static PREPARING:[AtomicU64;2]=[AtomicU64::new(0),AtomicU64::new(0)];
// One private model worker across all live Pocket replies. Its lifetime is
// scoped to the selected unmuted voice epoch, never an isolated coach request.
struct ResidentSlot{epoch:u64,worker:Option<pocket_tts::Resident>,loaded:bool,fallback:Option<String>}
impl ResidentSlot{const fn empty()->Self{Self{epoch:0,worker:None,loaded:false,fallback:None}}}
static RESIDENT:Mutex<ResidentSlot>=Mutex::new(ResidentSlot::empty());
static RESIDENT_GATE:Mutex<()>=Mutex::new(());
#[derive(Clone,Copy)]struct TtsReceipt{first_pcm:std::time::Duration,all_pcm:std::time::Duration}
static LAST_RECEIPT:Mutex<Option<TtsReceipt>>=Mutex::new(None);
fn resident_reset(){let old={let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());std::mem::replace(&mut*slot,ResidentSlot::empty())};drop(old);}
fn resident_state(epoch:u64)->(bool,Option<String>){let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());if slot.epoch!=epoch||!owns(Provider::Pocket,epoch){return(false,None);}
    if slot.worker.as_mut().is_some_and(|worker|!worker.is_running()){slot.worker=None;slot.loaded=false;slot.fallback=Some("Resident worker stopped unexpectedly.".into());}
    (slot.loaded,slot.fallback.clone())}
fn resident_gate(cancel:&dyn Fn()->bool)->Result<std::sync::MutexGuard<'static,()>,String>{loop{if cancel(){return Err("Local voice operation cancelled.".into());}match RESIDENT_GATE.try_lock(){Ok(g)=>return Ok(g),Err(std::sync::TryLockError::Poisoned(e))=>return Ok(e.into_inner()),Err(std::sync::TryLockError::WouldBlock)=>std::thread::sleep(std::time::Duration::from_millis(15))}}}
// Caller owns RESIDENT_GATE; never hold the slot mutex while loading/inference.
fn take_or_start_resident(bundle:Arc<pocket_tts::VerifiedBundle>,epoch:u64,cancel:&dyn Fn()->bool)->Result<Option<pocket_tts::Resident>,String>{
    if cancel()||!owns(Provider::Pocket,epoch){return Err("Pocket resident cancelled.".into());}
    let (old,worker,fallback)={let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());let old=if slot.epoch!=epoch{let old=std::mem::replace(&mut*slot,ResidentSlot{epoch,..ResidentSlot::empty()});Some(old)}else{None};(old,slot.worker.take(),slot.fallback.is_some())};drop(old);
    if fallback{return Ok(None);}if let Some(mut worker)=worker{if worker.is_running(){return Ok(Some(worker));}mark_resident_failed(epoch,"Resident worker stopped unexpectedly.".into());return Ok(None);}
    let started=pocket_tts::Resident::start(bundle,cancel);
    if cancel()||!owns(Provider::Pocket,epoch){return Err("Pocket resident cancelled.".into());}
    match started{Ok(worker)=>{let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());if slot.epoch!=epoch||!owns(Provider::Pocket,epoch){return Err("Pocket resident cancelled.".into());}slot.loaded=true;drop(slot);changed();Ok(Some(worker))},Err(error)=>{mark_resident_failed(epoch,error);Ok(None)}}
}
fn mark_resident_failed(epoch:u64,error:String){let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());if slot.epoch==epoch&&owns(Provider::Pocket,epoch){slot.loaded=false;slot.fallback=Some(error);}drop(slot);changed();}
fn return_resident(epoch:u64,worker:pocket_tts::Resident){let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());if slot.epoch==epoch&&owns(Provider::Pocket,epoch)&&worker.is_healthy(){slot.loaded=true;slot.worker=Some(worker);}else if slot.epoch==epoch{slot.loaded=false;}drop(slot);changed();}
fn warm_resident(bundle:&Verified,epoch:u64,cancel:&dyn Fn()->bool)->Result<(),String>{if let Verified::Pocket(bundle)=bundle{let _gate=resident_gate(cancel)?;if let Some(worker)=take_or_start_resident(bundle.clone(),epoch,cancel)?{return_resident(epoch,worker);}}Ok(())}
#[cfg(windows)]
fn synthesize_active<C:Fn()->bool+Send+Sync+Copy+'static>(bundle:&Verified,epoch:u64,text:&str,voice:u64,out:&Path,enqueued:std::time::Instant,cancel:C)->Result<Option<std::time::Duration>,String>{
    if let Verified::Pocket(pocket)=bundle{let gate=resident_gate(&cancel)?;if let Some(mut worker)=take_or_start_resident(pocket.clone(),epoch,&cancel)?{
        let mut sink=match tts_pcm_stream::PcmStream::open(cancel){Ok(sink)=>sink,Err(error)=>{return_resident(epoch,worker);return Err(error);}};
        let mut first_pcm=None;
        let result=worker.generate_pcm(text,voice,&cancel,&mut|bytes|{if first_pcm.is_none(){first_pcm=Some(enqueued.elapsed());}sink.push(bytes)});
        let all_pcm=enqueued.elapsed();
        if result.is_err()&&!cancel()&&!worker.is_healthy(){mark_resident_failed(epoch,"Resident synthesis failed; subsequent replies use the same Pocket model on demand.".into());}
        return_resident(epoch,worker);drop(gate);
        // Only a validated final tag/count permits queued audio to drain. Every
        // other path drops the sink, which cancels/resets/joins the PCM owner.
        let _receipt=result?;
        if cancel(){return Err("Pocket speech cancelled.".into());}sink.finish()?;
        if cancel(){return Err("Pocket speech cancelled.".into());}
        if let Some(first_pcm)=first_pcm{let mut receipt=LAST_RECEIPT.lock().unwrap_or_else(|e|e.into_inner());if !cancel(){*receipt=Some(TtsReceipt{first_pcm,all_pcm});}}
        changed();return Ok(None);
    }}
    // Explicit same-provider on-demand fallback only when the resident helper is
    // missing, rejected or failed. No replay after any streamed prefix.
    bundle.synthesize(text,voice,out,&cancel).map(Some)
}
#[derive(Default)]struct Lifecycle{provider:Option<Provider>,epoch:u64}
impl Lifecycle{
    fn change(&mut self,provider:Provider,active:bool)->Option<u64>{let wanted=active.then_some(provider);if self.provider==wanted{return None;}
        self.provider=wanted;self.epoch=self.epoch.wrapping_add(1).max(1);Some(self.epoch)}
    fn owns(&self,provider:Provider,epoch:u64)->bool{self.provider==Some(provider)&&self.epoch==epoch}
}
static LIFECYCLE:Mutex<Lifecycle>=Mutex::new(Lifecycle{provider:None,epoch:0});
fn current_epoch(provider:Provider)->Option<u64>{let state=LIFECYCLE.lock().unwrap_or_else(|e|e.into_inner());(state.provider==Some(provider)).then_some(state.epoch)}
fn owns(provider:Provider,epoch:u64)->bool{LIFECYCLE.lock().unwrap_or_else(|e|e.into_inner()).owns(provider,epoch)}
#[derive(Clone,Copy)]enum ReplyScope{Active(u64),Isolated(u64)}
impl ReplyScope{fn valid(self,provider:Provider)->bool{let state=LIFECYCLE.lock().unwrap_or_else(|e|e.into_inner());match self{Self::Active(epoch)=>state.owns(provider,epoch),Self::Isolated(epoch)=>state.provider.is_none()&&state.epoch==epoch}}}

fn ensure_verified(provider:Provider,dir:&Path,cancel:&dyn Fn()->bool)->Result<Verified,String>{
    // Share the expensive first hash pass; never wait indefinitely on a muted request.
    let _gate=loop{if cancel(){return Err("Local voice operation cancelled.".into());}match VERIFY_GATE[provider.slot()].try_lock(){Ok(lock)=>break lock,Err(std::sync::TryLockError::Poisoned(e))=>break e.into_inner(),Err(std::sync::TryLockError::WouldBlock)=>std::thread::sleep(std::time::Duration::from_millis(20))}};
    if cancel(){return Err("Local voice operation cancelled.".into());}
    let cached={let mut all=VERIFIED.lock().unwrap_or_else(|e|e.into_inner());let entry=&mut all[provider.slot()];if entry.as_ref().is_some_and(|v|v.base()==provider.bundle_path(dir)){entry.clone()}else{*entry=None;None}};
    if let Some(v)=cached{return Ok(v);}
    let bundle=provider.verify(dir,cancel)?;
    if cancel(){return Err("Local voice operation cancelled.".into());}
    {let mut all=VERIFIED.lock().unwrap_or_else(|e|e.into_inner());if cancel(){return Err("Local voice operation cancelled.".into());}all[provider.slot()]=Some(bundle.clone());}
    changed();Ok(bundle)
}
/// Call only in the real live UI after reading saved spoken-output / microphone
/// preference. Unmute loads the selected installed Pocket model in a private
/// worker; mute/disable/switch invalidates the epoch and destroys it.
pub fn maintain_for(provider:Provider,active:bool){
    let (epoch,transition)={let mut state=LIFECYCLE.lock().unwrap_or_else(|e|e.into_inner());match state.change(provider,active){Some(epoch)=>(epoch,true),None=>(state.epoch,false)}};
    if transition{interrupt();resident_reset();{let mut all=VERIFIED.lock().unwrap_or_else(|e|e.into_inner());*all=[None,None];}changed();}
    if !active||!provider.supported()||!provider.present()||INSTALLING.load(SEQ){return;}
    if !transition{if provider!=Provider::Pocket{return;}let (loaded,fallback)=resident_state(epoch);if loaded||fallback.is_some(){return;}}
    schedule_prepare(provider,epoch);
}
fn schedule_prepare(provider:Provider,epoch:u64){
    if PREPARING[provider.slot()].compare_exchange(0,epoch,SEQ,SEQ).is_err(){return;}changed();
    let spawn=std::thread::Builder::new().name("dewpoint-local-voice-prepare".into()).spawn(move||{
        let cancelled=||!owns(provider,epoch)||INSTALLING.load(SEQ);let dir=dewpoint_ai::store::ai_dir();
        let result=ensure_verified(provider,&dir,&cancelled).and_then(|bundle|warm_resident(&bundle,epoch,&cancelled));
        let _=PREPARING[provider.slot()].compare_exchange(epoch,0,SEQ,SEQ);
        if !cancelled(){match result{Ok(_)=>set_error(provider,None),Err(error)=>{if provider==Provider::Pocket{let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());if owns(provider,epoch)&&slot.epoch!=epoch{*slot=ResidentSlot{epoch,..ResidentSlot::empty()};}if slot.epoch==epoch&&owns(provider,epoch){slot.fallback=Some(error.clone());}}set_error(provider,Some(error));}}}else{changed();}
    });
    if spawn.is_err(){let _=PREPARING[provider.slot()].compare_exchange(epoch,0,SEQ,SEQ);if owns(provider,epoch){if provider==Provider::Pocket{let mut slot=RESIDENT.lock().unwrap_or_else(|e|e.into_inner());if owns(provider,epoch){*slot=ResidentSlot{epoch,fallback:Some("Could not start the local voice preparation worker.".into()),..ResidentSlot::empty()};}}set_error(provider,Some("Could not prepare offline voice files.".into()));}}
}


pub fn install_wake(wake:Arc<dyn Fn()+Send+Sync>){*WAKE.lock().unwrap_or_else(|e|e.into_inner())=Some(wake);}
fn changed(){UPDATE.store(true,SEQ);let wake=WAKE.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(wake)=wake{wake();}}
pub fn take_update()->bool{UPDATE.swap(false,SEQ)}
fn set_error(provider:Provider,error:Option<String>){ERROR.lock().unwrap_or_else(|e|e.into_inner())[provider.slot()]=error;changed();}
#[derive(Clone,Debug)]pub struct Status{pub text:String,pub installing:bool,pub present:bool,pub verified:bool}
pub fn status_for(provider:Provider)->Status{
    let installing=INSTALLING.load(SEQ);let dir=dewpoint_ai::store::ai_dir();let present=provider.present_in(&dir);
    let verified=present&&VERIFIED.lock().unwrap_or_else(|e|e.into_inner())[provider.slot()].as_ref().is_some_and(|v|v.base()==provider.bundle_path(&dir));
    let error=ERROR.lock().unwrap_or_else(|e|e.into_inner())[provider.slot()].clone();
    let (loaded,fallback)=if provider==Provider::Pocket{current_epoch(provider).map(resident_state).unwrap_or((false,None))}else{(false,None)};
    let text=if !provider.supported(){format!("{} is unavailable on this CPU/platform. Captions only.",provider.name())}
    else if installing{let active=if INSTALL_PROVIDER.load(SEQ)==0{Provider::Kokoro}else{Provider::Pocket};format!("Installing {}: {}% (verification and placement may continue).",active.name(),PROGRESS.load(SEQ).saturating_mul(100)/active.download_bytes())}
    else if current_epoch(provider).is_some_and(|epoch|PREPARING[provider.slot()].load(SEQ)==epoch){if provider==Provider::Pocket{"Preparing the local Pocket model for fast replies.".into()}else{format!("Verifying installed {} files for the first reply. Model loads on demand.",provider.name())}}
    else if let Some(error)=error{format!("{error} Captions stay available; no alternate voice is used.")}
    else if loaded&&verified{"Pocket TTS model is loaded in the private CPU worker. It unloads automatically when voice is muted or disabled.".into()}
    else if let Some(reason)=fallback{format!("{reason} Pocket TTS uses the same model on demand; no resident model is loaded.")}
    else if verified{format!("{} local voice verified. CPU-only speech is available.",provider.name())}
    else if present{format!("{} files present; verified before first spoken reply.",provider.name())}
    else{format!("{} not installed. Captions only until you explicitly install this optional voice.",provider.name())};
    let text=if provider==Provider::Pocket{let receipt=*LAST_RECEIPT.lock().unwrap_or_else(|e|e.into_inner());if let Some(receipt)=receipt{format!("{text} Last completed resident reply: first PCM {} ms, all PCM {} ms from TTS enqueue (includes playback backpressure; excludes speech recognition, device response and audible playback latency).",receipt.first_pcm.as_millis(),receipt.all_pcm.as_millis())}else{text}}else{text};
    Status{text,installing,present,verified}
}
pub fn cancel_install(){INSTALL_CANCEL.store(true,SEQ);}
/// Global install guard, provider-specific verification and explicit installation.
pub fn request_install_for(provider:Provider)->Result<(),String>{
    if !provider.supported(){return Err(format!("{} is unavailable on this CPU/platform.",provider.name()));}
    if INSTALLING.compare_exchange(false,true,SEQ,SEQ).is_err(){return Err("Local voice setup is already running.".into());}
    if speaking(){INSTALLING.store(false,SEQ);return Err("Wait for the current spoken reply to finish before repairing the voice.".into());}
    INSTALL_PROVIDER.store(provider.slot()as u64,SEQ);INSTALL_CANCEL.store(false,SEQ);PROGRESS.store(0,SEQ);
    // Explicit repair must release previous verified handles for this provider.
    if provider==Provider::Pocket{resident_reset();}VERIFIED.lock().unwrap_or_else(|e|e.into_inner())[provider.slot()]=None;set_error(provider,None);
    let result=std::thread::Builder::new().name("dewpoint-local-voice-install".into()).spawn(move||{
        let dir=dewpoint_ai::store::ai_dir();let cancel=||INSTALL_CANCEL.load(SEQ);
        let resident_lock=if provider==Provider::Pocket{Some(RESIDENT_GATE.lock().unwrap_or_else(|e|e.into_inner()))}else{None};
        let verify_lock=VERIFY_GATE[provider.slot()].lock().unwrap_or_else(|e|e.into_inner());
        let result=provider.install(&dir,&mut|n|{let old=PROGRESS.swap(n,SEQ);if old/1_000_000!=n/1_000_000{changed();}},&cancel)
            .and_then(|()|provider.verify(&dir,&cancel).map(|bundle|{let mut all=VERIFIED.lock().unwrap_or_else(|e|e.into_inner());if current_epoch(provider).is_some(){all[provider.slot()]=Some(bundle);}}));
        drop(verify_lock);drop(resident_lock);INSTALLING.store(false,SEQ);match result{Ok(())=>{set_error(provider,None);if let Some(epoch)=current_epoch(provider){schedule_prepare(provider,epoch);}},Err(e)=>set_error(provider,Some(e))}
    });
    if result.is_err(){INSTALLING.store(false,SEQ);let e="Could not start local voice setup.".to_owned();set_error(provider,Some(e.clone()));return Err(e);}
    changed();Ok(())
}

#[cfg(windows)]
mod output{
    use super::*;use std::time::{Duration,Instant};
    #[link(name="winmm")]
    unsafe extern "system"{fn PlaySoundW(name:*const u16,module:*mut core::ffi::c_void,flags:u32)->i32;}
    const SND_ASYNC:u32=1;const SND_NODEFAULT:u32=2;const SND_FILENAME:u32=0x0002_0000;
    static GENERATION:AtomicU64=AtomicU64::new(0);
    static NONCE:AtomicU64=AtomicU64::new(0);
    struct Request{generation:u64,scope:ReplyScope,provider:Provider,text:String,voice:u64,enqueued:Instant}
    struct Queue{running:bool,pending:Option<Request>}
    static QUEUE:Mutex<Queue>=Mutex::new(Queue{running:false,pending:None});
    pub fn speaking()->bool{QUEUE.lock().unwrap_or_else(|e|e.into_inner()).running}
    pub fn interrupt(){GENERATION.fetch_add(1,SEQ);QUEUE.lock().unwrap_or_else(|e|e.into_inner()).pending=None;}
    struct Scratch(PathBuf);
    impl Scratch{fn new(root:&Path)->Result<Self,String>{let p=root.join(format!("reply-{}-{}",std::process::id(),NONCE.fetch_add(1,SEQ)));std::fs::create_dir(&p).map_err(|_|"Cannot stage local spoken reply.")?;Ok(Self(p))}}
    impl Drop for Scratch{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    fn play(path:&Path,duration:Duration,cancel:&dyn Fn()->bool)->Result<(),String>{
        use std::os::windows::ffi::OsStrExt;
        if cancel(){return Ok(());}let wide:Vec<_>=path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a NUL-terminated absolute path is alive for the call; this is
        // Windows PCM playback, not its speech synthesizer. NODEFAULT forbids beeps.
        if unsafe{PlaySoundW(wide.as_ptr(),std::ptr::null_mut(),SND_ASYNC|SND_NODEFAULT|SND_FILENAME)}==0{return Err("Could not play the local voice audio.".into());}
        let end=Instant::now()+duration+Duration::from_millis(80);
        while Instant::now()<end{if cancel(){// SAFETY: null sound stops only this process's PlaySound playback.
            unsafe{PlaySoundW(std::ptr::null(),std::ptr::null_mut(),0);}return Ok(());}std::thread::sleep(Duration::from_millis(20));}Ok(())
    }
    fn run(request:Request)->Result<(),String>{
        let provider=request.provider;let generation=request.generation;let scope=request.scope;let cancel=move||GENERATION.load(SEQ)!=generation||!scope.valid(provider);
        if cancel(){return Ok(());}let dir=dewpoint_ai::store::ai_dir();
        let bundle=match request.scope{ReplyScope::Active(_)=>ensure_verified(provider,&dir,&cancel)?,ReplyScope::Isolated(_)=>provider.verify(&dir,&cancel)?};
        if cancel(){return Ok(());}let scratch=Scratch::new(&provider.root(&dir))?;let path=scratch.0.join("reply.wav");
        let duration=match request.scope{ReplyScope::Active(epoch)=>synthesize_active(&bundle,epoch,&request.text,request.voice,&path,request.enqueued,cancel)?,ReplyScope::Isolated(_)=>Some(bundle.synthesize(&request.text,request.voice,&path,&cancel)?)};
        if cancel(){return Ok(());}if let Some(duration)=duration{play(&path,duration,&cancel)}else{Ok(())}
    }
    fn worker(){loop{
        let request={let mut queue=QUEUE.lock().unwrap_or_else(|e|e.into_inner());match queue.pending.take(){Some(r)=>r,None=>{queue.running=false;drop(queue);changed();return;}}};
        let generation=request.generation;let scope=request.scope;let provider=request.provider;if let Err(error)=run(request){if GENERATION.load(SEQ)==generation&&scope.valid(provider){set_error(provider,Some(error));}}else if GENERATION.load(SEQ)==generation&&scope.valid(provider){set_error(provider,None);}
    }}
    pub fn speak_for(provider:Provider,text:String,voice:u64){let Some(epoch)=current_epoch(provider)else{return};submit(provider,text,voice,ReplyScope::Active(epoch));}
    /// Explicit caller-side gate for a coach reply when microphone is confirmed Off.
    /// It never activates/prewarms the voice lifecycle and keeps no model resident.
    pub fn speak_once_for(provider:Provider,text:String,voice:u64){let scope={let state=LIFECYCLE.lock().unwrap_or_else(|e|e.into_inner());if state.provider.is_some(){return;}ReplyScope::Isolated(state.epoch)};submit(provider,text,voice,scope);}
    fn submit(provider:Provider,text:String,voice:u64,scope:ReplyScope){
        if !provider.supported()||!provider.valid_voice(voice)||!provider.present(){return;}
        let mut queue=QUEUE.lock().unwrap_or_else(|e|e.into_inner());if INSTALLING.load(SEQ)||!scope.valid(provider){return;}
        let generation=GENERATION.fetch_add(1,SEQ).wrapping_add(1);queue.pending=Some(Request{generation,scope,provider,text,voice,enqueued:Instant::now()});if queue.running{return;}queue.running=true;drop(queue);
        // One worker and one latest-wins pending request across providers. An
        // explicit provider switch should call interrupt before submitting again.
        if std::thread::Builder::new().name("dewpoint-local-voice-reply".into()).spawn(worker).is_err(){let mut q=QUEUE.lock().unwrap_or_else(|e|e.into_inner());q.running=false;q.pending=None;drop(q);set_error(provider,Some("Could not start local voice output.".into()));}
        changed();
    }
}
#[cfg(windows)]pub use output::{interrupt,speak_for,speak_once_for,speaking};
#[cfg(not(windows))]pub fn speaking()->bool{false}
#[cfg(not(windows))]pub fn interrupt(){}
#[cfg(not(windows))]pub fn speak_for(_:Provider,_:String,_:u64){}
#[cfg(not(windows))]pub fn speak_once_for(_:Provider,_:String,_:u64){}

#[cfg(test)]mod tests{use super::*;
    #[test]fn lifecycle_switch_mute_and_reload_do_not_reuse_prior_epochs(){let mut state=Lifecycle::default();let a=state.change(Provider::Pocket,true).unwrap();assert!(state.owns(Provider::Pocket,a));assert_eq!(state.change(Provider::Pocket,true),None);assert!(state.change(Provider::Pocket,false).is_some());assert!(!state.owns(Provider::Pocket,a));let b=state.change(Provider::Pocket,true).unwrap();assert_ne!(a,b);assert!(!state.owns(Provider::Pocket,a));let c=state.change(Provider::Kokoro,true).unwrap();assert!(!state.owns(Provider::Pocket,b));assert!(state.owns(Provider::Kokoro,c));}
    #[cfg(windows)]
    #[test]
    #[ignore="requires exact pinned helper and explicit staged DEWPOINT_AI_DIR; never plays audio or opens a microphone"]
    fn actual_resident_lifecycle_load_mute_and_reload(){
        let fixture=PathBuf::from(std::env::var_os("DEWPOINT_POCKET_TEST_DIR").expect("explicit staged model root"));assert_eq!(dewpoint_ai::store::ai_dir(),fixture,"test must never use installed app data");
        struct Cleanup;impl Drop for Cleanup{fn drop(&mut self){maintain_for(Provider::Pocket,false);}}let _cleanup=Cleanup;
        fn wait_loaded(epoch:u64){let start=std::time::Instant::now();loop{let state=resident_state(epoch);assert!(state.1.is_none(),"resident startup failed: {:?}",state.1);if state.0{return;}assert!(start.elapsed()<std::time::Duration::from_secs(15),"resident load timeout");std::thread::sleep(std::time::Duration::from_millis(20));}}
        maintain_for(Provider::Pocket,true);let a=current_epoch(Provider::Pocket).unwrap();wait_loaded(a);
        maintain_for(Provider::Pocket,true);assert_eq!(current_epoch(Provider::Pocket),Some(a));assert!(resident_state(a).0);
        let at=std::time::Instant::now();maintain_for(Provider::Pocket,false);assert_eq!(current_epoch(Provider::Pocket),None);assert!(!resident_state(a).0);assert!(RESIDENT.lock().unwrap().worker.is_none());assert!(VERIFIED.lock().unwrap()[Provider::Pocket.slot()].is_none());println!("resident mute unload {:?}",at.elapsed());
        maintain_for(Provider::Pocket,true);let b=current_epoch(Provider::Pocket).unwrap();assert_ne!(a,b);wait_loaded(b);assert!(!resident_state(a).0);maintain_for(Provider::Pocket,false);assert!(RESIDENT.lock().unwrap().worker.is_none());
    }
    #[test]fn empty_resident_slot_has_no_loaded_claim(){let slot=ResidentSlot::empty();assert_eq!(slot.epoch,0);assert!(!slot.loaded&&slot.worker.is_none()&&slot.fallback.is_none());}
    #[test]fn explicit_choices_keep_provider_and_speaker_separate(){assert_eq!(provider_from_preference(Some("kokoro")),Provider::Kokoro);assert_eq!(provider_from_preference(Some("pocket")),Provider::Pocket);assert_eq!(provider_from_preference(Some("invalid")),Provider::Pocket);assert!(Provider::Pocket.valid_voice(0));assert!(!Provider::Pocket.valid_voice(1));assert!(Provider::Kokoro.valid_voice(1));assert_ne!(Provider::Pocket.root(Path::new("fixture")),Provider::Kokoro.root(Path::new("fixture")));}
}
