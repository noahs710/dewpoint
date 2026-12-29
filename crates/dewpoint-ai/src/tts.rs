//! Optional, explicitly installed, offline Kokoro-82M v1.0 INT8 speech output.
//! The only network route is `install_in`; synthesis uses pinned CPU-only CLI
//! and model files. Never captures audio, dispatches commands or uses Windows TTS.
use rune_update::model::Checksum;
use rune_update::transport::{copy_verified, HttpRequest, Transport, UreqTransport};
use std::{collections::BTreeSet, fs::{self,File}, io::{self,Read}, path::{Path,PathBuf,Component}, process::Command, sync::atomic::{AtomicU64,Ordering}, time::Duration};

pub const DOWNLOAD_BYTES:u64=149_844_968;
pub const VOICE_NAMES:&[&str]=&["Heart (US)","Nova (US)","Adam (US)","Daniel (UK)","Fable (UK)"];
// Kokoro speaker embeddings do not select the phonemizer locale. Its runtime
// passes --kokoro-lang directly to eSpeak, so use the speaker's dialect explicitly.
const VOICES:[(u8,&str);5]=[(3,"en-us"),(7,"en-us"),(11,"en-us"),(24,"en-gb"),(25,"en-gb")];
const MAX_TEXT:usize=180;
const MAX_WAV:usize=30*24000*2+4096;
const MANIFEST:&str=include_str!("tts_manifest.tsv");
const RUNTIME:Artifact=Artifact{kind:"runtime",url:"https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.12.23/sherpa-onnx-v1.12.23-win-x64-shared-MD-Release.tar.bz2",size:17_473_475,sha:"caefc298f42fc2c5c3ff4e41082ca18dcd10ed06a758ddf53bfa3253aebcd461"};
const MODEL:Artifact=Artifact{kind:"model",url:"https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-int8-multi-lang-v1_0.tar.bz2",size:132_371_493,sha:"986f8279096a8feeba7debbb229c9d878cb52caed46ad53279b2a0557bf121d7"};
struct Artifact{kind:&'static str,url:&'static str,size:u64,sha:&'static str}
struct Pin{kind:&'static str,archive:&'static str,dest:&'static str,size:u64,sha:&'static str}
fn pins()->Result<Vec<Pin>,String>{
    let mut seen=BTreeSet::new(); let mut out=Vec::new();
    for row in MANIFEST.lines(){
        let v:Vec<_>=row.split('\t').collect();
        if v.len()!=5||!matches!(v[0],"runtime"|"model")||!safe_path(v[1])||!safe_path(v[2])||!seen.insert(v[2])||v[4].len()!=64||!v[4].bytes().all(|b|b.is_ascii_hexdigit()) {return Err("Invalid local voice file manifest.".into());}
        out.push(Pin{kind:v[0],archive:v[1],dest:v[2],size:v[3].parse::<u64>().map_err(|_|"Invalid local voice file size.")?,sha:v[4]});
    }
    if out.len()!=365{return Err("Incomplete local voice file manifest.".into());} Ok(out)
}
fn safe_path(path:&str)->bool{!path.is_empty()&&!path.contains(['\\',':'])&&path.split('/').all(|v|!v.is_empty()&&v!="."&&v!="..")&&Path::new(path).components().all(|v|matches!(v,Component::Normal(_)))}
pub fn root(dir:&Path)->PathBuf{dir.join("tts-kokoro-v1")}
pub fn bundle_path(dir:&Path)->PathBuf{root(dir).join("bundle")}
pub fn present_in(dir:&Path)->bool{bundle_path(dir).join("bin/sherpa-onnx-offline-tts.exe").is_file()&&bundle_path(dir).join("model/model.int8.onnx").is_file()}
fn plain(path:&Path)->Result<fs::Metadata,String>{
    let m=fs::symlink_metadata(path).map_err(|_|"Local voice file is missing; install or repair Kokoro.")?;
    #[cfg(windows)]{use std::os::windows::fs::MetadataExt;if m.file_attributes()&0x400!=0{return Err("Unexpected linked local voice file.".into());}}
    if m.file_type().is_symlink(){return Err("Unexpected linked local voice file.".into());}Ok(m)
}
fn check_tree(dir:&Path,base:&Path,expected:&BTreeSet<PathBuf>)->Result<usize,String>{
    if !plain(dir)?.is_dir(){return Err("Local voice directory is invalid.".into());}
    let mut count=0;for entry in fs::read_dir(dir).map_err(|_|"Cannot inspect local voice directory.")?{
        let path=entry.map_err(|_|"Cannot inspect local voice member.")?.path();let m=plain(&path)?;
        if m.is_dir(){let relative=path.strip_prefix(base).map_err(|_|"Invalid voice member path.")?;
            if !expected.iter().any(|f|f.starts_with(relative)){return Err("Unexpected local voice directory.".into());}
            count+=check_tree(&path,base,expected)?;}
        else if m.is_file()&&expected.contains(path.strip_prefix(base).map_err(|_|"Invalid voice member path.")?){count+=1;}
        else{return Err("Unexpected file in local voice bundle; repair Kokoro.".into());}
    }Ok(count)
}
struct CancelRead<'a,R>{inner:R,cancel:&'a dyn Fn()->bool}
impl<R:Read> Read for CancelRead<'_,R>{fn read(&mut self,b:&mut[u8])->io::Result<usize>{if(self.cancel)(){return Err(io::Error::other("cancelled"));}self.inner.read(b)}}
fn checked_copy(reader:impl Read,out:&mut impl io::Write,size:u64,sha:&str,progress:impl FnMut(u64,u64),cancel:&dyn Fn()->bool)->Result<(),String>{
    let hash=Checksum::from_hex_sha256(sha).map_err(|_|"Invalid local voice checksum.")?;
    copy_verified(&mut CancelRead{inner:reader,cancel},out,size,hash,progress).map(|_|()).map_err(|_|if cancel(){"Local voice operation cancelled.".into()}else{"Local voice file failed size or checksum verification.".into()})
}
/// Verified immutable files remain open read-only while the owned runtime is used.
/// Windows sharing denies replacement/deletion of those exact files. No general sandbox.
pub struct VerifiedBundle{pub base:PathBuf,_files:Vec<File>}
fn verify_at(base:&Path,cancel:&dyn Fn()->bool)->Result<VerifiedBundle,String>{
    let pins=pins()?;let expected=pins.iter().map(|p|PathBuf::from(p.dest)).collect();
    if cancel(){return Err("Local voice check cancelled.".into());}
    if check_tree(base,base,&expected)?!=pins.len(){return Err("Local voice bundle is incomplete.".into());}
    let mut files=Vec::with_capacity(pins.len());
    for pin in pins{
        if cancel(){return Err("Local voice check cancelled.".into());}
        let path=base.join(pin.dest);if !plain(&path)?.is_file(){return Err("Local voice member is not a regular file.".into());}
        let mut opts=fs::OpenOptions::new(); opts.read(true);
        #[cfg(windows)]{use std::os::windows::fs::OpenOptionsExt;opts.share_mode(1);}
        let mut file=opts.open(&path).map_err(|_|"Cannot open a local voice component.")?;
        checked_copy(&mut file,&mut io::sink(),pin.size,pin.sha,|_,_|{},cancel)?;
        files.push(file);
    }
    Ok(VerifiedBundle{base:base.to_path_buf(),_files:files})
}
pub fn verify_in(dir:&Path,cancel:&dyn Fn()->bool)->Result<VerifiedBundle,String>{verify_at(&bundle_path(dir),cancel)}
static NONCE:AtomicU64=AtomicU64::new(0);
struct Scratch{path:PathBuf}
impl Scratch{fn new(root:&Path)->Result<Self,String>{
    fs::create_dir_all(root).map_err(|_|"Cannot create local voice directory.")?;
    if !plain(root)?.is_dir(){return Err("Invalid local voice directory.".into());}
    for _ in 0..64 {let p=root.join(format!("work-{}-{}",std::process::id(),NONCE.fetch_add(1,Ordering::Relaxed)));
        match fs::create_dir(&p){Ok(())=>return Ok(Self{path:p}),Err(e)if e.kind()==io::ErrorKind::AlreadyExists=>continue,Err(_)=>return Err("Cannot create local voice scratch.".into())}}
    Err("Cannot reserve local voice scratch.".into())}}
impl Drop for Scratch{fn drop(&mut self){let _=fs::remove_dir_all(&self.path);}}
fn download(artifact:&Artifact,path:&Path,base:u64,progress:&mut dyn FnMut(u64),cancel:&dyn Fn()->bool)->Result<(),String>{
    if cancel(){return Err("Local voice installation cancelled.".into());}
    let request=HttpRequest{url:artifact.url.into(),headers:vec![("User-Agent".into(),"Dewpoint-local-voice/1".into())],timeout:Some(Duration::from_secs(900))};
    let response=UreqTransport::new().get(&request).map_err(|_|"Could not download pinned local voice component.")?;
    if response.status!=200{return Err(format!("Local voice download failed (HTTP {}).",response.status));}
    let mut file=File::create(path).map_err(|_|"Cannot reserve local voice download.")?;
    checked_copy(response.body,&mut file,artifact.size,artifact.sha,|n,_|progress(base+n),cancel)?;
    file.sync_all().map_err(|_|"Cannot finish local voice download.".to_owned())
}
fn extract(archive:&Path,dest:&Path,cancel:&dyn Fn()->bool)->Result<(),String>{
    fs::create_dir(dest).map_err(|_|"Cannot create local voice extraction folder.")?;
    #[cfg(windows)]let mut cmd={use std::os::windows::process::CommandExt;let mut c=Command::new(std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(||PathBuf::from(r"C:\Windows")).join("System32/tar.exe"));c.creation_flags(0x0800_0000);c};
    #[cfg(not(windows))]let mut cmd=Command::new("tar");
    cmd.args(["-xf"]).arg(archive).arg("-C").arg(dest);
    crate::process::run(&mut cmd,Duration::from_secs(120),cancel).map(|_|()).map_err(|_|"Could not extract verified local voice archive.".into())
}
/// Explicit owner-triggered install/repair only. No model downloads in synthesis.
/// Download hashes are verified before extracting the inspected upstream archives.
pub fn install_in(dir:&Path,progress:&mut dyn FnMut(u64),cancel:&dyn Fn()->bool)->Result<(),String>{
    if cancel(){return Err("Local voice installation cancelled.".into());}
    if !cfg!(all(windows,target_arch="x86_64")){return Err("Pinned Kokoro runtime is available on Windows x64 only.".into());}
    if verify_in(dir,cancel).is_ok(){progress(DOWNLOAD_BYTES);return Ok(());}
    let root=root(dir);let scratch=Scratch::new(&root)?;let mut base=0;
    let stage=scratch.path.join("bundle");fs::create_dir(&stage).map_err(|_|"Cannot stage local voice bundle.")?;
    let pins=pins()?;
    for artifact in [&RUNTIME,&MODEL]{
        let archive=scratch.path.join(format!("{}.tar.bz2",artifact.kind));let extracted=scratch.path.join(artifact.kind);
        download(artifact,&archive,base,progress,cancel)?;base+=artifact.size;
        extract(&archive,&extracted,cancel)?;
        for pin in pins.iter().filter(|p|p.kind==artifact.kind){
            if cancel(){return Err("Local voice installation cancelled.".into());}
            let input=extracted.join(pin.archive);if !plain(&input)?.is_file(){return Err("Invalid archive member.".into());}
            let dest=stage.join(pin.dest);fs::create_dir_all(dest.parent().ok_or("Invalid voice destination.")?).map_err(|_|"Cannot stage local voice file.")?;
            let mut out=File::create(&dest).map_err(|_|"Cannot stage local voice member.")?;
            checked_copy(File::open(input).map_err(|_|"Cannot read local voice archive member.")?,&mut out,pin.size,pin.sha,|_,_|{},cancel)?;
        }
    }
    let verified=verify_at(&stage,cancel)?;drop(verified);if cancel(){return Err("Local voice installation cancelled.".into());}
    let dest=bundle_path(dir);let mut prior=None;
    if dest.exists(){
        // Explicit repair; preserve any prior bundle instead of deleting it.
        let backup=root.join(format!("previous-{}-{}",std::process::id(),NONCE.fetch_add(1,Ordering::Relaxed)));
        fs::rename(&dest,&backup).map_err(|_|"Close active local voice output and retry repair.")?;prior=Some(backup);
    }
    if fs::rename(&stage,&dest).is_err(){if let Some(old)=prior{let _=fs::rename(old,&dest);}return Err("Could not place verified local voice bundle.".into());}
    progress(DOWNLOAD_BYTES);Ok(())
}
pub fn voice_id(index:u64)->Option<u8>{voice_spec(index).map(|(id,_)|id)}
fn voice_spec(index:u64)->Option<(u8,&'static str)>{usize::try_from(index).ok().and_then(|v|VOICES.get(v)).copied()}
fn valid_text(text:&str)->bool{let t=text.trim();!t.is_empty()&&!t.starts_with('-')&&!t.chars().any(char::is_control)&&t.chars().count()<=MAX_TEXT}
/// Synthesize a bounded local WAV with CPU-only inference; no fallback voice.
pub fn synthesize_wav(bundle:&VerifiedBundle,text:&str,index:u64,out:&Path,cancel:&dyn Fn()->bool)->Result<Duration,String>{
    if cancel(){return Err("Local voice output cancelled.".into());}
    if !valid_text(text){return Err("Local voice text is empty, invalid or too long.".into());}
    let (sid,locale)=voice_spec(index).ok_or("Unknown local voice selection.")?;
    if out.exists(){return Err("Local voice WAV destination must be new.".into());}
    let base=std::path::absolute(&bundle.base).map_err(|_|"Invalid local voice directory.")?;
    let m=base.join("model");let output=std::path::absolute(out).map_err(|_|"Invalid local voice WAV path.")?;
    let mut command=Command::new(base.join("bin/sherpa-onnx-offline-tts.exe"));
    command.current_dir(base.join("bin")).args(["--debug=0","--provider=cpu","--num-threads=4"]).arg(format!("--kokoro-lang={locale}"));
    for (flag,path) in [("--kokoro-model=",m.join("model.int8.onnx")),("--kokoro-voices=",m.join("voices.bin")),("--kokoro-tokens=",m.join("tokens.txt")),("--kokoro-data-dir=",m.join("espeak-ng-data")),("--output-filename=",output.clone())]{
        let mut arg=std::ffi::OsString::from(flag);arg.push(path);command.arg(arg);
    }
    command.arg(format!("--sid={sid}")).arg(text.trim());
    #[cfg(windows)]{use std::os::windows::process::CommandExt;command.creation_flags(0x0800_0000);command.env("PATH",std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(||PathBuf::from(r"C:\Windows")).join("System32"));}
    crate::process::run(&mut command,Duration::from_secs(25),cancel).map_err(|_|if cancel(){"Local voice output cancelled.".to_owned()}else{"Kokoro could not synthesize local speech.".to_owned()})?;
    if cancel(){return Err("Local voice output cancelled.".into());}
    let mut data=Vec::new();let f=File::open(output).map_err(|_|"Kokoro produced no audio file.")?;f.take((MAX_WAV+1)as u64).read_to_end(&mut data).map_err(|_|"Cannot read local voice WAV.")?;
    wave_duration(&data)
}
fn wave_duration(data:&[u8])->Result<Duration,String>{
    let e=||"Invalid or oversized Kokoro PCM16 WAV.".to_string();
    if data.len()<12||data.len()>MAX_WAV||&data[..4]!=b"RIFF"||&data[8..12]!=b"WAVE"||u32::from_le_bytes(data[4..8].try_into().unwrap())as usize+8!=data.len(){return Err(e());}
    let mut n=12;let mut format=false;let mut samples=None;
    while n<data.len(){if data.len()-n<8{return Err(e());}let tag=&data[n..n+4];let len=u32::from_le_bytes(data[n+4..n+8].try_into().unwrap())as usize;n+=8;let end=n.checked_add(len).filter(|&x|x<=data.len()).ok_or_else(e)?;
        if tag==b"fmt "{if format||len<16||data[n..n+2]!=[1,0]||data[n+2..n+4]!=[1,0]||data[n+4..n+8]!=24000u32.to_le_bytes()||data[n+8..n+12]!=48000u32.to_le_bytes()||data[n+12..n+14]!=[2,0]||data[n+14..n+16]!=[16,0]{return Err(e());}format=true;}
        if tag==b"data"{if !format||samples.is_some()||len==0||len%2!=0||len/2>30*24000{return Err(e());}samples=Some(len/2);}
        n=end.checked_add(len%2).filter(|&x|x<=data.len()).ok_or_else(e)?;
    }
    samples.map(|n|Duration::from_secs_f64(n as f64/24000.)).ok_or_else(e)
}
#[cfg(test)]mod tests{use super::*;
    #[test]fn pins_are_complete_and_speakers_bounded(){let p=pins().unwrap();assert_eq!(p.len(),365);assert_eq!(DOWNLOAD_BYTES,RUNTIME.size+MODEL.size);assert_eq!(p.iter().map(|v|v.size).sum::<u64>(),189_607_617);assert_eq!((0..5).map(|i|voice_id(i).unwrap()).collect::<Vec<_>>(),[3,7,11,24,25]);assert_eq!(voice_id(5),None);assert_eq!((0..5).map(|i|voice_spec(i).unwrap().1).collect::<Vec<_>>(),["en-us","en-us","en-us","en-gb","en-gb"]);assert_eq!(voice_spec(5),None);assert!(!safe_path("../x"));assert!(!safe_path("C:/x"));assert!(!safe_path("a\\b"));}
    #[test]fn invalid_and_cancelled_inputs_are_rejected(){assert!(!valid_text("--help"));assert!(!valid_text("\n"));assert!(!valid_text(&"x".repeat(181)));assert!(valid_text("Battery is available."));assert!(!wave_duration(b"RIFF").is_ok());assert_eq!(install_in(Path::new("unused"),&mut |_|{},&||true).unwrap_err(),"Local voice installation cancelled.");}
    #[test]
    #[ignore="requires explicitly staged pinned local Kokoro bundle and output path; WAV only, never playback"]
    fn verified_kokoro_generates_local_wav_without_playback(){
        let bundle=PathBuf::from(std::env::var_os("DEWPOINT_TTS_TEST_BUNDLE").expect("staged bundle"));
        let output=PathBuf::from(std::env::var_os("DEWPOINT_TTS_TEST_OUTPUT").expect("new WAV path"));
        let verified=verify_at(&bundle,&||false).unwrap();let started=std::time::Instant::now();
        let duration=synthesize_wav(&verified,"The device is ready.",0,&output,&||false).unwrap();
        assert!(!duration.is_zero()&&duration<Duration::from_secs(10));
        println!("Local CPU WAV duration {:?}, synth wall {:?}",duration,started.elapsed());
    }
    #[test]fn pcm16_duration_is_checked(){let mut wav=b"RIFF".to_vec();wav.extend_from_slice(&40u32.to_le_bytes());wav.extend_from_slice(b"WAVEfmt ");wav.extend_from_slice(&16u32.to_le_bytes());wav.extend_from_slice(&[1,0,1,0]);wav.extend_from_slice(&24000u32.to_le_bytes());wav.extend_from_slice(&48000u32.to_le_bytes());wav.extend_from_slice(&[2,0,16,0]);wav.extend_from_slice(b"data");wav.extend_from_slice(&4u32.to_le_bytes());wav.extend_from_slice(&[0,0,1,0]);assert_eq!(wave_duration(&wav).unwrap(),Duration::from_secs_f64(2./24000.));wav[22]=2;assert!(wave_duration(&wav).is_err());}
}
