//! Explicitly installed, offline Kyutai Pocket TTS 18M with the fixed Michael
//! conditioning preset. No arbitrary voice/audio input, no server, no playback.
use rune_update::model::Checksum;
use rune_update::transport::{HttpRequest, Transport, UreqTransport, copy_verified};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

pub const DOWNLOAD_BYTES: u64 = 124_457_632;
pub const VOICE_NAMES: &[&str] = &["Michael (US English)"];
const MAX_TEXT: usize = 180;
const MAX_WAV: usize = 30 * 24_000 * 2 + 4096;
const CONFIG: &str = include_str!("pocket_tts_config.yaml");
const NOTICE: &[u8] = include_bytes!("pocket_tts_notice.txt");
const RUNTIME_DIR: &str = "pocket-tts-4.0.1-x86_64-pc-windows-msvc";
struct Pin {
    name: &'static str,
    size: u64,
    sha: &'static str,
}
struct Artifact {
    pin: Pin,
    url: &'static str,
}
const RUNTIME: Artifact = Artifact {
    pin: Pin {
        name: "runtime.zip",
        size: 7_915_949,
        sha: "db301fa2fc146f9e7c05a2e14338ff7080cd0a6fd0611a7e80d3915f33726623",
    },
    url: "https://github.com/kyutai-labs/pocket-tts/releases/download/v4.0.2/pocket-tts-4.0.1-x86_64-pc-windows-msvc.zip",
};
const EXECUTABLE: Pin = Pin {
    name: "pocket-tts.exe",
    size: 22_132_224,
    sha: "a18c7a1e366629db14e679d8751af79fd9373168d35b37093324699897e2d36a",
};
const LICENSE: Pin = Pin {
    name: "LICENSE.txt",
    size: 1046,
    sha: "36516aefdc84c5d5a1e7485425913a22dbda69eb1930c5e84d6ae4972b5194b9",
};
const MODEL: Artifact = Artifact {
    pin: Pin {
        name: "model.safetensors",
        size: 111_728_528,
        sha: "599329dcea2f2a8d17b575e1c6e11b78822453c9073040d55c26faadf4883188",
    },
    url: "https://huggingface.co/kyutai/pocket-tts-without-voice-cloning/resolve/a7056f505a4a8ca72d8b5fb1440071d6f1a35739/languages/english_18m_2026-10/model.safetensors",
};
const VOICE: Artifact = Artifact {
    pin: Pin {
        name: "michael.safetensors",
        size: 4_753_816,
        sha: "627bab18bea38ae88ef20759a70326aaa43f13d6d6c38750bfd22f5e7db4246f",
    },
    url: "https://huggingface.co/kyutai/pocket-tts-without-voice-cloning/resolve/a7056f505a4a8ca72d8b5fb1440071d6f1a35739/languages/english_18m_2026-10/embeddings/michael.safetensors",
};
const TOKENIZER: Artifact = Artifact {
    pin: Pin {
        name: "tokenizer.model",
        size: 59_339,
        sha: "d461765ae179566678c93091c5fa6f2984c31bbe990bf1aa62d92c64d91bc3f6",
    },
    url: "https://huggingface.co/kyutai/pocket-tts-without-voice-cloning/resolve/08ffc58775e62aad9409511b9591c9af626270f3/languages/english_18m_2026-10/tokenizer.model",
};
const ATTRIBUTION: Pin = Pin {
    name: "MODEL-NOTICE.txt",
    size: 1078,
    sha: "c2ca1245b7b50b5eaf86bdc2bbe74784683e62a7865c7b0110a2643ddde78108",
};
fn pins() -> [&'static Pin; 6] {
    [
        &EXECUTABLE,
        &LICENSE,
        &MODEL.pin,
        &VOICE.pin,
        &TOKENIZER.pin,
        &ATTRIBUTION,
    ]
}
pub fn root(dir: &Path) -> PathBuf {
    dir.join("tts-pocket-18m-v4")
}
pub fn bundle_path(dir: &Path) -> PathBuf {
    root(dir).join("bundle")
}
pub fn present_in(dir: &Path) -> bool {
    let base = bundle_path(dir);
    pins().iter().all(|pin| base.join(pin.name).is_file())
}
pub fn voice_id(index: u64) -> Option<u8> {
    (index == 0).then_some(0)
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn v3_supported(features: [bool; 15]) -> bool {
    features.into_iter().all(|supported| supported)
}

/// This pinned archive targets x86-64-v3, not every x64 CPU. Rust's AVX
/// detector accounts for operating-system extended-register support.
pub fn supported() -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use std::arch::x86_64::__cpuid;
        // The extended leaf is queried only when the processor reports it.
        let lahf_sahf =
            __cpuid(0x8000_0000).eax >= 0x8000_0001 && __cpuid(0x8000_0001).ecx & 1 != 0;
        v3_supported([
            std::is_x86_feature_detected!("avx"),
            std::is_x86_feature_detected!("avx2"),
            std::is_x86_feature_detected!("fma"),
            std::is_x86_feature_detected!("bmi1"),
            std::is_x86_feature_detected!("bmi2"),
            std::is_x86_feature_detected!("f16c"),
            std::is_x86_feature_detected!("lzcnt"),
            std::is_x86_feature_detected!("movbe"),
            std::is_x86_feature_detected!("sse3"),
            std::is_x86_feature_detected!("ssse3"),
            std::is_x86_feature_detected!("sse4.1"),
            std::is_x86_feature_detected!("sse4.2"),
            std::is_x86_feature_detected!("popcnt"),
            std::is_x86_feature_detected!("cmpxchg16b"),
            lahf_sahf,
        ])
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        false
    }
}
fn require_supported() -> Result<(), String> {
    if supported() {
        Ok(())
    } else {
        Err("Pinned Pocket TTS requires Windows x64 with x86-64-v3 CPU support.".into())
    }
}

fn plain(path: &Path) -> Result<fs::Metadata, String> {
    let m = fs::symlink_metadata(path).map_err(|_| "Missing Pocket TTS component.")?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("Unexpected linked Pocket TTS component.".into());
        }
    }
    if m.file_type().is_symlink() {
        return Err("Unexpected linked Pocket TTS component.".into());
    }
    Ok(m)
}
struct CancelRead<'a, R> {
    inner: R,
    cancel: &'a dyn Fn() -> bool,
}
impl<R: Read> Read for CancelRead<'_, R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if (self.cancel)() {
            return Err(io::Error::other("cancelled"));
        }
        self.inner.read(b)
    }
}
fn checked_copy(
    reader: impl Read,
    out: &mut impl Write,
    pin: &Pin,
    progress: impl FnMut(u64, u64),
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    let hash = Checksum::from_hex_sha256(pin.sha).map_err(|_| "Invalid Pocket TTS checksum.")?;
    copy_verified(
        &mut CancelRead {
            inner: reader,
            cancel,
        },
        out,
        pin.size,
        hash,
        progress,
    )
    .map(|_| ())
    .map_err(|_| {
        if cancel() {
            "Pocket TTS operation cancelled.".into()
        } else {
            "Pocket TTS component failed size or checksum verification.".into()
        }
    })
}
fn create_new_file(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| "Cannot reserve new Pocket TTS file.".into())
}

/// A checked, flat bundle. Keep read-only handles open through synthesis;
/// Windows file sharing prevents replacing or modifying the checked files.
pub struct VerifiedBundle {
    pub base: PathBuf,
    _files: Vec<File>,
}
fn verify_at(base: &Path, cancel: &dyn Fn() -> bool) -> Result<VerifiedBundle, String> {
    if cancel() {
        return Err("Pocket TTS check cancelled.".into());
    }
    if !plain(base)?.is_dir() {
        return Err("Invalid Pocket TTS bundle.".into());
    }
    let pins = pins();
    let mut count = 0;
    for item in fs::read_dir(base).map_err(|_| "Cannot inspect Pocket TTS bundle.")? {
        let item = item.map_err(|_| "Cannot inspect Pocket TTS bundle member.")?;
        if !plain(&item.path())?.is_file() || !pins.iter().any(|pin| item.file_name() == pin.name) {
            return Err("Unexpected file in Pocket TTS bundle; repair the provider.".into());
        }
        count += 1;
    }
    if count != pins.len() {
        return Err("Incomplete Pocket TTS bundle.".into());
    }
    let mut files = Vec::with_capacity(pins.len());
    for pin in pins {
        if cancel() {
            return Err("Pocket TTS check cancelled.".into());
        }
        let path = base.join(pin.name);
        if !plain(&path)?.is_file() {
            return Err("Invalid Pocket TTS component.".into());
        }
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(1);
        }
        let mut f = opts
            .open(path)
            .map_err(|_| "Cannot open Pocket TTS component.")?;
        checked_copy(&mut f, &mut io::sink(), pin, |_, _| {}, cancel)?;
        files.push(f);
    }
    Ok(VerifiedBundle {
        base: base.to_owned(),
        _files: files,
    })
}
pub fn verify_in(dir: &Path, cancel: &dyn Fn() -> bool) -> Result<VerifiedBundle, String> {
    if cancel() {
        return Err("Pocket TTS check cancelled.".into());
    }
    require_supported()?;
    let provider = root(dir);
    if !plain(&provider)?.is_dir() {
        return Err("Invalid Pocket TTS provider directory.".into());
    }
    verify_at(&provider.join("bundle"), cancel)
}

static NONCE: AtomicU64 = AtomicU64::new(0);
struct Scratch {
    path: PathBuf,
}
impl Scratch {
    fn new(root: &Path) -> Result<Self, String> {
        fs::create_dir_all(root).map_err(|_| "Cannot create Pocket TTS directory.")?;
        if !plain(root)?.is_dir() {
            return Err("Invalid Pocket TTS directory.".into());
        }
        for _ in 0..64 {
            let p = root.join(format!(
                "work-{}-{}",
                std::process::id(),
                NONCE.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(Self { path: p }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err("Cannot reserve Pocket TTS scratch.".into()),
            }
        }
        Err("Cannot reserve Pocket TTS scratch.".into())
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
fn download(
    artifact: &Artifact,
    path: &Path,
    base: u64,
    progress: &mut dyn FnMut(u64),
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if cancel() {
        return Err("Pocket TTS installation cancelled.".into());
    }
    let request = HttpRequest {
        url: artifact.url.into(),
        headers: vec![("User-Agent".into(), "Dewpoint-local-voice/2".into())],
        timeout: Some(Duration::from_secs(900)),
    };
    let response = UreqTransport::new()
        .get(&request)
        .map_err(|_| "Could not download pinned Pocket TTS component.")?;
    if response.status != 200 {
        return Err(format!(
            "Pocket TTS download failed (HTTP {}).",
            response.status
        ));
    }
    let mut f = create_new_file(path)?;
    checked_copy(
        response.body,
        &mut f,
        &artifact.pin,
        |n, _| progress(base + n),
        cancel,
    )?;
    f.sync_all()
        .map_err(|_| "Cannot finish Pocket TTS download.".into())
}
fn extract_verified(archive: &Path, dest: &Path, cancel: &dyn Fn() -> bool) -> Result<(), String> {
    fs::create_dir(dest).map_err(|_| "Cannot reserve Pocket TTS extraction directory.")?;
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(
            std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join("System32/tar.exe"),
        );
        command.creation_flags(0x0800_0000);
        command
    };
    #[cfg(not(windows))]
    let mut cmd = Command::new("tar");
    cmd.args(["-xf"]).arg(archive).arg("-C").arg(dest);
    crate::process::run(&mut cmd, Duration::from_secs(30), cancel)
        .map(|_| ())
        .map_err(|_| "Could not extract checked Pocket TTS runtime.".into())
}
fn stage_member(
    src: &Path,
    stage: &Path,
    pin: &Pin,
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if !plain(src)?.is_file() {
        return Err("Invalid Pocket TTS runtime archive member.".into());
    }
    let mut output = create_new_file(&stage.join(pin.name))?;
    checked_copy(
        File::open(src).map_err(|_| "Cannot open checked Pocket TTS archive member.")?,
        &mut output,
        pin,
        |_, _| {},
        cancel,
    )?;
    output
        .sync_all()
        .map_err(|_| "Cannot finish Pocket TTS stage.".into())
}

/// The only network path; callers must obtain explicit owner installation intent.
/// Downloads and archive member checks complete before promoting any bundle.
pub fn install_in(
    dir: &Path,
    progress: &mut dyn FnMut(u64),
    cancel: &dyn Fn() -> bool,
) -> Result<(), String> {
    if cancel() {
        return Err("Pocket TTS installation cancelled.".into());
    }
    require_supported()?;
    if verify_in(dir, cancel).is_ok() {
        progress(DOWNLOAD_BYTES);
        return Ok(());
    }
    let root = root(dir);
    let scratch = Scratch::new(&root)?;
    let stage = scratch.path.join("bundle");
    fs::create_dir(&stage).map_err(|_| "Cannot stage Pocket TTS bundle.")?;
    let archive = scratch.path.join(RUNTIME.pin.name);
    download(&RUNTIME, &archive, 0, progress, cancel)?;
    let extracted = scratch.path.join("runtime");
    extract_verified(&archive, &extracted, cancel)?;
    let members = extracted.join(RUNTIME_DIR);
    if !plain(&members)?.is_dir() {
        return Err("Missing checked Pocket TTS runtime directory.".into());
    }
    stage_member(&members.join("pocket-tts.exe"), &stage, &EXECUTABLE, cancel)?;
    stage_member(&members.join("LICENSE"), &stage, &LICENSE, cancel)?;
    let mut downloaded = RUNTIME.pin.size;
    for artifact in [&MODEL, &VOICE, &TOKENIZER] {
        download(
            artifact,
            &stage.join(artifact.pin.name),
            downloaded,
            progress,
            cancel,
        )?;
        downloaded += artifact.pin.size;
    }
    let mut attribution = create_new_file(&stage.join(ATTRIBUTION.name))?;
    checked_copy(NOTICE, &mut attribution, &ATTRIBUTION, |_, _| {}, cancel)?;
    attribution
        .sync_all()
        .map_err(|_| "Cannot stage Pocket TTS attribution.")?;
    drop(attribution);
    drop(verify_at(&stage, cancel)?);
    if cancel() {
        return Err("Pocket TTS installation cancelled.".into());
    }
    let dest = root.join("bundle");
    let prior = match fs::symlink_metadata(&dest) {
        Ok(_) => {
            if !plain(&dest)?.is_dir() {
                return Err("Invalid existing Pocket TTS bundle; not replaced.".into());
            }
            let backup = root.join(format!(
                "previous-{}-{}",
                std::process::id(),
                NONCE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::rename(&dest, &backup)
                .map_err(|_| "Close active Pocket TTS output before repairing.")?;
            Some(backup)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return Err("Cannot inspect Pocket TTS destination.".into()),
    };
    if fs::rename(&stage, &dest).is_err() {
        if let Some(old) = prior {
            let _ = fs::rename(old, &dest);
        }
        return Err("Could not promote verified Pocket TTS bundle.".into());
    }
    progress(DOWNLOAD_BYTES);
    Ok(())
}

fn valid_text(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && !t.starts_with('-')
        && !t.chars().any(char::is_control)
        && t.chars().count() <= MAX_TEXT
}
fn local_config(base: &Path) -> Result<String, String> {
    let quoted = |name: &str| {
        let path = base.join(name);
        let path = path.to_str().ok_or("Pocket TTS path is not Unicode.")?;
        serde_json::to_string(&path.replace('\\', "/")).map_err(|_| "Invalid Pocket TTS path.")
    };
    Ok(CONFIG
        .replace("@@MODEL@@", &quoted(MODEL.pin.name)?)
        .replace("@@TOKENIZER@@", &quoted(TOKENIZER.pin.name)?))
}

/// Only the approved preset, fixed CPU f32 model and local config. Synthesis
/// happens in private scratch; a valid bounded WAV alone may be published to
/// the requested new output. No online fallback or playback occurs here.
pub fn synthesize_wav(
    bundle: &VerifiedBundle,
    text: &str,
    index: u64,
    out: &Path,
    cancel: &dyn Fn() -> bool,
) -> Result<Duration, String> {
    if cancel() {
        return Err("Pocket TTS output cancelled.".into());
    }
    require_supported()?;
    if voice_id(index).is_none() || !valid_text(text) {
        return Err("Invalid Pocket TTS speaker selection or text.".into());
    }
    if out.try_exists().unwrap_or(true) {
        return Err("Pocket TTS WAV destination must be new.".into());
    }
    let base = std::path::absolute(&bundle.base).map_err(|_| "Invalid Pocket TTS directory.")?;
    let parent = base.parent().ok_or("Invalid Pocket TTS directory.")?;
    let scratch = Scratch::new(parent)?;
    let cfg = scratch.path.join("local.yaml");
    create_new_file(&cfg)?
        .write_all(local_config(&base)?.as_bytes())
        .map_err(|_| "Cannot write local Pocket TTS configuration.")?;
    let output = scratch.path.join("speech.wav");
    let mut command = Command::new(base.join(EXECUTABLE.name));
    let mut text_arg = std::ffi::OsString::from("--text=");
    text_arg.push(text.trim());
    command
        .current_dir(&scratch.path)
        .arg("generate")
        .arg("--config")
        .arg(&cfg)
        .arg("--voice")
        .arg(base.join(VOICE.pin.name))
        .arg(text_arg)
        .arg("--output-path")
        .arg(&output)
        .args(["--device", "cpu", "--quiet"]);
    // Local config references only verified local files; no implicit HF cache
    // or credentials, online source, endpoint or inherited provider selection.
    command
        .env_clear()
        .env("RAYON_NUM_THREADS", "4")
        .env("HF_HOME", scratch.path.join("hf-offline"))
        .env("HF_HUB_OFFLINE", "1")
        .env("HF_ENDPOINT", "http://127.0.0.1:1")
        .env("HF_HUB_DISABLE_TELEMETRY", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let sysroot = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        command
            .creation_flags(0x0800_0000)
            .env("SystemRoot", &sysroot)
            .env("WINDIR", &sysroot)
            .env("PATH", sysroot.join("System32"))
            .env("TEMP", &scratch.path)
            .env("TMP", &scratch.path);
    }
    crate::process::run(&mut command, Duration::from_secs(15), cancel).map_err(|_| {
        if cancel() {
            "Pocket TTS output cancelled.".to_owned()
        } else {
            "Pocket TTS could not synthesize local speech.".to_owned()
        }
    })?;
    if cancel() {
        return Err("Pocket TTS output cancelled.".into());
    }
    let metadata = plain(&output)?;
    if !metadata.is_file() || metadata.len() > MAX_WAV as u64 {
        return Err("Invalid or oversized Pocket TTS WAV.".into());
    }
    let mut data = Vec::new();
    File::open(&output)
        .map_err(|_| "Pocket TTS audio output missing.")?
        .take((MAX_WAV + 1) as u64)
        .read_to_end(&mut data)
        .map_err(|_| "Cannot read Pocket TTS WAV.")?;
    let duration = wave_duration(&data)?;
    if cancel() {
        return Err("Pocket TTS output cancelled.".into());
    }
    let mut published = create_new_file(out)?;
    let result = published
        .write_all(&data)
        .and_then(|_| published.sync_all());
    drop(published);
    if result.is_err() || cancel() {
        let _ = fs::remove_file(out);
        return Err("Pocket TTS output cancelled or could not be saved.".into());
    }
    Ok(duration)
}

fn wave_duration(data: &[u8]) -> Result<Duration, String> {
    let err = || "Invalid or oversized Pocket TTS PCM16 WAV.".to_owned();
    if data.len() < 12
        || data.len() > MAX_WAV
        || &data[..4] != b"RIFF"
        || &data[8..12] != b"WAVE"
        || u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize + 8 != data.len()
    {
        return Err(err());
    }
    let mut n = 12;
    let mut format = false;
    let mut samples = None;
    while n < data.len() {
        if data.len() - n < 8 {
            return Err(err());
        }
        let tag = &data[n..n + 4];
        let len = u32::from_le_bytes(data[n + 4..n + 8].try_into().unwrap()) as usize;
        n += 8;
        let end = n
            .checked_add(len)
            .filter(|&x| x <= data.len())
            .ok_or_else(err)?;
        if tag == b"fmt " {
            if format
                || len < 16
                || data[n..n + 2] != [1, 0]
                || data[n + 2..n + 4] != [1, 0]
                || data[n + 4..n + 8] != 24000u32.to_le_bytes()
                || data[n + 8..n + 12] != 48000u32.to_le_bytes()
                || data[n + 12..n + 14] != [2, 0]
                || data[n + 14..n + 16] != [16, 0]
            {
                return Err(err());
            }
            format = true;
        }
        if tag == b"data" {
            if !format || samples.is_some() || len == 0 || len % 2 != 0 || len / 2 > 30 * 24000 {
                return Err(err());
            }
            if !data[n..end].chunks_exact(2).any(|v| v != [0, 0]) {
                return Err(err());
            }
            samples = Some(len / 2);
        }
        n = end
            .checked_add(len % 2)
            .filter(|&x| x <= data.len())
            .ok_or_else(err)?;
    }
    samples
        .map(|n| Duration::from_secs_f64(n as f64 / 24000.0))
        .ok_or_else(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_v3_cpu_features_are_required() {
        assert!(v3_supported([true; 15]));
        for i in 0..15 {
            let mut features = [true; 15];
            features[i] = false;
            assert!(!v3_supported(features));
        }
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        assert!(!supported());
    }
    #[test]
    fn pins_and_voice_are_exact() {
        assert_eq!(
            DOWNLOAD_BYTES,
            RUNTIME.pin.size + MODEL.pin.size + VOICE.pin.size + TOKENIZER.pin.size
        );
        assert_eq!(pins().len(), 6);
        assert_eq!(pins().iter().map(|p| p.size).sum::<u64>(), 138_676_031);
        assert_eq!(voice_id(0), Some(0));
        assert_eq!(voice_id(1), None);
        checked_copy(NOTICE, &mut io::sink(), &ATTRIBUTION, |_, _| {}, &|| false).unwrap();
        let cfg = local_config(Path::new(r"C:\some local path")).unwrap();
        assert!(!cfg.contains("hf://") && !cfg.contains("http://") && !cfg.contains("@@"));
        assert!(
            cfg.contains("C:/some local path/model.safetensors")
                && cfg.contains("C:/some local path/tokenizer.model")
        );
    }
    #[test]
    fn invalid_and_cancelled_inputs_are_rejected() {
        assert!(valid_text("Dewpoint is connected."));
        assert!(
            !valid_text("--help")
                && !valid_text("\n")
                && !valid_text("hello\nworld")
                && !valid_text(&"x".repeat(181))
        );
        assert_eq!(
            install_in(Path::new("unused"), &mut |_| {}, &|| true).unwrap_err(),
            "Pocket TTS installation cancelled."
        );
        assert!(verify_in(Path::new("unused"), &|| true).is_err());
    }
    #[test]
    fn pcm16_format_and_silence_are_rejected() {
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&40u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&[1, 0, 1, 0]);
        wav.extend_from_slice(&24000u32.to_le_bytes());
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&[2, 0, 16, 0]);
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&4u32.to_le_bytes());
        wav.extend_from_slice(&[0, 0, 1, 0]);
        assert_eq!(
            wave_duration(&wav).unwrap(),
            Duration::from_secs_f64(2.0 / 24000.0)
        );
        wav[46] = 0;
        assert!(wave_duration(&wav).is_err());
        wav[46] = 1;
        wav[22] = 2;
        assert!(wave_duration(&wav).is_err());
    }
    #[test]
    #[ignore = "requires explicitly staged verified Pocket TTS bundle and new WAV output; no playback"]
    fn verified_pocket_generates_local_wav_without_playback() {
        let dir =
            PathBuf::from(std::env::var_os("DEWPOINT_POCKET_TEST_DIR").expect("staged model root"));
        let output =
            PathBuf::from(std::env::var_os("DEWPOINT_POCKET_TEST_OUTPUT").expect("new WAV path"));
        let started = std::time::Instant::now();
        let bundle = verify_in(&dir, &|| false).unwrap();
        let verify = started.elapsed();
        let started = std::time::Instant::now();
        let duration = synthesize_wav(
            &bundle,
            "Dewpoint is connected. Battery is at seventy-five percent.",
            0,
            &output,
            &|| false,
        )
        .unwrap();
        assert!(!duration.is_zero() && duration < Duration::from_secs(10));
        println!(
            "Pocket TTS verify {:?}, audio {:?}, synthesis wall {:?}",
            verify,
            duration,
            started.elapsed()
        );
        assert!(
            synthesize_wav(&bundle, "Another message.", 0, &output, &|| false).is_err(),
            "cannot overwrite an existing WAV"
        );
    }
}

#[path = "pocket_tts/resident.rs"]
mod resident;
pub use resident::{Resident, ResidentTiming};
