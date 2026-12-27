//! On-demand local-AI store: directory resolution, verified downloads, safe extraction,
//! install status, uninstall, and the persisted enable flag.

use crate::catalog::{self, Component, ComponentKind};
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

pub fn load_config_in(dir: &Path) -> Config {
    let Ok(text) = fs::read_to_string(dir.join(CONFIG_FILE)) else {
        return Config::default();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Config::default();
    };
    Config { enabled: value.get("enabled").and_then(Value::as_bool).unwrap_or(false) }
}

pub fn save_config_in(dir: &Path, config: &Config) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let body = json!({ "enabled": config.enabled }).to_string();
    write_atomic(&dir.join(CONFIG_FILE), body.as_bytes())
}

pub fn set_enabled_in(dir: &Path, enabled: bool) -> Result<Config, String> {
    let config = Config { enabled };
    save_config_in(dir, &config)?;
    Ok(config)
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
    pub components: Vec<ComponentStatus>,
    pub download_bytes_total: u64,
    pub missing_bytes: u64,
    pub installed_bytes: u64,
    pub ok_count: usize,
}

impl Status {
    pub fn whisper_ready(&self) -> bool {
        self.components.iter().filter(|c| c.id.starts_with("whisper-")).all(|c| c.ok)
    }
    pub fn vision_ready(&self) -> bool {
        self.components.iter().filter(|c| c.id.starts_with("vision-")).all(|c| c.ok)
    }
}

pub fn status() -> Status {
    status_in(&ai_dir())
}

pub fn status_in(dir: &Path) -> Status {
    let manifest = load_manifest(dir);
    let mut components = Vec::with_capacity(catalog::COMPONENTS.len());
    let mut ok_count = 0;
    let mut missing_bytes = 0u64;
    let mut any_present = manifest
        .get("components")
        .and_then(Value::as_object)
        .is_some_and(|m| !m.is_empty());
    let mut installed_bytes = 0u64;
    for comp in catalog::COMPONENTS {
        let (ok, detail) = component_state(dir, comp, &manifest);
        if dir.join(comp.dest).exists() {
            any_present = true;
        }
        if ok {
            ok_count += 1;
            installed_bytes = installed_bytes.saturating_add(component_disk_bytes(comp));
        } else {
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
    let state = if ok_count == catalog::COMPONENTS.len() {
        InstallState::Installed
    } else if any_present {
        InstallState::Partial
    } else {
        InstallState::NotInstalled
    };
    Status {
        dir: dir.to_path_buf(),
        state,
        enabled: load_config_in(dir).enabled,
        components,
        download_bytes_total: catalog::total_download_bytes(),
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

fn load_manifest(dir: &Path) -> Value {
    fs::read_to_string(dir.join(MANIFEST_FILE))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or_else(|| json!({ "version": 1, "components": {} }))
}

fn save_manifest(dir: &Path, manifest: &Value) -> Result<(), String> {
    write_atomic(&dir.join(MANIFEST_FILE), manifest.to_string().as_bytes())
}

fn write_atomic(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    let tmp = dest.with_extension(format!("tmp-{}", std::process::id()));
    let mut file = File::create(&tmp).map_err(|e| format!("creating {}: {e}", tmp.display()))?;
    file.write_all(bytes).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    file.sync_all().ok();
    drop(file);
    if dest.exists() {
        fs::remove_file(dest).map_err(|e| format!("replacing {}: {e}", dest.display()))?;
    }
    fs::rename(&tmp, dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("renaming {}: {e}", dest.display())
    })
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
    let status = status_in(dir);
    let pending: Vec<&'static Component> = catalog::COMPONENTS
        .iter()
        .filter(|c| !status.components.iter().any(|s| s.id == c.id && s.ok))
        .collect();
    let skipped: Vec<&'static str> = catalog::COMPONENTS
        .iter()
        .filter(|c| status.components.iter().any(|s| s.id == c.id && s.ok))
        .map(|c| c.id)
        .collect();
    if pending.is_empty() {
        let done = InstallProgress {
            component_index: catalog::COMPONENTS.len(),
            component_count: catalog::COMPONENTS.len(),
            component_id: "",
            label: "Local AI",
            phase: InstallPhase::Done,
            component_done: 0,
            component_total: 0,
            overall_done: catalog::total_download_bytes(),
            overall_total: catalog::total_download_bytes(),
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
    let overall_total: u64 = pending.iter().map(|c| c.size).sum();
    fs::create_dir_all(dir).map_err(|e| InstallError::Failed(format!("creating {}: {e}", dir.display())))?;
    let tmp = dir.join("tmp");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| InstallError::Failed(format!("creating {}: {e}", tmp.display())))?;
    let result = install_pending(dir, &tmp, &pending, overall_total, progress, cancel);
    let _ = fs::remove_dir_all(&tmp);
    result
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
        downloaded += comp.size;
        match comp.kind {
            ComponentKind::Model => {
                emit(progress, InstallPhase::Placing, comp.size, overall_base + comp.size);
                let dest = dir.join(comp.dest);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| InstallError::Failed(format!("creating {}: {e}", parent.display())))?;
                }
                if dest.exists() {
                    fs::remove_file(&dest)
                        .map_err(|e| InstallError::Failed(format!("replacing {}: {e}", dest.display())))?;
                }
                fs::rename(&part, &dest)
                    .map_err(|e| InstallError::Failed(format!("placing {}: {e}", dest.display())))?;
            }
            ComponentKind::Runtime => {
                emit(progress, InstallPhase::Extracting, comp.size, overall_base + comp.size);
                extract_runtime(comp, &part, tmp, dir)?;
                let _ = fs::remove_file(&part);
            }
        }
        if cancel() {
            return Err(InstallError::Cancelled);
        }
        emit(progress, InstallPhase::Placing, comp.size, overall_base + comp.size);
        let components = manifest
            .get_mut("components")
            .and_then(Value::as_object_mut)
            .expect("manifest object");
        components.insert(comp.id.to_owned(), json!({ "sha256": comp.sha256, "size": comp.size }));
        save_manifest(dir, &manifest).map_err(InstallError::Failed)?;
        overall_base += comp.size;
        installed.push(comp.id);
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
    save_config_in(dir, &Config { enabled: false })
}

pub fn uninstall() -> Result<(), String> {
    uninstall_in(&ai_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dewpoint-ai-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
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
        assert_eq!(load_config_in(&dir), Config { enabled: false });
        save_config_in(&dir, &Config { enabled: true }).unwrap();
        assert!(load_config_in(&dir).enabled);
        fs::write(dir.join(CONFIG_FILE), "not json").unwrap();
        assert!(!load_config_in(&dir).enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn status_reports_missing_tampered_and_partial_components() {
        let dir = scratch("status");
        let s = status_in(&dir);
        assert_eq!(s.state, InstallState::NotInstalled);
        assert_eq!(s.ok_count, 0);
        assert_eq!(s.missing_bytes, 359_335_858);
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
        save_config_in(&dir, &Config { enabled: true }).unwrap();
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
