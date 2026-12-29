//! On-demand local-AI store: directory resolution, verified downloads, safe extraction,
//! install status, uninstall, and the persisted enable flag.

use crate::catalog::{self, Component, ComponentKind, SpeechModel, VisionModel, VisionBackend};
pub use crate::speech_acceleration::SpeechAcceleration;
use rune_update::model::Checksum;
use rune_update::transport::{HttpRequest, Transport, UreqTransport, copy_verified};
use serde_json::{Value, json};
use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const USER_AGENT: &str = concat!("dewpoint-ai/", env!("CARGO_PKG_VERSION"));
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(1800);
const CONFIG_FILE: &str = "config.json";
const MANIFEST_FILE: &str = "installed.json";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub speech_enabled: bool,
    pub vision_enabled: bool,
    pub speech_model: SpeechModel,
    pub speech_acceleration: SpeechAcceleration,
    pub vision_model: VisionModel,
    pub vision_backend: VisionBackend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature { Speech, Vision }
impl Feature {
    pub fn ids(self) -> &'static [&'static str] {
        match self { Self::Speech => SpeechModel::TinyFast.required_ids(), Self::Vision => VisionModel::CompactExperimental.required_ids() }
    }
    pub fn ids_for(self, speech_model: SpeechModel, vision_model: VisionModel, backend: VisionBackend) -> &'static [&'static str] {
        match self {
            Self::Speech => speech_model.required_ids(),
            Self::Vision => vision_model.required_ids_for(backend),
        }
    }
    pub fn label(self) -> &'static str { match self { Self::Speech => "AI speech", Self::Vision => "AI vision" } }
    pub fn download_bytes(self) -> u64 { self.ids().iter().filter_map(|id| catalog::component(id)).map(|c| c.size).sum() }
    pub fn disk_bytes(self) -> u64 { self.ids().iter().filter_map(|id| catalog::component(id)).map(component_disk_bytes).sum() }
}

pub fn ai_dir() -> PathBuf {
    resolve_ai_dir(std::env::var_os("DEWPOINT_AI_DIR"), std::env::var_os("LOCALAPPDATA"))
}

pub fn resolve_ai_dir(override_dir: Option<OsString>, local_appdata: Option<OsString>) -> PathBuf {
    if let Some(dir) = override_dir.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(local) = local_appdata.filter(|v| !v.is_empty()) {
        return PathBuf::from(local).join("Dewpoint").join("ai");
    }
    std::env::temp_dir().join("dewpoint").join("ai")
}

// The legacy catalog/default stays Tiny so old configs with an absent or
// invalid tier retain their previous interpretation. Only a pristine AI store
// gets the new desktop recommendation; any existing artifact is legacy evidence.
fn pristine_ai_store(dir: &Path) -> bool {
    match fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

fn fresh_config() -> Config {
    Config {
        speech_model: if cfg!(all(windows, target_arch = "x86_64")) {
            SpeechModel::BaseBalanced
        } else {
            SpeechModel::TinyFast
        },
        ..Config::default()
    }
}

pub fn load_config_in(dir: &Path) -> Config {
    let text = match fs::read_to_string(dir.join(CONFIG_FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound && pristine_ai_store(dir) => return fresh_config(),
        Err(_) => return Config::default(),
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Config::default();
    };
    let speech_enabled = value.get("speech_enabled").and_then(Value::as_bool).unwrap_or(false);
    let backend = value.get("vision_backend").and_then(Value::as_str).map(VisionBackend::from_id).unwrap_or(Some(VisionBackend::Cpu));
    Config { enabled: value.get("enabled").and_then(Value::as_bool).unwrap_or(false), speech_enabled,
        vision_enabled: speech_enabled && backend.is_some() && value.get("vision_enabled").and_then(Value::as_bool).unwrap_or(false),
        speech_model: value.get("speech_model").and_then(Value::as_str).and_then(SpeechModel::from_id).unwrap_or_default(),
        speech_acceleration: SpeechAcceleration::from_saved(value.get("speech_acceleration")),
        vision_model: value.get("vision_model").and_then(Value::as_str).and_then(VisionModel::from_id).unwrap_or_default(), vision_backend: backend.unwrap_or_default() }
}

pub fn save_config_in(dir: &Path, config: &Config) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    write_atomic(&dir.join(CONFIG_FILE), config_json(config).as_bytes())
}

fn config_json(config: &Config) -> String {
    json!({ "enabled": config.enabled, "speech_enabled": config.speech_enabled, "vision_enabled": config.speech_enabled && config.vision_enabled, "speech_model": config.speech_model.id(), "speech_acceleration": config.speech_acceleration.id(), "vision_model": config.vision_model.id(), "vision_backend": config.vision_backend.id() }).to_string()
}

// An explicit installer may create model/runtime files before enabling speech.
// Pin the pristine recommendation first so a partial or cancelled setup cannot
// be mistaken for legacy assets on subsequent status refreshes. Never write it
// during passive inspection, and never replace a pre-existing configuration.
fn pin_pristine_config_before_install(dir: &Path) -> Result<(), String> {
    if pristine_ai_store(dir) {
        let config = fresh_config();
        let body = config_json(&config);
        // Publish the already-written and synced staging file only if the
        // destination is still absent (e.g. a concurrent CLI preference save).
        write_atomic_with(&dir.join(CONFIG_FILE), body.as_bytes(), |tmp, target| {
            fs::hard_link(tmp, target)?;
            let _ = fs::remove_file(tmp);
            Ok(())
        })?;
    }
    Ok(())
}

pub fn set_enabled_in(dir: &Path, enabled: bool) -> Result<Config, String> {
    let mut config = load_config_in(dir);
    config.enabled = enabled;
    save_config_in(dir, &config)?;
    Ok(config)
}

pub fn set_feature_enabled_in(dir: &Path, feature: Feature, enabled: bool) -> Result<Config, String> {
    let mut config = load_config_in(dir);
    let status = status_in(dir);
    config.choose_feature(feature, enabled, status.feature_ready(Feature::Speech), status.feature_ready(Feature::Vision))?;
    save_config_in(dir, &config)?;
    Ok(config)
}

/// Only select an already-installed tier. Explicit separate installation keeps
/// the previous working selection intact if a download is cancelled or fails.
pub fn set_speech_model_in(dir: &Path, model: SpeechModel) -> Result<Config, String> {
    let mut config = load_config_in(dir);
    if !status_in(dir).speech_model_ready(model) { return Err("Install this speech tier before selecting it.".into()); }
    config.speech_model = model;
    save_config_in(dir, &config)?;
    Ok(config)
}

/// Save a future explicit voice-start preference without opening any service.
pub fn set_speech_acceleration_in(dir: &Path, acceleration: SpeechAcceleration) -> Result<Config, String> {
    let mut config = load_config_in(dir);
    config.speech_acceleration = acceleration;
    save_config_in(dir, &config)?;
    Ok(config)
}
/// Explicit requests use the selected local model path; never substitute Tiny
/// when the chosen model is missing or corrupt.
pub fn selected_speech_model_path(dir: &Path) -> PathBuf {
    let model = load_config_in(dir).speech_model;
    dir.join(model.model_dest())
}
pub fn set_vision_model_in(dir: &Path, model: VisionModel) -> Result<Config, String> {
    let mut config = load_config_in(dir);
    if !status_in(dir).vision_model_ready(model) { return Err("Install this complete vision tier before selecting it.".into()); }
    config.vision_model = model;
    save_config_in(dir, &config)?;
    Ok(config)
}

pub fn set_vision_backend_in(dir: &Path, backend: VisionBackend) -> Result<Config, String> {
    let mut config = load_config_in(dir);
    if !status_in(dir).vision_backend_ready(backend) { return Err("Install the selected vision runtime before switching.".into()); }
    config.vision_backend = backend;
    save_config_in(dir, &config)?;
    Ok(config)
}

impl Config {
fn choose_feature(&mut self, feature: Feature, enabled: bool, speech_ready: bool, vision_ready: bool) -> Result<(), String> {
    if enabled && !match feature { Feature::Speech => speech_ready, Feature::Vision => vision_ready } { return Err("Install the selected AI components first.".into()); }
    match feature {
        Feature::Speech => { self.speech_enabled = enabled; if !enabled { self.vision_enabled = false; } }
        Feature::Vision => {
            if enabled && (!self.speech_enabled || !speech_ready) { return Err("Enable installed AI speech before enabling AI vision.".into()); }
            self.vision_enabled = enabled;
        }
    }
    Ok(())
}
}

pub fn enabled() -> bool {
    load_config_in(&ai_dir()).enabled
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallState {
    NotInstalled,
    Partial,
    Installed,
}

impl InstallState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotInstalled => "not-installed",
            Self::Partial => "partial",
            Self::Installed => "installed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentStatus {
    pub id: &'static str,
    pub label: &'static str,
    pub ok: bool,
    pub detail: String,
    pub download_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub dir: PathBuf,
    pub state: InstallState,
    pub enabled: bool,
    pub speech_enabled: bool,
    pub vision_enabled: bool,
    pub speech_model: SpeechModel,
    pub speech_acceleration: SpeechAcceleration,
    pub vision_model: VisionModel,
    pub vision_backend: VisionBackend,
    pub components: Vec<ComponentStatus>,
    pub download_bytes_total: u64,
    pub missing_bytes: u64,
    pub installed_bytes: u64,
    pub ok_count: usize,
}

impl Status {
    pub fn whisper_ready(&self) -> bool {
        self.feature_ready(Feature::Speech)
    }
    pub fn vision_ready(&self) -> bool {
        self.feature_ready(Feature::Vision)
    }
    pub fn feature_ready(&self, feature: Feature) -> bool { feature.ids_for(self.speech_model, self.vision_model, self.vision_backend).iter().all(|id| self.components.iter().any(|c| c.id == *id && c.ok)) }
    pub fn speech_model_ready(&self, model: SpeechModel) -> bool { model.required_ids().iter().all(|id| self.components.iter().any(|c| c.id == *id && c.ok)) }
    pub fn vision_model_ready(&self, model: VisionModel) -> bool { model.pair_ids().iter().all(|id| self.components.iter().any(|c| c.id == *id && c.ok)) }
    pub fn vision_model_missing_bytes(&self, model: VisionModel) -> u64 { model.pair_ids().iter().filter(|id| !self.components.iter().any(|c| c.id == **id && c.ok)).filter_map(|id| catalog::component(id)).map(|c| c.size).sum() }
    pub fn vision_backend_ready(&self, backend: VisionBackend) -> bool { self.components.iter().any(|c| c.id == backend.runtime_id() && c.ok) }
    pub fn vision_backend_missing_bytes(&self, backend: VisionBackend) -> u64 { if self.vision_backend_ready(backend) { 0 } else { catalog::component(backend.runtime_id()).map_or(0, |c| c.size) } }
    pub fn speech_model_missing_bytes(&self, model: SpeechModel) -> u64 { model.required_ids().iter().filter(|id| !self.components.iter().any(|c| c.id == **id && c.ok)).filter_map(|id| catalog::component(id)).map(|c| c.size).sum() }
    pub fn feature_download_bytes(&self, feature: Feature) -> u64 { feature.ids_for(self.speech_model, self.vision_model, self.vision_backend).iter().filter_map(|id| catalog::component(id)).map(|c| c.size).sum() }
    pub fn feature_disk_bytes(&self, feature: Feature) -> u64 { feature.ids_for(self.speech_model, self.vision_model, self.vision_backend).iter().filter_map(|id| catalog::component(id)).map(component_disk_bytes).sum() }
    pub fn feature_enabled(&self, feature: Feature) -> bool { match feature { Feature::Speech => self.speech_enabled, Feature::Vision => self.speech_enabled && self.vision_enabled } }
    pub fn feature_available(&self, feature: Feature) -> bool { self.feature_enabled(feature) && self.feature_ready(feature) && (feature == Feature::Speech || self.feature_ready(Feature::Speech)) }
    pub fn feature_missing_bytes(&self, feature: Feature) -> u64 { feature.ids_for(self.speech_model, self.vision_model, self.vision_backend).iter().filter(|id| !self.components.iter().any(|c| c.id == **id && c.ok)).filter_map(|id| catalog::component(id)).map(|c| c.size).sum() }
}

pub fn status() -> Status {
    status_in(&ai_dir())
}

pub fn status_in(dir: &Path) -> Status {
    let manifest = load_manifest(dir);
    let config = load_config_in(dir);
    let selected = |id: &str| [Feature::Speech, Feature::Vision].into_iter().any(|f| f.ids_for(config.speech_model, config.vision_model, config.vision_backend).contains(&id));
    let mut components = Vec::with_capacity(catalog::all_components().count());
    let mut ok_count = 0;
    let mut missing_bytes = 0u64;
    let mut any_present = manifest
        .get("components")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let mut installed_bytes = 0u64;
    let mut selected_ready = 0usize;
    for comp in catalog::all_components() {
        let (ok, detail) = component_state(dir, comp, &manifest);
        if dir.join(comp.dest).exists() {
            any_present = true;
        }
        if ok {
            ok_count += 1;
            installed_bytes = installed_bytes.saturating_add(component_disk_bytes(comp));
            if selected(comp.id) { selected_ready += 1; }
        } else if selected(comp.id) {
            missing_bytes = missing_bytes.saturating_add(comp.size);
        }
        components.push(ComponentStatus {
            id: comp.id,
            label: comp.label,
            ok,
            detail,
            download_bytes: comp.size,
        });
    }
    let state = if selected_ready == Feature::Speech.ids_for(config.speech_model, config.vision_model, config.vision_backend).len() + Feature::Vision.ids_for(config.speech_model, config.vision_model, config.vision_backend).len() {
        InstallState::Installed
    } else if any_present {
        InstallState::Partial
    } else {
        InstallState::NotInstalled
    };
    Status {
        dir: dir.to_path_buf(),
        state,
        enabled: config.enabled,
        speech_enabled: config.speech_enabled,
        vision_enabled: config.vision_enabled,
        speech_model: config.speech_model,
        speech_acceleration: config.speech_acceleration,
        vision_model: config.vision_model,
        vision_backend: config.vision_backend,
        components,
        download_bytes_total: catalog::all_components().filter(|c| selected(c.id)).map(|c| c.size).sum(),
        missing_bytes,
        installed_bytes,
        ok_count,
    }
}

fn component_disk_bytes(comp: &Component) -> u64 {
    match comp.kind {
        ComponentKind::Model => comp.size,
        ComponentKind::Runtime => comp.members.iter().map(|m| m.installed_size).sum(),
    }
}

fn component_state(dir: &Path, comp: &Component, manifest: &Value) -> (bool, String) {
    let Some(entry) = manifest.get("components").and_then(|c| c.get(comp.id)) else {
        return (false, "not installed".into());
    };
    if entry.get("sha256").and_then(Value::as_str) != Some(comp.sha256) {
        return (false, "installed from a different build".into());
    }
    match comp.kind {
        ComponentKind::Model => {
            let path = dir.join(comp.dest);
            match fs::metadata(&path) {
                Ok(m) if m.is_file() && m.len() == comp.size => (true, "installed".into()),
                Ok(m) if m.is_file() => (false, format!("size mismatch ({} of {} bytes)", m.len(), comp.size)),
                _ => (false, "file missing".into()),
            }
        }
        ComponentKind::Runtime => {
            let base = dir.join(comp.dest);
            for member in comp.members {
                let path = base.join(member.installed_name);
                match fs::metadata(&path) {
                    Ok(m) if m.is_file() && m.len() == member.installed_size => {}
                    Ok(m) if m.is_file() => {
                        return (false, format!("{} has wrong size ({} bytes)", member.installed_name, m.len()));
                    }
                    _ => return (false, format!("{} is missing", member.installed_name)),
                }
            }
            (true, "installed".into())
        }
    }
}

/// Held by the explicitly started live local speech worker. On Windows these
/// verified read handles deny write/delete sharing on the exact files until the
/// worker is released, so the app need not hash every utterance again.
pub struct VerifiedWhisperFiles {
    _files: Vec<File>,
}

fn plain_whisper_metadata(path: &Path) -> Result<fs::Metadata, String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| "Whisper file or directory missing. Reinstall it.")?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 { return Err("Unexpected linked Whisper file. Reinstall the pinned component.".into()); }
    }
    if metadata.file_type().is_symlink() { return Err("Unexpected linked Whisper file. Reinstall the pinned component.".into()); }
    Ok(metadata)
}

fn verified_whisper_file(path: &Path, size: u64, sha256: &str, cancel: &dyn Fn() -> bool) -> Result<File, String> {
    if cancel() { return Err("Local AI request cancelled.".into()); }
    if !plain_whisper_metadata(path)?.is_file() { return Err("Whisper component is not a regular file.".into()); }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ: other readers (including the decoder) are allowed;
        // a writer/deleter must wait until this owned live worker is released.
        options.share_mode(1);
    }
    let mut file = options.open(path).map_err(|_| "Cannot open the pinned Whisper component for verification.")?;
    if file.metadata().map_err(|_| "Cannot inspect Whisper component.")?.len() != size {
        return Err("Whisper component size mismatch. Reinstall it.".into());
    }
    let checksum = Checksum::from_hex_sha256(sha256).map_err(|_| "Invalid Whisper component pin.")?;
    let cancelled = Cell::new(false);
    let mut reader = CancelReader { inner: &mut file, cancel, cancelled: &cancelled };
    copy_verified(&mut reader, &mut io::sink(), size, checksum, |_, _| {}).map_err(|_| {
        if cancelled.get() || cancel() { "Local AI request cancelled.".into() }
        else { format!("Whisper component {} failed verification. Reinstall it.", path.file_name().unwrap_or_default().to_string_lossy()) }
    })?;
    Ok(file)
}

/// Explicit local speech activation gate. Never downloads, opens a microphone,
/// or changes the selected model. Verify all required runtime files plus the
/// selected model's independent catalog SHA-256; reject unexpected DLLs.
/// Keeping these file handles is a local update lock, not a sandbox for
/// hostile modification of parent directory paths.
pub fn verify_whisper_runtime_and_model(dir: &Path, model: SpeechModel, cancel: &dyn Fn() -> bool) -> Result<VerifiedWhisperFiles, String> {
    let runtime = catalog::component(catalog::WHISPER_RUNTIME).ok_or("Whisper runtime pin missing.")?;
    let model = catalog::component(model.model_id()).ok_or("Whisper model pin missing.")?;
    let base = dir.join(runtime.dest);
    if !plain_whisper_metadata(&base)?.is_dir() { return Err("Whisper runtime is not a regular directory.".into()); }
    let mut seen = 0;
    for entry in fs::read_dir(&base).map_err(|_| "Cannot list Whisper runtime files.")? {
        if cancel() { return Err("Local AI request cancelled.".into()); }
        let entry = entry.map_err(|_| "Cannot inspect Whisper runtime file.")?;
        if !runtime.members.iter().any(|m| entry.file_name() == std::ffi::OsStr::new(m.installed_name))
            || !plain_whisper_metadata(&entry.path())?.is_file() {
            return Err("Unexpected Whisper runtime file. Reinstall the pinned runtime.".into());
        }
        seen += 1;
    }
    if seen != runtime.members.len() { return Err("Whisper runtime is incomplete. Reinstall it.".into()); }
    let mut files = Vec::with_capacity(seen + 1);
    for member in runtime.members {
        let (_, hash) = catalog::WHISPER_MEMBER_HASHES.iter().find(|(name, _)| *name == member.installed_name)
            .ok_or("Whisper runtime member pin missing.")?;
        files.push(verified_whisper_file(&base.join(member.installed_name), member.installed_size, hash, cancel)?);
    }
    files.push(verified_whisper_file(&dir.join(model.dest), model.size, model.sha256, cancel)?);
    Ok(VerifiedWhisperFiles { _files: files })
}

/// Optional, separately built b5907 Vulkan runtime. The distribution must be
/// explicitly supplied/installed as a complete bundle; no downloads or fallback.
pub fn whisper_vulkan_runtime_dir(dir: &Path) -> PathBuf { dir.join("bin").join("whisper-vulkan") }

const WHISPER_VULKAN_PINS: &[(&str, u64, &str)] = &[
    ("dewpoint-whisper-vk-witness.dll", 14848, "2cfd82f738577d18de6542cd9ad79299f5c70fa83c0fef6cf0731541e46ab59f"),
    ("ggml-base.dll", 731136, "2e7f0bdbcb498b3f793e04e7ee56261f628ce20dd23557e4a31c4411459edf6e"),
    ("ggml-cpu-alderlake.dll", 1021440, "5d1c896c63a52784c8a90a11f70029e0cd23188d93248f939a23308b89920726"),
    ("ggml-cpu-cannonlake.dll", 1064960, "428407a1c4b8fee3d1e8cd08116a6b637c6cab14c54202e913bb0a284e7f26ac"),
    ("ggml-cpu-cascadelake.dll", 1069568, "1a714e792f2dd75bbb4cb49cc3db6d5736423540294a2543e39c627439618a62"),
    ("ggml-cpu-haswell.dll", 1022464, "4c9b8e2ca5cf1e2e4c8d95519a4cb43147cedaa57903d57d38433dc26eed5977"),
    ("ggml-cpu-icelake.dll", 1069568, "86ccafc096574d1a61d40a171637eae5664bfd56f175275a820151545e4c6e98"),
    ("ggml-cpu-sandybridge.dll", 1051648, "3a979658374c053e22a3dd5ee150c1f17d2c7d5633aeee8bd251751cf587be2b"),
    ("ggml-cpu-skylakex.dll", 1064960, "d28cf96f68527d89431149a9c0f8812bc8d43dbe423293e869e1f75c0366fceb"),
    ("ggml-cpu-sse42.dll", 854528, "53b0747864a7944fab2624a8bb16cbaa6258c55b623bc2e1b36b99bd69959b3e"),
    ("ggml-cpu-x64.dll", 859648, "a7a10f74d0c053a1f35fb161d37d334822a46a86f1e69bd2d939739027063d38"),
    ("ggml-vulkan.dll", 42118144, "cbcbf3172bac93e648976feb9568eeb0633f0665efe2f1ed9141a3240ce0ec5b"),
    ("ggml.dll", 62464, "348ad16487803ea747c6bea6e771e570255011edf129602b08409b9823cbf40f"),
    ("LICENSE.txt", 1099, "bcd8ec749126d45cb06737d0690295d73df4b6e7e194205bcf91190368f27285"),
    ("prewarm.pcm16", 62240, "728f4517a1a71f8a615b62774b94b0e2b52cd65c27c8f83e82c3cc30e20ef1eb"),
    ("whisper-cli.exe", 500736, "0386bdd636e0a9134381cde977cebe1851619071dafde856c9509414c6a553c2"),
    ("whisper.dll", 1315840, "58d60393ffaa3e973646925b268ff9f3cd7119a39b0bc13c84b01ec9ac12b9d6"),
];

/// Hold file locks across worker lifetime exactly as for the CPU runtime.
pub fn verify_whisper_vulkan_runtime_and_model(dir: &Path, model: SpeechModel, cancel: &dyn Fn() -> bool) -> Result<VerifiedWhisperFiles, String> {
    if model == SpeechModel::SmallAccuracy { return Err("Only qualified Whisper Tiny and Base currently support experimental Vulkan.".into()); }
    let component = catalog::component(model.model_id()).ok_or("Whisper model pin missing.")?;
    let base = whisper_vulkan_runtime_dir(dir);
    if !plain_whisper_metadata(&base)?.is_dir() { return Err("Vulkan speech runtime is not a regular directory.".into()); }
    let mut seen = 0;
    for entry in fs::read_dir(&base).map_err(|_| "Cannot list Vulkan speech runtime.")? {
        if cancel() { return Err("Local AI request cancelled.".into()); }
        let entry = entry.map_err(|_| "Cannot inspect Vulkan speech runtime.")?;
        if !WHISPER_VULKAN_PINS.iter().any(|(name, _, _)| entry.file_name() == std::ffi::OsStr::new(name)) || !plain_whisper_metadata(&entry.path())?.is_file() {
            return Err("Unexpected Vulkan speech runtime file.".into());
        }
        seen += 1;
    }
    if seen != WHISPER_VULKAN_PINS.len() { return Err("Vulkan speech runtime incomplete.".into()); }
    let mut files = Vec::with_capacity(seen + 1);
    for (name, size, sha) in WHISPER_VULKAN_PINS { files.push(verified_whisper_file(&base.join(name), *size, sha, cancel)?); }
    files.push(verified_whisper_file(&dir.join(component.dest), component.size, component.sha256, cancel)?);
    Ok(VerifiedWhisperFiles { _files: files })
}

/// Verify the complete Vulkan executable/DLL set from immutable member pins
/// immediately before device discovery and inference. No automatic repair or
/// CPU substitution; changed or extra members require explicit reinstallation.
pub(crate) fn verify_vulkan_runtime(dir: &Path, cancel: &dyn Fn() -> bool) -> Result<(), String> {
    let component = catalog::component(catalog::VISION_VULKAN_RUNTIME).ok_or("Vulkan catalog entry missing.")?;
    let base = dir.join(component.dest);
    if !fs::symlink_metadata(&base).map(|m| m.file_type().is_dir()).unwrap_or(false) {
        return Err("Vulkan runtime directory missing or not a regular directory.".into());
    }
    let entries = fs::read_dir(&base).map_err(|_| "Vulkan runtime is missing. Install it in Local AI settings.")?;
    let mut seen = 0;
    for entry in entries {
        let entry = entry.map_err(|_| "Reading Vulkan runtime directory failed.")?;
        let name = entry.file_name();
        let expected = component.members.iter().any(|m| name == std::ffi::OsStr::new(m.installed_name));
        let regular = entry.file_type().map_err(|_| "Reading Vulkan runtime entry failed.")?.is_file();
        if !expected || !regular { return Err("Unexpected Vulkan runtime file. Reinstall the pinned runtime.".into()); }
        seen += 1;
    }
    if seen != component.members.len() { return Err("Vulkan runtime is incomplete. Reinstall it.".into()); }
    for member in component.members {
        if cancel() { return Err("Local AI request cancelled.".into()); }
        let (_, hash) = catalog::VULKAN_MEMBER_HASHES.iter().find(|(name, _)| *name == member.installed_name).ok_or("Vulkan runtime member hash missing.")?;
        let checksum = Checksum::from_hex_sha256(hash).map_err(|_| "Invalid Vulkan runtime checksum.")?;
        let mut file = File::open(base.join(member.installed_name)).map_err(|_| "Vulkan runtime file missing.")?;
        let cancelled = Cell::new(false);
        let mut reader = CancelReader { inner: &mut file, cancel, cancelled: &cancelled };
        copy_verified(&mut reader, &mut io::sink(), member.installed_size, checksum, |_, _| {}).map_err(|_| if cancelled.get() { "Local AI request cancelled.".to_owned() } else { format!("Vulkan runtime member {} failed verification. Reinstall it.", member.installed_name) })?;
    }
    Ok(())
}

fn load_manifest(dir: &Path) -> Value {
    fs::read_to_string(dir.join(MANIFEST_FILE))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        // Valid JSON is not necessarily a valid manifest. A malformed
        // components map is treated as unverified, never as installed.
        .filter(|value| value.get("components").and_then(Value::as_object).is_some())
        .unwrap_or_else(|| json!({ "version": 1, "components": {} }))
}

fn save_manifest(dir: &Path, manifest: &Value) -> Result<(), String> {
    write_atomic(&dir.join(MANIFEST_FILE), manifest.to_string().as_bytes())
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    write_atomic_with(dest, bytes, |tmp, target| fs::rename(tmp, target))
}

/// The staged file is created next to the destination so rename remains
/// same-volume. Never unlink an existing configuration first: if replacement
/// fails, readers must still see the last committed data.
fn write_atomic_with(
    dest: &Path, bytes: &[u8],
    replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NONCE: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    let (tmp, mut file) = (0..64).find_map(|_| {
        let tmp = dest.with_extension(format!("tmp-{}-{}", std::process::id(), NONCE.fetch_add(1, Ordering::Relaxed)));
        match fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => Some(Ok((tmp, file))),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
            Err(e) => Some(Err(format!("creating {}: {e}", tmp.display()))),
        }
    }).unwrap_or_else(|| Err("Could not reserve local AI save staging file.".into()))?;
    let staged = file.write_all(bytes).and_then(|()| file.sync_all());
    // Windows must close the staging handle before attempting replacement.
    drop(file);
    let result = staged.map_err(|e| format!("writing {}: {e}", tmp.display()))
        .and_then(|()| replace(&tmp, dest).map_err(|e| format!("replacing {}: {e}", dest.display())));
    if result.is_err() { let _ = fs::remove_file(&tmp); }
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallPhase {
    Connecting,
    Downloading,
    Extracting,
    Placing,
    Done,
}

impl InstallPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Downloading => "downloading",
            Self::Extracting => "extracting",
            Self::Placing => "placing",
            Self::Done => "done",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstallProgress {
    pub component_index: usize,
    pub component_count: usize,
    pub component_id: &'static str,
    pub label: &'static str,
    pub phase: InstallPhase,
    pub component_done: u64,
    pub component_total: u64,
    pub overall_done: u64,
    pub overall_total: u64,
}

impl InstallProgress {
    pub fn percent(&self) -> u8 {
        if self.overall_total == 0 {
            return 100;
        }
        ((self.overall_done.min(self.overall_total) as f64 / self.overall_total as f64) * 100.0).round() as u8
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("installation cancelled"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for InstallError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallReport {
    pub dir: PathBuf,
    pub installed: Vec<&'static str>,
    pub skipped: Vec<&'static str>,
    pub downloaded_bytes: u64,
    pub installed_bytes: u64,
}

pub fn install(
    progress: &mut dyn FnMut(&InstallProgress),
    cancel: &dyn Fn() -> bool,
) -> Result<InstallReport, InstallError> {
    install_in(&ai_dir(), progress, cancel)
}

pub fn install_in(
    dir: &Path,
    progress: &mut dyn FnMut(&InstallProgress),
    cancel: &dyn Fn() -> bool,
) -> Result<InstallReport, InstallError> {
    install_selected_in(dir, None, None, None, progress, cancel)
}

pub fn install_feature_in(dir: &Path, feature: Feature, progress: &mut dyn FnMut(&InstallProgress), cancel: &dyn Fn() -> bool) -> Result<InstallReport, InstallError> {
    install_selected_in(dir, Some(feature), None, None, progress, cancel)
}

pub fn install_speech_model_in(dir: &Path, model: SpeechModel, progress: &mut dyn FnMut(&InstallProgress), cancel: &dyn Fn() -> bool) -> Result<InstallReport, InstallError> {
    install_selected_in(dir, Some(Feature::Speech), Some(model), None, progress, cancel)
}

pub fn install_vision_model_in(dir: &Path, model: VisionModel, progress: &mut dyn FnMut(&InstallProgress), cancel: &dyn Fn() -> bool) -> Result<InstallReport, InstallError> {
    install_ids_in(dir, model.pair_ids(), progress, cancel)
}

pub fn install_vision_backend_in(dir: &Path, backend: VisionBackend, progress: &mut dyn FnMut(&InstallProgress), cancel: &dyn Fn() -> bool) -> Result<InstallReport, InstallError> {
    if cancel() { return Err(InstallError::Cancelled); }
    // Explicit owner install/repair may replace a same-sized corrupted member;
    // do not make hash verification part of frequent passive status refresh.
    let force = backend == VisionBackend::Vulkan && verify_vulkan_runtime(dir, cancel).is_err();
    if cancel() { return Err(InstallError::Cancelled); }
    install_ids_in_with_force(dir, &[backend.runtime_id()], force, progress, cancel)
}

fn install_selected_in(dir: &Path, feature: Option<Feature>, model_override: Option<SpeechModel>, vision_override: Option<VisionModel>, progress: &mut dyn FnMut(&InstallProgress), cancel: &dyn Fn() -> bool) -> Result<InstallReport, InstallError> {
    let config = load_config_in(dir);
    let speech_model = model_override.unwrap_or(config.speech_model);
    let vision_model = vision_override.unwrap_or(config.vision_model);
    let ids: Vec<_> = [Feature::Speech, Feature::Vision].into_iter().filter(|f| feature.is_none_or(|only| only == *f)).flat_map(|f| f.ids_for(speech_model, vision_model, config.vision_backend).iter().copied()).collect();
    install_ids_in(dir, &ids, progress, cancel)
}

fn install_ids_in(dir: &Path, ids: &[&str], progress: &mut dyn FnMut(&InstallProgress), cancel: &dyn Fn() -> bool) -> Result<InstallReport, InstallError> {
    install_ids_in_with_force(dir, ids, false, progress, cancel)
}

fn install_ids_in_with_force(dir: &Path, ids: &[&str], force: bool, progress: &mut dyn FnMut(&InstallProgress), cancel: &dyn Fn() -> bool) -> Result<InstallReport, InstallError> {
    let status = status_in(dir);
    let selected = |c: &&Component| ids.contains(&c.id);
    let selected_total = catalog::all_components().filter(selected).map(|c| c.size).sum();
    let pending: Vec<&'static Component> = catalog::all_components()
        .filter(selected)
        .filter(|c| force || !status.components.iter().any(|s| s.id == c.id && s.ok))
        .collect();
    let skipped: Vec<&'static str> = catalog::all_components()
        .filter(selected)
        .filter(|c| !force && status.components.iter().any(|s| s.id == c.id && s.ok))
        .map(|c| c.id)
        .collect();
    if pending.is_empty() {
        let done = InstallProgress {
            component_index: skipped.len(),
            component_count: skipped.len(),
            component_id: "",
            label: "Local AI",
            phase: InstallPhase::Done,
            component_done: 0,
            component_total: 0,
            overall_done: selected_total,
            overall_total: selected_total,
        };
        progress(&done);
        return Ok(InstallReport {
            dir: dir.to_path_buf(),
            installed: Vec::new(),
            skipped,
            downloaded_bytes: 0,
            installed_bytes: status.installed_bytes,
        });
    }
    if cancel() { return Err(InstallError::Cancelled); }
    pin_pristine_config_before_install(dir).map_err(InstallError::Failed)?;
    let overall_total: u64 = pending.iter().map(|c| c.size).sum();
    fs::create_dir_all(dir).map_err(|e| InstallError::Failed(format!("creating {}: {e}", dir.display())))?;
    let tmp = InstallScratch::new(dir).map_err(InstallError::Failed)?;
    let result = install_pending(dir, &tmp.path, &pending, overall_total, progress, cancel).map(|mut report| { report.skipped = skipped; report });
    result
}

struct InstallScratch { path: PathBuf, root: PathBuf }
impl InstallScratch {
    fn new(dir: &Path) -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NONCE: AtomicU64 = AtomicU64::new(0);
        let root = dir.join("tmp");
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        for _ in 0..64 {
            let path = root.join(format!("install-{}-{}", std::process::id(), NONCE.fetch_add(1, Ordering::Relaxed)));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path, root }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("Could not reserve isolated install scratch.".into())
    }
}
impl Drop for InstallScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
        let _ = fs::remove_dir(&self.root);
    }
}

fn install_pending(
    dir: &Path,
    tmp: &Path,
    pending: &[&'static Component],
    overall_total: u64,
    progress: &mut dyn FnMut(&InstallProgress),
    cancel: &dyn Fn() -> bool,
) -> Result<InstallReport, InstallError> {
    let mut manifest = load_manifest(dir);
    let mut overall_base = 0u64;
    let mut downloaded = 0u64;
    let transport = UreqTransport::new();
    let mut installed = Vec::new();
    for (index, comp) in pending.iter().enumerate() {
        if cancel() {
            return Err(InstallError::Cancelled);
        }
        let emit = |progress: &mut dyn FnMut(&InstallProgress), phase: InstallPhase, done: u64, overall_done: u64| {
            progress(&InstallProgress {
                component_index: index + 1,
                component_count: pending.len(),
                component_id: comp.id,
                label: comp.label,
                phase,
                component_done: done,
                component_total: comp.size,
                overall_done: overall_done.min(overall_total),
                overall_total,
            });
        };
        emit(progress, InstallPhase::Connecting, 0, overall_base);
        let part = tmp.join(format!("{}.part", comp.id));
        let checksum = Checksum::from_hex_sha256(comp.sha256)
            .map_err(|e| InstallError::Failed(format!("{}: bad catalog checksum: {e}", comp.id)))?;
        let request = HttpRequest {
            url: comp.url.to_owned(),
            headers: vec![("User-Agent".to_owned(), USER_AGENT.to_owned())],
            timeout: Some(DOWNLOAD_TIMEOUT),
        };
        let response = transport
            .get(&request)
            .map_err(|e| InstallError::Failed(format!("downloading {}: {e}", comp.label)))?;
        if response.status != 200 {
            return Err(InstallError::Failed(format!("downloading {}: HTTP status {}", comp.label, response.status)));
        }
        let cancelled = Cell::new(false);
        let mut reader = CancelReader { inner: response.body, cancel, cancelled: &cancelled };
        let mut file = File::create(&part)
            .map_err(|e| InstallError::Failed(format!("creating {}: {e}", part.display())))?;
        let mut last_pct = -1i32;
        let copy_result = copy_verified(&mut reader, &mut file, comp.size, checksum, |done, _| {
            let overall_done = overall_base + done;
            let pct = if overall_total == 0 { 100 } else { ((overall_done.min(overall_total) as f64 / overall_total as f64) * 100.0) as i32 };
            if pct != last_pct {
                last_pct = pct;
                progress(&InstallProgress {
                    component_index: index + 1,
                    component_count: pending.len(),
                    component_id: comp.id,
                    label: comp.label,
                    phase: InstallPhase::Downloading,
                    component_done: done,
                    component_total: comp.size,
                    overall_done: overall_done.min(overall_total),
                    overall_total,
                });
            }
        });
        if let Err(e) = copy_result {
            let _ = file.sync_all();
            drop(file);
            let _ = fs::remove_file(&part);
            if cancelled.get() {
                return Err(InstallError::Cancelled);
            }
            return Err(InstallError::Failed(format!("{} failed verification: {e}", comp.label)));
        }
        drop(file);
        // Honour cancellation before modifying any installed component.
        // After placement starts, finish the matching manifest commit before
        // reporting cancellation, otherwise a verified component is orphaned.
        if cancel() { return Err(InstallError::Cancelled); }
        downloaded += comp.size;
        match comp.kind {
            ComponentKind::Model => {
                emit(progress, InstallPhase::Placing, comp.size, overall_base + comp.size);
                let dest = dir.join(comp.dest);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| InstallError::Failed(format!("creating {}: {e}", parent.display())))?;
                }
                // Replace the model in one filesystem operation; a failed
                // rename must not discard the previously installed model.
                fs::rename(&part, &dest)
                    .map_err(|e| InstallError::Failed(format!("placing {}: {e}", dest.display())))?;
            }
            ComponentKind::Runtime => {
                emit(progress, InstallPhase::Extracting, comp.size, overall_base + comp.size);
                extract_runtime(comp, &part, tmp, dir)?;
                let _ = fs::remove_file(&part);
            }
        }
        emit(progress, InstallPhase::Placing, comp.size, overall_base + comp.size);
        let components = manifest
            .get_mut("components")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| InstallError::Failed("Local AI manifest is invalid.".into()))?;
        components.insert(comp.id.to_owned(), json!({ "sha256": comp.sha256, "size": comp.size }));
        save_manifest(dir, &manifest).map_err(InstallError::Failed)?;
        overall_base += comp.size;
        installed.push(comp.id);
        if cancel() { return Err(InstallError::Cancelled); }
    }
    let done = InstallProgress {
        component_index: pending.len(),
        component_count: pending.len(),
        component_id: "",
        label: "Local AI",
        phase: InstallPhase::Done,
        component_done: 0,
        component_total: 0,
        overall_done: overall_total,
        overall_total,
    };
    progress(&done);
    let status = status_in(dir);
    Ok(InstallReport {
        dir: dir.to_path_buf(),
        installed,
        skipped: Vec::new(),
        downloaded_bytes: downloaded,
        installed_bytes: status.installed_bytes,
    })
}

struct CancelReader<'a, R> {
    inner: R,
    cancel: &'a dyn Fn() -> bool,
    cancelled: &'a Cell<bool>,
}

impl<R: Read> Read for CancelReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if (self.cancel)() {
            self.cancelled.set(true);
            return Err(io::Error::new(io::ErrorKind::Other, "cancelled"));
        }
        self.inner.read(buf)
    }
}

fn extract_runtime(comp: &Component, archive: &Path, tmp: &Path, dir: &Path) -> Result<(), InstallError> {
    let extract = tmp.join(format!("extract-{}", comp.id));
    let _ = fs::remove_dir_all(&extract);
    fs::create_dir_all(&extract)
        .map_err(|e| InstallError::Failed(format!("creating {}: {e}", extract.display())))?;
    run_tar(archive, &extract).map_err(|e| InstallError::Failed(format!("unpacking {}: {e}", comp.label)))?;
    let staging = dir.join("bin").join(format!(".staging-{}-{}", comp.id, std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)
        .map_err(|e| InstallError::Failed(format!("creating {}: {e}", staging.display())))?;
    for member in comp.members {
        let source = extract.join(member.archive_path);
        let meta = fs::symlink_metadata(&source).map_err(|_| {
            let _ = fs::remove_dir_all(&staging);
            InstallError::Failed(format!("{} is missing {}", comp.label, member.archive_path))
        })?;
        if !meta.is_file() || meta.len() != member.installed_size {
            let _ = fs::remove_dir_all(&staging);
            return Err(InstallError::Failed(format!(
                "{}: {} does not match the pinned archive contents",
                comp.label, member.installed_name
            )));
        }
        fs::copy(&source, staging.join(member.installed_name)).map_err(|e| {
            let _ = fs::remove_dir_all(&staging);
            InstallError::Failed(format!("copying {}: {e}", member.installed_name))
        })?;
    }
    let _ = fs::remove_dir_all(&extract);
    let dest = dir.join(comp.dest);
    if dest.exists() {
        fs::remove_dir_all(&dest).map_err(|e| {
            let _ = fs::remove_dir_all(&staging);
            InstallError::Failed(format!(
                "replacing {}: {e}. Close any running local AI helper and retry.",
                dest.display()
            ))
        })?;
    }
    fs::rename(&staging, &dest).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        InstallError::Failed(format!("placing {}: {e}", dest.display()))
    })
}

fn run_tar(archive: &Path, dest: &Path) -> Result<(), String> {
    let system_root = std::env::var_os("SystemRoot").filter(|v| !v.is_empty());
    let tar = system_root
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("tar.exe");
    let mut command = std::process::Command::new(&tar);
    command.arg("-xf").arg(archive).arg("-C").arg(dest);
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::null());
    command.stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|e| format!("running {}: {e}", tar.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!("tar.exe exited with {}: {}", output.status, stderr.trim()))
}

pub fn uninstall_in(dir: &Path) -> Result<(), String> {
    for sub in ["bin", "models", "tmp"] {
        let path = dir.join(sub);
        if path.exists() {
            fs::remove_dir_all(&path).map_err(|e| format!("removing {}: {e}", path.display()))?;
        }
    }
    let manifest = dir.join(MANIFEST_FILE);
    if manifest.exists() {
        fs::remove_file(&manifest).map_err(|e| format!("removing {}: {e}", manifest.display()))?;
    }
    save_config_in(dir, &Config::default())
}

pub fn uninstall() -> Result<(), String> {
    uninstall_in(&ai_dir())
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires an isolated verified Tiny model/runtime and synthetic PCM path"]
    fn pinned_whisper_files_remain_readable_by_real_decoder_during_live_guard() {
        use std::{fs, path::PathBuf};
        let dir = PathBuf::from(std::env::var_os("DEWPOINT_TEST_WHISPER_DIR").expect("isolated AI fixture"));
        let pcm = PathBuf::from(std::env::var_os("DEWPOINT_TEST_WHISPER_PCM").expect("synthetic PCM"));
        let bytes = fs::read(pcm).unwrap();
        assert!(bytes.len() % 2 == 0 && bytes.len() <= 16_000 * 2 * 8);
        let samples: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let tier = super::SpeechModel::TinyFast;
        let guard = super::verify_whisper_runtime_and_model(&dir, tier, &|| false).unwrap();
        let text = crate::speech::transcribe_pcm_for_model_cancellable_in(&dir, tier, &samples, 16_000, &|| false).unwrap();
        println!("synthetic guarded transcribe: {text}");
        assert!(text.to_ascii_lowercase().contains("puffco"));
        assert!(text.to_ascii_lowercase().contains("settings"));
        drop(guard);
    }

    #[test]
    fn local_whisper_verification_rejects_same_size_substitution_and_holds_file() {
        use std::fs;
        let root = std::env::temp_dir().join(format!("dewpoint-whisper-integrity-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _ = fs::remove_file(self.0.join("test.bin")); let _ = fs::remove_dir(&self.0); } }
        let _cleanup = Cleanup(root.clone());
        let path = root.join("test.bin");
        fs::write(&path, b"abc").unwrap();
        let pin = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let guard = super::verified_whisper_file(&path, 3, pin, &|| false).unwrap();
        #[cfg(windows)]
        assert!(fs::write(&path, b"abd").is_err(), "verified live files cannot be changed by another writer");
        drop(guard);
        fs::write(&path, b"abd").unwrap();
        assert!(super::verified_whisper_file(&path, 3, pin, &|| false).is_err());
        assert!(super::verified_whisper_file(&path, 3, pin, &|| true).is_err());
    }

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dewpoint-ai-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn failed_atomic_save_preserves_previous_commit_and_cleans_staging() {
        let dir = scratch("atomic-replace");
        let dest = dir.join(CONFIG_FILE);
        write_atomic(&dest, b"previous").unwrap();
        let error = write_atomic_with(&dest, b"new", |tmp, target| {
            // At the only replacement boundary the prior version must still
            // be visible and the new version must already be fully staged.
            assert_eq!(fs::read(target).unwrap(), b"previous");
            assert_eq!(fs::read(tmp).unwrap(), b"new");
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "fixture replacement denied"))
        }).unwrap_err();
        assert!(error.contains("fixture replacement denied"));
        assert_eq!(fs::read(&dest).unwrap(), b"previous");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        write_atomic(&dest, b"new").unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_manifest_shape_is_unverified_instead_of_panicking() {
        let dir = scratch("manifest-shape");
        for invalid in ["[]", "{}", r#"{"components":null}"#, r#"{"components":[]}"#] {
            fs::write(dir.join(MANIFEST_FILE), invalid).unwrap();
            let manifest = load_manifest(&dir);
            assert!(manifest["components"].as_object().unwrap().is_empty());
            assert_eq!(status_in(&dir).ok_count, 0);
        }
        let valid = json!({"version":1,"components":{"fixture":{"sha256":"fixture"}}});
        save_manifest(&dir, &valid).unwrap();
        assert_eq!(load_manifest(&dir), valid);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backend_selection_is_independent_and_no_cpu_fallback() {
        let dir = scratch("vision-backend");
        fs::write(dir.join(CONFIG_FILE), r#"{"speech_enabled":true,"vision_enabled":true}"#).unwrap();
        assert_eq!(load_config_in(&dir).vision_backend, VisionBackend::Cpu);
        assert!(set_vision_backend_in(&dir, VisionBackend::Vulkan).is_err());
        assert!(verify_vulkan_runtime(&dir, &|| false).is_err());
        let mut status = status_in(&dir);
        for c in &mut status.components { c.ok = SpeechModel::TinyFast.required_ids().contains(&c.id) || VisionModel::CompactExperimental.required_ids().contains(&c.id); }
        assert!(status.feature_available(Feature::Vision));
        status.vision_backend = VisionBackend::Vulkan;
        assert!(status.vision_model_ready(VisionModel::CompactExperimental));
        assert!(!status.feature_available(Feature::Vision));
        assert!(status.feature_available(Feature::Speech));
        status.components.iter_mut().find(|c| c.id == catalog::VISION_VULKAN_RUNTIME).unwrap().ok = true;
        assert!(status.feature_available(Feature::Vision));
        status.speech_enabled = false;
        assert!(!status.feature_available(Feature::Vision));
        assert_eq!(install_vision_backend_in(&dir, VisionBackend::Vulkan, &mut |_| {}, &|| true).unwrap_err(), InstallError::Cancelled);
        assert_eq!(load_config_in(&dir).vision_backend, VisionBackend::Cpu);
        fs::write(dir.join(CONFIG_FILE), r#"{"speech_enabled":true,"vision_enabled":true,"vision_backend":"invalid"}"#).unwrap();
        assert!(!load_config_in(&dir).vision_enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vision_tier_migration_pair_readiness_and_cancel_are_independent() {
        let dir = scratch("vision-tier");
        fs::write(dir.join(CONFIG_FILE), r#"{"speech_enabled":true,"vision_enabled":true}"#).unwrap();
        assert_eq!(load_config_in(&dir).vision_model, VisionModel::CompactExperimental);
        assert!(set_vision_model_in(&dir, VisionModel::DetailedExperimental).is_err());
        let mut status = status_in(&dir);
        for c in &mut status.components {
            c.ok = SpeechModel::TinyFast.required_ids().contains(&c.id) || VisionModel::CompactExperimental.required_ids().contains(&c.id);
        }
        assert!(status.feature_available(Feature::Vision));
        status.vision_model = VisionModel::DetailedExperimental;
        assert!(!status.feature_available(Feature::Vision));
        assert!(status.feature_available(Feature::Speech));
        assert_eq!(status.vision_model_missing_bytes(VisionModel::DetailedExperimental), 1_705_125_856);
        status.components.iter_mut().find(|c| c.id == catalog::VISION_DETAILED_MODEL).unwrap().ok = true;
        assert!(!status.feature_available(Feature::Vision));
        status.components.iter_mut().find(|c| c.id == catalog::VISION_DETAILED_MMPROJ).unwrap().ok = true;
        assert!(status.feature_available(Feature::Vision));
        status.speech_enabled = false;
        assert!(!status.feature_available(Feature::Vision));
        let result = install_vision_model_in(&dir, VisionModel::DetailedExperimental, &mut |_| {}, &|| true);
        assert_eq!(result.unwrap_err(), InstallError::Cancelled);
        assert_eq!(load_config_in(&dir).vision_model, VisionModel::CompactExperimental);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ai_dir_prefers_override_then_localappdata_then_temp() {
        assert_eq!(
            resolve_ai_dir(Some(OsString::from(r"D:\ai")), Some(OsString::from(r"C:\Users\x\AppData\Local"))),
            PathBuf::from(r"D:\ai")
        );
        assert_eq!(
            resolve_ai_dir(Some(OsString::new()), Some(OsString::from(r"C:\Users\x\AppData\Local"))),
            PathBuf::from(r"C:\Users\x\AppData\Local").join("Dewpoint").join("ai")
        );
        assert_eq!(
            resolve_ai_dir(None, Some(OsString::new())),
            std::env::temp_dir().join("dewpoint").join("ai")
        );
    }

    #[test]
    fn config_roundtrip_and_defaults() {
        let dir = scratch("config");
        assert_eq!(load_config_in(&dir), fresh_config());
        assert!(!dir.join(CONFIG_FILE).exists(), "passive status must not persist a setting");
        save_config_in(&dir, &Config { enabled: true, ..Config::default() }).unwrap();
        assert!(load_config_in(&dir).enabled);
        fs::write(dir.join(CONFIG_FILE), "not json").unwrap();
        assert!(!load_config_in(&dir).enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn speech_acceleration_preference_survives_config_updates_and_defaults_auto() {
        let dir = scratch("speech-acceleration");
        assert_eq!(load_config_in(&dir).speech_acceleration, SpeechAcceleration::Auto);
        assert!(!dir.join(CONFIG_FILE).exists());
        for preference in SpeechAcceleration::ALL {
            let stored = set_speech_acceleration_in(&dir, preference).unwrap();
            assert_eq!(stored.speech_acceleration, preference);
            assert_eq!(status_in(&dir).speech_acceleration, preference);
            assert_eq!(set_enabled_in(&dir, true).unwrap().speech_acceleration, preference);
            assert_eq!(load_config_in(&dir).speech_acceleration, preference);
        }
        fs::write(dir.join(CONFIG_FILE), r#"{"speech_enabled":true}"#).unwrap();
        assert_eq!(load_config_in(&dir).speech_acceleration, SpeechAcceleration::Auto);
        fs::write(dir.join(CONFIG_FILE), r#"{"speech_acceleration":"unknown"}"#).unwrap();
        assert_eq!(load_config_in(&dir).speech_acceleration, SpeechAcceleration::Cpu);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn fresh_speech_default_is_pinned_only_by_explicit_setup() {
        let dir = scratch("fresh-speech-tier");
        let expected = fresh_config().speech_model;
        let fresh = status_in(&dir);
        assert_eq!(fresh.speech_model, expected);
        assert!(!fresh.feature_enabled(Feature::Speech));
        assert!(!dir.join(CONFIG_FILE).exists());
        assert_eq!(fresh.feature_download_bytes(Feature::Speech),
            if cfg!(all(windows, target_arch = "x86_64")) { 157_132_639 } else { 52_719_223 });
        assert_eq!(install_feature_in(&dir, Feature::Speech, &mut |_| {}, &|| true).unwrap_err(), InstallError::Cancelled);
        assert!(!dir.join(CONFIG_FILE).exists(), "pre-cancel must not persist a preference");
        pin_pristine_config_before_install(&dir).unwrap();
        fs::create_dir_all(dir.join("models/whisper")).unwrap();
        fs::write(dir.join("models/whisper/partial"), b"fixture").unwrap();
        assert_eq!(load_config_in(&dir).speech_model, expected);
        assert!(!load_config_in(&dir).speech_enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_and_explicit_speech_tiers_never_get_implicitly_upgraded() {
        let dir = scratch("legacy-speech-tier");
        fs::create_dir_all(dir.join("models/whisper")).unwrap();
        fs::write(dir.join(SpeechModel::TinyFast.model_dest()), b"legacy fixture").unwrap();
        assert_eq!(load_config_in(&dir).speech_model, SpeechModel::TinyFast);
        pin_pristine_config_before_install(&dir).unwrap();
        assert!(!dir.join(CONFIG_FILE).exists());
        for text in ["{}", r#"{"speech_enabled":true}"#, r#"{"speech_model":"unknown"}"#, "not json"] {
            fs::write(dir.join(CONFIG_FILE), text).unwrap();
            assert_eq!(load_config_in(&dir).speech_model, SpeechModel::TinyFast);
        }
        for tier in SpeechModel::ALL {
            let config = Config { speech_model: tier, speech_enabled: true, ..Config::default() };
            save_config_in(&dir, &config).unwrap();
            pin_pristine_config_before_install(&dir).unwrap();
            assert_eq!(load_config_in(&dir), config);
            assert_eq!(selected_speech_model_path(&dir), dir.join(tier.model_dest()));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn feature_modes_fail_closed_and_migrate_without_automatic_enable() {
        let dir = scratch("feature-modes");
        fs::write(dir.join(CONFIG_FILE), r#"{"enabled":true}"#).unwrap();
        let mut config = load_config_in(&dir);
        assert!(config.enabled && !config.speech_enabled && !config.vision_enabled);
        assert!(config.choose_feature(Feature::Vision, true, true, true).is_err());
        assert!(config.choose_feature(Feature::Speech, true, false, true).is_err());
        config.choose_feature(Feature::Speech, true, true, false).unwrap();
        assert!(config.speech_enabled && !config.vision_enabled);
        assert!(config.choose_feature(Feature::Vision, true, true, false).is_err());
        config.choose_feature(Feature::Vision, true, true, true).unwrap();
        assert!(config.speech_enabled && config.vision_enabled);
        config.choose_feature(Feature::Speech, false, false, false).unwrap();
        assert!(!config.speech_enabled && !config.vision_enabled);
        fs::write(dir.join(CONFIG_FILE), r#"{"speech_enabled":false,"vision_enabled":true}"#).unwrap();
        assert!(!load_config_in(&dir).vision_enabled);
        assert_eq!(Feature::Speech.download_bytes() + Feature::Vision.download_bytes(), catalog::total_download_bytes());
        assert_eq!(Feature::Speech.disk_bytes() + Feature::Vision.disk_bytes(), catalog::total_disk_bytes());
        assert!(Feature::Speech.ids().iter().all(|id| !Feature::Vision.ids().contains(id)));
        let s = status_in(&dir);
        assert!(!s.feature_available(Feature::Speech) && !s.feature_available(Feature::Vision));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn speech_tier_selection_is_opt_in_and_readiness_uses_exact_model() {
        let dir = scratch("speech-tier");
        fs::write(dir.join(CONFIG_FILE), r#"{"speech_enabled":true}"#).unwrap();
        assert_eq!(load_config_in(&dir).speech_model, SpeechModel::TinyFast);
        assert_eq!(selected_speech_model_path(&dir), dir.join(SpeechModel::TinyFast.model_dest()));
        assert!(set_speech_model_in(&dir, SpeechModel::SmallAccuracy).is_err());
        assert_eq!(load_config_in(&dir).speech_model, SpeechModel::TinyFast);
        let mut status = status_in(&dir);
        for component in &mut status.components { component.ok = SpeechModel::TinyFast.required_ids().contains(&component.id); }
        assert!(status.feature_available(Feature::Speech));
        assert!(!status.speech_model_ready(SpeechModel::BaseBalanced));
        status.speech_model = SpeechModel::BaseBalanced;
        assert!(!status.feature_available(Feature::Speech));
        status.components.iter_mut().find(|c| c.id == catalog::WHISPER_BASE_MODEL).unwrap().ok = true;
        assert!(status.feature_available(Feature::Speech));
        assert!(!status.feature_available(Feature::Vision));
        assert_eq!(status.speech_model_missing_bytes(SpeechModel::SmallAccuracy), 487_614_201);
        let mut config = load_config_in(&dir);
        config.speech_model = SpeechModel::SmallAccuracy;
        save_config_in(&dir, &config).unwrap();
        assert_eq!(selected_speech_model_path(&dir), dir.join(SpeechModel::SmallAccuracy.model_dest()));
        assert_eq!(load_config_in(&dir).speech_model, SpeechModel::SmallAccuracy);
        let res = install_speech_model_in(&dir, SpeechModel::BaseBalanced, &mut |_| {}, &|| true);
        assert_eq!(res.unwrap_err(), InstallError::Cancelled);
        assert_eq!(load_config_in(&dir).speech_model, SpeechModel::SmallAccuracy);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelled_feature_install_preserves_another_owned_scratch() {
        let dir = scratch("feature-scratch");
        fs::create_dir_all(dir.join("tmp/other-job")).unwrap();
        fs::write(dir.join("tmp/other-job/image.bmp"), b"fixture").unwrap();
        let result = install_feature_in(&dir, Feature::Speech, &mut |_| {}, &|| true);
        assert_eq!(result.unwrap_err(), InstallError::Cancelled);
        assert_eq!(fs::read(dir.join("tmp/other-job/image.bmp")).unwrap(), b"fixture");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_reports_missing_tampered_and_partial_components() {
        let dir = scratch("status");
        let s = status_in(&dir);
        assert_eq!(s.state, InstallState::NotInstalled);
        assert_eq!(s.ok_count, 0);
        let expected = if cfg!(all(windows, target_arch = "x86_64")) { 463_749_274 } else { 359_335_858 };
        assert_eq!(s.missing_bytes, expected);
        assert_eq!(s.installed_bytes, 0);

        // A model file with the wrong size and no manifest is only partial.
        let model = dir.join(component_path(catalog::WHISPER_MODEL));
        fs::create_dir_all(model.parent().unwrap()).unwrap();
        fs::write(&model, b"short").unwrap();
        let s = status_in(&dir);
        assert_eq!(s.state, InstallState::Partial);
        assert_eq!(s.ok_count, 0);
        let whisper_model = s.components.iter().find(|c| c.id == catalog::WHISPER_MODEL).unwrap();
        assert!(!whisper_model.ok);
        assert!(whisper_model.detail.contains("not installed"));

        // A manifest entry whose file disappeared or was truncated is not installed.
        let manifest = json!({ "version": 1, "components": {
            catalog::WHISPER_MODEL: { "sha256": catalog::component(catalog::WHISPER_MODEL).unwrap().sha256, "size": 43_550_795 },
            catalog::VISION_RUNTIME: { "sha256": catalog::component(catalog::VISION_RUNTIME).unwrap().sha256, "size": 27_792_251 }
        }});
        fs::write(dir.join(MANIFEST_FILE), manifest.to_string()).unwrap();
        let s = status_in(&dir);
        assert_eq!(s.ok_count, 0);
        let wm = s.components.iter().find(|c| c.id == catalog::WHISPER_MODEL).unwrap();
        assert!(wm.detail.contains("size mismatch"));
        let vr = s.components.iter().find(|c| c.id == catalog::VISION_RUNTIME).unwrap();
        assert!(vr.detail.contains("missing"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn component_path(id: &str) -> &'static str {
        catalog::component(id).unwrap().dest
    }

    #[test]
    fn uninstall_removes_managed_files_and_disables() {
        let dir = scratch("uninstall");
        fs::create_dir_all(dir.join("bin/whisper")).unwrap();
        fs::write(dir.join("bin/whisper/whisper-cli.exe"), b"x").unwrap();
        fs::create_dir_all(dir.join("models/vision")).unwrap();
        fs::write(dir.join("models/vision/model.gguf"), b"x").unwrap();
        fs::write(dir.join(MANIFEST_FILE), "{}").unwrap();
        save_config_in(&dir, &Config { enabled: true, ..Config::default() }).unwrap();
        uninstall_in(&dir).unwrap();
        assert!(!dir.join("bin").exists());
        assert!(!dir.join("models").exists());
        assert!(!dir.join(MANIFEST_FILE).exists());
        assert!(!load_config_in(&dir).enabled);
        assert!(dir.join(CONFIG_FILE).is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_before_start_returns_cancelled_and_cleans_tmp() {
        let dir = scratch("cancel");
        let mut events = 0;
        let err = install_in(&dir, &mut |_| events += 1, &|| true).unwrap_err();
        assert_eq!(err, InstallError::Cancelled);
        assert_eq!(events, 0);
        assert!(!dir.join("tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_percent_is_bounded() {
        let p = InstallProgress {
            component_index: 1,
            component_count: 2,
            component_id: "a",
            label: "a",
            phase: InstallPhase::Downloading,
            component_done: 50,
            component_total: 100,
            overall_done: 150,
            overall_total: 100,
        };
        assert_eq!(p.percent(), 100);
    }
}
