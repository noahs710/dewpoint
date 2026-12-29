//! Rune's optional local spoken-reply owner. No Microsoft speech synthesizer,
//! microphone, shell invocation, online voice, or automatic model download.
use std::sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}};
use dewpoint_ai::tts;
const SEQ:Ordering=Ordering::SeqCst;
static INSTALLING:AtomicBool=AtomicBool::new(false);
static INSTALL_CANCEL:AtomicBool=AtomicBool::new(false);
static PROGRESS:AtomicU64=AtomicU64::new(0);
static UPDATE:AtomicBool=AtomicBool::new(false);
static WAKE:Mutex<Option<Arc<dyn Fn()+Send+Sync>>>=Mutex::new(None);
static ERROR:Mutex<Option<String>>=Mutex::new(None);
static VERIFIED:Mutex<Option<tts::VerifiedBundle>>=Mutex::new(None);
static VERIFIED_READY:AtomicBool=AtomicBool::new(false);

pub fn install_wake(wake:Arc<dyn Fn()+Send+Sync>){*WAKE.lock().unwrap_or_else(|e|e.into_inner())=Some(wake);}
fn changed(){UPDATE.store(true,SEQ);let wake=WAKE.lock().unwrap_or_else(|e|e.into_inner()).clone();if let Some(wake)=wake{wake();}}
pub fn take_update()->bool{UPDATE.swap(false,SEQ)}
fn set_error(error:Option<String>){*ERROR.lock().unwrap_or_else(|e|e.into_inner())=error;changed();}
#[derive(Clone,Debug)]pub struct Status{pub text:String,pub installing:bool,pub present:bool,pub verified:bool}
pub fn status()->Status{
    let installing=INSTALLING.load(SEQ);let present=tts::present_in(&dewpoint_ai::store::ai_dir());let verified=present&&VERIFIED_READY.load(SEQ);
    let error=ERROR.lock().unwrap_or_else(|e|e.into_inner()).clone();
    let text=if !cfg!(all(windows,target_arch="x86_64")){"Local Kokoro voice unavailable on this platform. Captions only.".into()}
    else if installing{format!("Installing local voice: {}% (verification and placement may continue).",PROGRESS.load(SEQ).saturating_mul(100)/tts::DOWNLOAD_BYTES)}
    else if let Some(error)=error{format!("{error} Captions stay available; no alternate voice is used.")}
    else if verified{"Kokoro local voice verified. CPU-only speech is available.".into()}
    else if present{"Kokoro files present; verified before first spoken reply.".into()}
    else{"Kokoro not installed. Captions only until you install the optional local voice.".into()};
    Status{text,installing,present,verified}
}
pub fn cancel_install(){INSTALL_CANCEL.store(true,SEQ);}
/// Explicit settings action. No automatic install or start on app launch.
pub fn request_install()->Result<(),String>{
    if !cfg!(all(windows,target_arch="x86_64")){return Err("Kokoro is available on Windows x64 only.".into());}
    if speaking(){return Err("Wait for the current spoken reply to finish before repairing the voice.".into());}
    if INSTALLING.compare_exchange(false,true,SEQ,SEQ).is_err(){return Err("Local voice setup is already running.".into());}
    INSTALL_CANCEL.store(false,SEQ);PROGRESS.store(0,SEQ);set_error(None);
    let result=std::thread::Builder::new().name("dewpoint-kokoro-install".into()).spawn(||{
        let dir=dewpoint_ai::store::ai_dir();
        let cancel=||INSTALL_CANCEL.load(SEQ);
        let result=tts::install_in(&dir,&mut |n|{let old=PROGRESS.swap(n,SEQ);if old/1_000_000!=n/1_000_000{changed();}},&cancel)
            .and_then(|()|tts::verify_in(&dir,&cancel).map(|bundle|{*VERIFIED.lock().unwrap_or_else(|e|e.into_inner())=Some(bundle);VERIFIED_READY.store(true,SEQ);}));
        INSTALLING.store(false,SEQ);
        match result{Ok(())=>set_error(None),Err(e)=>set_error(Some(e))}
    });
    if result.is_err(){INSTALLING.store(false,SEQ);set_error(Some("Could not start local voice setup.".into()));return Err("Could not start local voice setup.".into());}
    changed();Ok(())
}

#[cfg(windows)]
mod output{
    use super::*;
    use std::{path::{Path,PathBuf}, time::{Duration,Instant}};
    #[link(name="winmm")]
    unsafe extern "system"{fn PlaySoundW(name:*const u16,module:*mut core::ffi::c_void,flags:u32)->i32;}
    const SND_ASYNC:u32=1;const SND_NODEFAULT:u32=2;const SND_FILENAME:u32=0x0002_0000;
    static GENERATION:AtomicU64=AtomicU64::new(0);
    static NONCE:AtomicU64=AtomicU64::new(0);
    struct Request{generation:u64,text:String,voice:u64}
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
        let cancel=||GENERATION.load(SEQ)!=request.generation;
        if cancel(){return Ok(());}let dir=dewpoint_ai::store::ai_dir();
        let mut verified=VERIFIED.lock().unwrap_or_else(|e|e.into_inner());
        if verified.as_ref().is_none_or(|v|v.base!=tts::bundle_path(&dir)){
            *verified=None;VERIFIED_READY.store(false,SEQ);
            *verified=Some(tts::verify_in(&dir,&cancel)?);VERIFIED_READY.store(true,SEQ);changed();
        }
        if cancel(){return Ok(());}
        let scratch=Scratch::new(&tts::root(&dir))?;let path=scratch.0.join("reply.wav");
        let duration=tts::synthesize_wav(verified.as_ref().expect("verified bundle"),&request.text,request.voice,&path,&cancel)?;
        if cancel(){return Ok(());}play(&path,duration,&cancel)
    }
    fn worker(){loop{
        let request={let mut queue=QUEUE.lock().unwrap_or_else(|e|e.into_inner());match queue.pending.take(){Some(r)=>r,None=>{queue.running=false;drop(queue);changed();return;}}};
        let generation=request.generation;if let Err(error)=run(request){if GENERATION.load(SEQ)==generation{set_error(Some(error));}}else if GENERATION.load(SEQ)==generation{set_error(None);}
    }}
    pub fn speak(text:String,voice:u64){
        if INSTALLING.load(SEQ)||!tts::present_in(&dewpoint_ai::store::ai_dir())||tts::voice_id(voice).is_none(){return;}
        let generation=GENERATION.fetch_add(1,SEQ).wrapping_add(1);let mut queue=QUEUE.lock().unwrap_or_else(|e|e.into_inner());
        queue.pending=Some(Request{generation,text,voice});if queue.running{return;}queue.running=true;drop(queue);
        // One worker and one latest-wins pending request: no unbounded speech queue.
        if std::thread::Builder::new().name("dewpoint-kokoro-reply".into()).spawn(worker).is_err(){let mut q=QUEUE.lock().unwrap_or_else(|e|e.into_inner());q.running=false;q.pending=None;drop(q);set_error(Some("Could not start local voice output.".into()));}
        changed();
    }
}
#[cfg(windows)]pub use output::{interrupt,speak,speaking};
#[cfg(not(windows))]pub fn speaking()->bool{false}
#[cfg(not(windows))]pub fn interrupt(){}
