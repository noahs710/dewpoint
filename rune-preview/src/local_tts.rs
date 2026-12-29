//! Rune's optional local spoken-reply owner. No Microsoft speech synthesizer,
//! microphone, shell invocation, online voice, or automatic model download.
use std::{path::{Path,PathBuf},sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}}};
use dewpoint_ai::{pocket_tts,tts};
const SEQ:Ordering=Ordering::SeqCst;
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
/// preference. This version pre-verifies installed files, not model inference.
/// One-shot backends own no resident model between requests. Mute/disable/switch
/// invalidates the epoch and cancels pending/current speech, even during warmup.
pub fn maintain_for(provider:Provider,active:bool){
    let epoch={let mut state=LIFECYCLE.lock().unwrap_or_else(|e|e.into_inner());let Some(epoch)=state.change(provider,active)else{return};epoch};
    interrupt();{let mut all=VERIFIED.lock().unwrap_or_else(|e|e.into_inner());*all=[None,None];}changed();
    if !active||!provider.supported()||!provider.present()||INSTALLING.load(SEQ){return;}
    PREPARING[provider.slot()].store(epoch,SEQ);changed();
    let spawn=std::thread::Builder::new().name("dewpoint-local-voice-prepare".into()).spawn(move||{
        let cancelled=||!owns(provider,epoch)||INSTALLING.load(SEQ);let dir=dewpoint_ai::store::ai_dir();
        let result=ensure_verified(provider,&dir,&cancelled);
        let _=PREPARING[provider.slot()].compare_exchange(epoch,0,SEQ,SEQ);
        if !cancelled(){match result{Ok(_)=>set_error(provider,None),Err(error)=>set_error(provider,Some(error))}}else{changed();}
    });
    if spawn.is_err(){let _=PREPARING[provider.slot()].compare_exchange(epoch,0,SEQ,SEQ);if owns(provider,epoch){set_error(provider,Some("Could not prepare offline voice files.".into()));}}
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
    let text=if !provider.supported(){format!("{} is unavailable on this CPU/platform. Captions only.",provider.name())}
    else if installing{let active=if INSTALL_PROVIDER.load(SEQ)==0{Provider::Kokoro}else{Provider::Pocket};format!("Installing {}: {}% (verification and placement may continue).",active.name(),PROGRESS.load(SEQ).saturating_mul(100)/active.download_bytes())}
    else if current_epoch(provider).is_some_and(|epoch|PREPARING[provider.slot()].load(SEQ)==epoch){format!("Verifying installed {} files for the first reply. Model loads on demand.",provider.name())}
    else if let Some(error)=error{format!("{error} Captions stay available; no alternate voice is used.")}
    else if verified{format!("{} local voice verified. CPU-only speech is available.",provider.name())}
    else if present{format!("{} files present; verified before first spoken reply.",provider.name())}
    else{format!("{} not installed. Captions only until you explicitly install this optional voice.",provider.name())};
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
    VERIFIED.lock().unwrap_or_else(|e|e.into_inner())[provider.slot()]=None;set_error(provider,None);
    let result=std::thread::Builder::new().name("dewpoint-local-voice-install".into()).spawn(move||{
        let dir=dewpoint_ai::store::ai_dir();let cancel=||INSTALL_CANCEL.load(SEQ);
        let _gate=VERIFY_GATE[provider.slot()].lock().unwrap_or_else(|e|e.into_inner());
        let result=provider.install(&dir,&mut|n|{let old=PROGRESS.swap(n,SEQ);if old/1_000_000!=n/1_000_000{changed();}},&cancel)
            .and_then(|()|provider.verify(&dir,&cancel).map(|bundle|{let mut all=VERIFIED.lock().unwrap_or_else(|e|e.into_inner());if current_epoch(provider).is_some(){all[provider.slot()]=Some(bundle);}}));
        INSTALLING.store(false,SEQ);match result{Ok(())=>set_error(provider,None),Err(e)=>set_error(provider,Some(e))}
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
    struct Request{generation:u64,scope:ReplyScope,provider:Provider,text:String,voice:u64}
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
        let provider=request.provider;let cancel=||GENERATION.load(SEQ)!=request.generation||!request.scope.valid(provider);
        if cancel(){return Ok(());}let dir=dewpoint_ai::store::ai_dir();
        let bundle=match request.scope{ReplyScope::Active(_)=>ensure_verified(provider,&dir,&cancel)?,ReplyScope::Isolated(_)=>provider.verify(&dir,&cancel)?};
        if cancel(){return Ok(());}let scratch=Scratch::new(&provider.root(&dir))?;let path=scratch.0.join("reply.wav");
        let duration=bundle.synthesize(&request.text,request.voice,&path,&cancel)?;
        if cancel(){return Ok(());}play(&path,duration,&cancel)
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
        let generation=GENERATION.fetch_add(1,SEQ).wrapping_add(1);queue.pending=Some(Request{generation,scope,provider,text,voice});if queue.running{return;}queue.running=true;drop(queue);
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
    #[test]fn explicit_choices_keep_provider_and_speaker_separate(){assert_eq!(provider_from_preference(Some("kokoro")),Provider::Kokoro);assert_eq!(provider_from_preference(Some("pocket")),Provider::Pocket);assert_eq!(provider_from_preference(Some("invalid")),Provider::Pocket);assert!(Provider::Pocket.valid_voice(0));assert!(!Provider::Pocket.valid_voice(1));assert!(Provider::Kokoro.valid_voice(1));assert_ne!(Provider::Pocket.root(Path::new("fixture")),Provider::Kokoro.root(Path::new("fixture")));}
}
