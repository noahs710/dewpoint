use crate::achievements::{self, Counters};
use crate::codec::Rgb;
use crate::curve::{Curve, CURVE_NAME_MAX};
use crate::error::CoreError;
use crate::lantern::{LanternKind, LedParams};
use crate::led_show::LedShow;
use crate::session::SessionRecord;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const STORE_VERSION: u32 = 2;
pub const MAX_STORED_SESSIONS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupDevice {
    pub id: String,
    pub name: String,
}

/// Exact microphone the user picked for speech control. None selects Auto at the explicit live voice start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceInput {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub startup_device: Option<StartupDevice>,
    #[serde(default)]
    pub voice_input: Option<VoiceInput>,
    #[serde(default = "default_true")]
    pub api_enabled: bool,
    #[serde(default = "default_port")]
    pub api_port: u16,
    #[serde(default = "default_true")]
    pub auto_record: bool,
    #[serde(default = "default_true")]
    pub emergency_cutoff: bool,
    #[serde(default = "default_cutoff")]
    pub emergency_cutoff_f: f64,
    #[serde(default = "default_true")]
    pub notify_unlocks: bool,
    #[serde(default)]
    pub last_device_serial: Option<String>,
    /// Devices whose remember question has already been explicitly answered.
    /// The last_device_serial field is retained as legacy migration evidence.
    #[serde(default)]
    pub remember_decided_serials: BTreeSet<String>,
    /// Last connected device family; the UI keeps this family's settings and wording when offline.
    #[serde(default)]
    pub last_device_family: crate::fields::DeviceFamily,
    #[serde(default = "default_true")]
    pub curve_driver_live: bool,
    #[serde(default = "default_true")]
    pub live_scoring: bool,
    #[serde(default)]
    pub onboarding_done: bool,
    #[serde(default)]
    pub pairing_experienced: bool,
    #[serde(default)]
    pub pairing_tutorial_done: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_opacity")]
    pub window_opacity: f32,
    #[serde(default = "default_opacity")]
    pub hud_opacity: f32,
    #[serde(default)]
    pub theme: String,
}

/// Lowest opacity the UI will apply, so the window can never fade to nothing.
pub const MIN_OPACITY: f32 = 0.35;

fn default_opacity() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}
fn default_port() -> u16 {
    8137
}
fn default_cutoff() -> f64 {
   crate::fields::EMERGENCY_TEMP_F
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            api_enabled: true,
            api_port: 8137,
            auto_record: true,
            emergency_cutoff: true,
            emergency_cutoff_f: 600.0,
            notify_unlocks: true,
            startup_device: None,
            voice_input: None,
            last_device_serial: None,
            remember_decided_serials: BTreeSet::new(),
            last_device_family: crate::fields::DeviceFamily::Peak,
            curve_driver_live: true,
            live_scoring: true,
            onboarding_done: false,
            pairing_experienced: false,
            pairing_tutorial_done: false,
            minimize_to_tray: true,
            theme: String::new(),
            window_opacity: 1.0,
            hud_opacity: 1.0,
        }
    }
}

/// Raw backup of the curve scratch profile, persisted so an interrupted curve run can be restored later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurveVaultBackup {
    /// Older backups did not carry ownership. Retain them for manual recovery;
    /// never guess which physical device owns them.
    #[serde(default)]
    pub owner: Option<CurveVaultOwner>,
    pub curve_id: String,
    pub slot: u8,
    pub original_slot: u8,
    pub leaves: Vec<(String, Vec<u8>)>,
    /// Exact authorized temporary bytes, journaled before modifying the slot.
    /// Legacy backups without this evidence cannot overwrite changed leaves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_scratch: Option<Vec<(String, Vec<u8>)>>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurveVaultOwner {
    pub serial: String,
    pub family: crate::fields::Family,
    pub simulator: bool,
}

/// Daily window during which the device lantern turns on automatically.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedSchedule {
    pub enabled: bool,
    pub start_hm: String,
    pub end_hm: String,
    pub kind: LanternKind,
    pub color: Rgb,
    pub params: LedParams,
}

impl Default for LedSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            start_hm: "18:00".into(),
            end_hm: "23:00".into(),
            kind: LanternKind::Static,
            color: Rgb::default(),
            params: LedParams::default(),
        }
    }
}

/// Persisted LED preferences: last effect, tuning, session glow and schedule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedPrefs {
    pub kind: LanternKind,
    pub color: Rgb,
    pub params: LedParams,
    pub auto_session_led: bool,
    pub schedule: LedSchedule,
}

impl Default for LedPrefs {
    fn default() -> Self {
        Self {
            kind: LanternKind::Static,
            color: Rgb::default(),
            params: LedParams::default(),
            auto_session_led: false,
            schedule: LedSchedule::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreData {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub sessions: Vec<SessionRecord>,
    /// User-created curves only; built-in presets come from Curve::builtin_presets().
    #[serde(default)]
    pub curves: Vec<Curve>,
    /// Owner-edited copies of factory presets keyed by preset id. Reset clears this list.
    #[serde(default)]
    pub curve_presets: Vec<Curve>,
    #[serde(default)]
    pub unlocked: BTreeMap<String, String>,
    #[serde(default)]
    pub counters: Counters,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub curve_vault: Option<CurveVaultBackup>,
    #[serde(default)]
    pub led: LedPrefs,
    /// User-created LED shows only; built-in shows come from led_show::builtin_shows().
    #[serde(default)]
    pub led_shows: Vec<LedShow>,
}

fn default_version() -> u32 {
    STORE_VERSION
}

impl Default for StoreData {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            sessions: Vec::new(),
            curves: Vec::new(),
            curve_presets: Vec::new(),
            unlocked: BTreeMap::new(),
            counters: Counters::default(),
            settings: Settings::default(),
            curve_vault: None,
            led: LedPrefs::default(),
            led_shows: Vec::new(),
        }
    }
}

impl StoreData {
    /// Built-in presets followed by custom curves.
    pub fn all_curves(&self) -> Vec<Curve> {
        let mut v = Curve::builtin_presets();
        for edited in &self.curve_presets {
            if let Some(pos) = v.iter().position(|b| b.id == edited.id) {
                let mut c = edited.clone();
                c.builtin = true;
                v[pos] = c;
            }
        }
        v.extend(self.curves.iter().cloned());
        v
    }

    pub fn find_curve(&self, id: &str) -> Option<Curve> {
        self.curves
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .or_else(|| self.curve_presets.iter().find(|c| c.id == id).map(|c| { let mut c = c.clone(); c.builtin = true; c }))
            .or_else(|| Curve::builtin_presets().into_iter().find(|c| c.id == id))
    }

    /// Save an owner-edited factory preset under its stable preset id.
    pub fn upsert_curve_preset(&mut self, curve: Curve) -> Result<Curve, CoreError> {
        if !Curve::builtin_presets().iter().any(|b| b.id == curve.id) {
            return Err(CoreError::Invalid("only factory preset ids can be edited as presets".into()));
        }
        let mut c = curve.validate_and_fix()?;
        c.builtin = true;
        c.id = Curve::builtin_presets().into_iter().find(|b| b.id == c.id).map(|b| b.id).unwrap_or_default();
        if let Some(existing) = self.curve_presets.iter_mut().find(|e| e.id == c.id) {
            *existing = c.clone();
        } else {
            self.curve_presets.push(c.clone());
        }
        Ok(c)
    }

    /// Restore factory presets; custom curves are untouched.
    pub fn reset_curve_presets(&mut self) -> bool {
        let changed = !self.curve_presets.is_empty();
        self.curve_presets.clear();
        changed
    }

    /// Insert or replace a custom curve. Built-in ids cannot be overwritten; pass a new id.
    pub fn upsert_curve(&mut self, curve: Curve) -> Result<(), CoreError> {
        let curve = curve.validate_and_fix()?;
        if curve.builtin || Curve::builtin_presets().iter().any(|b| b.id == curve.id) {
            return Err(CoreError::Invalid("built-in presets cannot be overwritten; save a copy instead".into()));
        }
        if let Some(existing) = self.curves.iter_mut().find(|c| c.id == curve.id) {
            *existing = curve;
        } else {
            let mut curve = curve;
            if curve.id.is_empty() {
                let base = crate::curve::slug(&curve.name);
                let mut id = base.clone();
                let mut n = 2;
                while self.curves.iter().any(|c| c.id == id) || Curve::builtin_presets().iter().any(|b| b.id == id) {
                    id = format!("{base}-{n}");
                    n += 1;
                }
                curve.id = id;
            }
            self.curves.push(curve);
        }
        Ok(())
    }

    pub fn delete_curve(&mut self, id: &str) -> bool {
        let before = self.curves.len();
        self.curves.retain(|c| c.id != id);
        self.curves.len() != before
    }

    /// Names must be unique (case-insensitive) for sane UX; returns adjusted name.
    pub fn unique_curve_name(&self, wanted: &str, ignore_id: Option<&str>) -> String {
        let base: String = wanted.trim().chars().take(CURVE_NAME_MAX).collect();
        let base = if base.is_empty() { "Untitled Curve".to_string() } else { base };
        let taken = |name: &str| {
            self.all_curves()
                .iter()
                .any(|c| Some(c.id.as_str()) != ignore_id && c.name.eq_ignore_ascii_case(name))
        };
        if !taken(&base) {
            return base;
        }
        for n in 2..1000 {
            let cand = format!("{base} {n}");
            if !taken(&cand) {
                return cand;
            }
        }
        base
    }

    pub fn push_session(&mut self, session: SessionRecord) {
        self.sessions.insert(0, session);
        if self.sessions.len() > MAX_STORED_SESSIONS {
            self.sessions.truncate(MAX_STORED_SESSIONS);
        }
    }

    /// Recompute unlocks after any change. Returns newly unlocked definitions.
    pub fn refresh_unlocks(&mut self, now: &str) -> Vec<(String, String)> {
        let fresh = achievements::check_unlocks(&self.sessions, self.curves.len() as u32, &self.counters, &mut self.unlocked, now);
        fresh
    }

    pub fn stats(&self) -> achievements::Stats {
        achievements::compute_stats(&self.sessions, self.curves.len() as u32, &self.counters)
    }
}

pub fn data_dir() -> PathBuf {
    for key in ["DEWPOINT_DATA_DIR", "DABAI_DATA_DIR"] {
        if let Ok(dir) = std::env::var(key) {
            if !dir.trim().is_empty() {
                return PathBuf::from(dir);
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return migrate_legacy_dir(PathBuf::from(&appdata).join("Dewpoint"), PathBuf::from(appdata).join("DabAI"));
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        return migrate_legacy_dir(PathBuf::from(&xdg).join("dewpoint"), PathBuf::from(xdg).join("dabai"));
    }
    if let Ok(home) = std::env::var("HOME") {
        return migrate_legacy_dir(PathBuf::from(&home).join(".local/share/dewpoint"), PathBuf::from(home).join(".local/share/dabai"));
    }
    std::env::temp_dir().join("dewpoint")
}

/// One-time copy of the pre-rename DabAI folder. Publish a complete staged
/// copy only; retain the original and keep using it if migration fails so a
/// partially copied destination never shadows recoverable history.
fn migrate_legacy_dir(new_dir: PathBuf, legacy_dir: PathBuf) -> PathBuf {
    migrate_legacy_dir_with(new_dir, legacy_dir, |from, to| std::fs::copy(from, to))
}

fn migrate_legacy_dir_with(
    new_dir: PathBuf,
    legacy_dir: PathBuf,
    copy: impl Fn(&Path, &Path) -> std::io::Result<u64>,
) -> PathBuf {
    if new_dir.exists() || !legacy_dir.is_dir() { return new_dir; }
    let Some(parent) = new_dir.parent() else { return legacy_dir };
    let stage = parent.join(format!(".dewpoint-migrate-{}", uuid::Uuid::new_v4()));
    // Only clean up a directory we successfully created and exclusively own.
    if std::fs::create_dir(&stage).is_err() { return legacy_dir; }
    let migrated = (|| -> std::io::Result<()> {
        for entry in std::fs::read_dir(&legacy_dir)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_file() {
                let target = stage.join(entry.file_name());
                copy(&entry.path(), &target)?;
                std::fs::OpenOptions::new().write(true).open(target)?.sync_all()?;
            } else if !kind.is_dir() {
                return Err(std::io::Error::other("Legacy data includes an unsupported filesystem entry."));
            }
        }
        // Do not replace a destination that appeared while staging.
        if new_dir.try_exists()? {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "Migration destination now exists."));
        }
        std::fs::rename(&stage, &new_dir)
    })();
    if migrated.is_ok() { return new_dir; }
    let _ = std::fs::remove_dir_all(&stage);
    // A concurrent complete migration can now be used; otherwise preserve
    // legacy continuity instead of exposing default/empty preferences.
    if new_dir.exists() { new_dir } else { legacy_dir }
}

pub fn default_store_path() -> PathBuf {
    data_dir().join("store.json")
}

#[derive(Debug, Clone)]
struct StoreLoadWarning {
    message: String,
    write_blocked: bool,
}

const MAX_COMMITTED_WITNESS_BYTES: usize = 8 * 1024 * 1024;
#[derive(Clone)]
enum CommittedStore {
    Exact { bytes: Vec<u8>, session_ids: Vec<String> },
    Large { hash: [u8; 32], has_sessions: bool },
}
impl std::fmt::Debug for CommittedStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CommittedStore(..)")
    }
}
impl CommittedStore {
    fn new(bytes: Vec<u8>, data: &StoreData) -> Self {
        if bytes.len() > MAX_COMMITTED_WITNESS_BYTES {
            return Self::Large { hash: Sha256::digest(&bytes).into(), has_sessions: !data.sessions.is_empty() };
        }
        Self::Exact { bytes, session_ids: data.sessions.iter().map(|r| r.id.clone()).collect() }
    }

    fn matches(&self, current: &[u8]) -> bool {
        match self {
            Self::Exact { bytes, .. } => bytes == current,
            Self::Large { hash, .. } => Sha256::digest(current)[..] == hash[..],
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
    pub data: StoreData,
    dirty: bool,
    load_warning: Option<StoreLoadWarning>,
    save_error: Option<String>,
    committed: Option<CommittedStore>,
}

fn lock_store(path: &Path) -> std::io::Result<std::fs::File> {
    let lock = std::fs::File::options()
        .read(true).write(true).create(true).truncate(false)
        .open(path.with_added_extension("lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(std::fs::TryLockError::WouldBlock) => Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock, "Another Dewpoint process is saving. Try again.",
        )),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

impl Store {
    pub fn load(path: impl Into<PathBuf>) -> Self {
        Self::load_with_backup(path.into(), backup_corrupt_store)
    }

    fn load_with_backup(
        path: PathBuf,
        backup: impl FnOnce(&Path, &[u8]) -> std::io::Result<PathBuf>,
    ) -> Self {
        #[derive(Deserialize)]
        struct Header {
            version: u64,
        }

        let mut load_warning = None;
        let mut committed = None;
        let data = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<StoreData>(&bytes) {
                parsed if match &parsed {
                    Ok(data) => data.version > STORE_VERSION,
                    Err(_) => serde_json::from_slice::<Header>(&bytes)
                        .is_ok_and(|header| header.version > u64::from(STORE_VERSION)),
                } => {
                    let warning = StoreLoadWarning {
                        message: "This store was created by a newer Dewpoint version. Saving disabled. Update Dewpoint to open it.".into(),
                        write_blocked: true,
                    };
                    tracing::warn!("{}", warning.message);
                    load_warning = Some(warning);
                    StoreData::default()
                }
                Ok(mut d) => {
                    committed = Some(CommittedStore::new(bytes, &d));
                    d.version = STORE_VERSION;
                    d
                }
                Err(e) => {
                    let warning = match backup(&path, &bytes) {
                        Ok(backup_path) => StoreLoadWarning {
                            message: format!("Store could not be parsed ({e}); original bytes saved to {}. Starting with empty local data.", backup_path.display()),
                            write_blocked: false,
                        },
                        Err(backup_error) => StoreLoadWarning {
                            message: format!("Store could not be parsed ({e}) and backup failed ({backup_error}). Saving disabled to preserve history; fix access and restart Dewpoint."),
                            write_blocked: true,
                        },
                    };
                    tracing::warn!("{}", warning.message);
                    load_warning = Some(warning);
                    let empty = StoreData::default();
                    committed = Some(CommittedStore::new(bytes, &empty));
                    empty
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => StoreData::default(),
            Err(e) => {
                // A temporary lock or access failure is not evidence of an
                // absent store. A later successful write would replace unread
                // history with defaults, so fail closed for this owner.
                let warning = StoreLoadWarning {
                    message: format!("Store could not be read ({e}). Saving disabled to preserve history; fix access and restart Dewpoint."),
                    write_blocked: true,
                };
                tracing::warn!("{}", warning.message);
                load_warning = Some(warning);
                StoreData::default()
            }
        };
        Self { path, data, dirty: false, load_warning, save_error: None, committed }
    }

    pub fn request_history_recovery(path: &Path) -> std::io::Result<()> {
        let _lock = lock_store(path)?;
        let archive = path.with_extension("history.json");
        let data = read_supported_history(&archive)?;
        if data.sessions.is_empty() {
            return Err(std::io::Error::other("No session backup yet"));
        }
        std::fs::OpenOptions::new().create_new(true).write(true).open(path.with_extension("recover"))?;
        Ok(())
    }

    fn recover_history(&mut self) {
        let marker = self.path.with_extension("recover");
        if self.load_warning.is_some() || !marker.is_file() { return; }
        let recovered = (|| -> Result<(), String> {
            let _lock = lock_store(&self.path).map_err(|e| e.to_string())?;
            if !marker.try_exists().map_err(|e| e.to_string())? { return Ok(()); }
            let data = read_supported_history(&self.path.with_extension("history.json")).map_err(|e| e.to_string())?;
            let mut next = self.data.clone();
            let mut ids: std::collections::HashSet<_> = next.sessions.iter().map(|r| r.id.clone()).collect();
            next.sessions.extend(data.sessions.into_iter().filter(|r| !r.id.is_empty() && ids.insert(r.id.clone())));
            if next.sessions.len() > MAX_STORED_SESSIONS {
                return Err("Combined recovery history exceeds storage capacity. Original and archive were preserved.".into());
            }
            // Commit first. A failed replacement must not expose a recovered
            // in-memory history that never reached disk.
            self.committed = Some(self.commit_locked(&next).map_err(|e| e.to_string())?);
            self.data = next;
            std::fs::remove_file(marker).map_err(|e| e.to_string())
        })();
        if let Err(e) = recovered {
            self.load_warning = Some(StoreLoadWarning {message: format!("Session recovery failed: {e}"), write_blocked: true});
        }
    }

    fn commit_locked(&self, data: &StoreData) -> Result<CommittedStore, CoreError> {
        let current = match std::fs::read(&self.path) {
            Ok(bytes) => Some(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(CoreError::Storage(format!("Cannot verify the current store: {e}"))),
        };
        match (&self.committed, &current) {
            (None, None) => {}
            (Some(known), Some(bytes)) if known.matches(bytes) => {}
            _ => return Err(CoreError::Storage(
                "Store changed on disk. Changes were not saved. Close other Dewpoint instances and reopen the app.".into()
            )),
        }
        let bytes = serde_json::to_vec_pretty(data)?;
        if let Some(old) = current {
            self.archive_history(&old, data)?;
        }
        write_atomic_bytes_with(&self.path, &bytes, |tmp, dest| std::fs::rename(tmp, dest))?;
        Ok(CommittedStore::new(bytes, data))
    }

    fn archive_history(&self, bytes: &[u8], data: &StoreData) -> Result<(), CoreError> {
        if self.path.with_extension("recover").try_exists().map_err(|e| CoreError::Storage(e.to_string()))? {
            return Ok(());
        }
        match &self.committed {
            Some(CommittedStore::Exact { session_ids, .. }) if session_ids.is_empty()
                || session_ids.iter().eq(data.sessions.iter().map(|r| &r.id)) => return Ok(()),
            Some(CommittedStore::Large { has_sessions: false, .. }) => return Ok(()),
            _ => {}
        }
        let old: StoreData = serde_json::from_slice(bytes)?;
        if old.sessions.is_empty() || old.sessions.iter().map(|r| &r.id).eq(data.sessions.iter().map(|r| &r.id)) { return Ok(()); }
        let archive = self.path.with_extension("history.json");
        // A separate history archive may outlive a downgrade or become
        // unreadable. Do not overwrite unknown recovery data while saving.
        match read_supported_history(&archive) {
            Ok(_) => {},
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
            Err(e) => return Err(CoreError::Storage(format!("History archive preserved: {e}"))),
        }
        write_atomic(&archive, &StoreData {sessions: old.sessions, ..Default::default()})
    }

    pub fn load_default() -> Self {
        let mut store = Self::load(default_store_path());
        store.recover_history();
        store
    }

    pub fn load_in_memory() -> Self {
        Self { path: PathBuf::new(), data: StoreData::default(), dirty: false, load_warning: None, save_error: None, committed: None }
    }

    /// Explain startup recovery to the owner without exposing any stored data.
    pub(crate) fn load_warning(&self) -> Option<&str> {
        self.load_warning.as_ref().map(|warning| warning.message.as_str())
    }

    pub(crate) fn storage_warning(&self) -> Option<&str> {
        self.save_error.as_deref().or_else(|| self.load_warning())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn save(&mut self) -> Result<(), CoreError> {
        if let Some(warning) = self.load_warning.as_ref().filter(|warning| warning.write_blocked) {
            return Err(CoreError::Storage(warning.message.clone()));
        }
        if self.path.as_os_str().is_empty() {
            self.dirty = false;
            return Ok(());
        }
        let result = self.save_to_disk();
        self.save_error = result.as_ref().err().map(|e| match e {
            CoreError::Storage(message) => message.clone(),
            other => other.to_string(),
        });
        self.committed = Some(result?);
        self.dirty = false;
        Ok(())
    }

    fn save_to_disk(&self) -> Result<CommittedStore, CoreError> {
        ensure_store_parent(&self.path)?;
        let _lock = lock_store(&self.path).map_err(|e| CoreError::Storage(e.to_string()))?;
        self.commit_locked(&self.data)
    }

    pub fn save_if_dirty(&mut self) -> Result<(), CoreError> {
        if self.dirty {
            self.save()
        } else {
            Ok(())
        }
    }

    pub fn mutate<F: FnOnce(&mut StoreData)>(&mut self, f: F) {
        f(&mut self.data);
        self.dirty = true;
    }
}

/// History archives are part of the Store schema. Deserializing into an older
/// struct may silently discard new fields, so reject a future revision even
/// when it otherwise parses. Never use it as a source of recovery records.
fn read_supported_history(path: &Path) -> std::io::Result<StoreData> {
    let bytes = std::fs::read(path)?;
    #[derive(Deserialize)]
    struct Header { version: u64 }
    if serde_json::from_slice::<Header>(&bytes)
        .is_ok_and(|header| header.version > u64::from(STORE_VERSION))
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            "History archive belongs to a newer Dewpoint version."));
    }
    let data: StoreData = serde_json::from_slice(&bytes)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "History archive could not be parsed."))?;
    if data.version > STORE_VERSION {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            "History archive belongs to a newer Dewpoint version."));
    }
    Ok(data)
}

/// Preserve the exact bytes we tried to parse. Never overwrite an earlier
/// recovery backup; if the familiar name already exists, keep a separate one.
fn backup_corrupt_store(path: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let mut backup = path.with_extension("json.corrupt");
    let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&backup) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            backup = path.with_extension(format!("json.{}.corrupt", uuid::Uuid::new_v4()));
            std::fs::OpenOptions::new().write(true).create_new(true).open(&backup)?
        }
        Err(e) => return Err(e),
    };
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&backup);
        return Err(e);
    }
    Ok(backup)
}

pub fn write_atomic(path: &Path, data: &StoreData) -> Result<(), CoreError> {
    write_atomic_with(path, data, |tmp, dest| std::fs::rename(tmp, dest))
}

/// A failed replacement must leave the previous committed store intact. Never
/// copy bytes over it: a locked destination or interrupted copy may otherwise
/// truncate a valid store. The temp file is owned by this save and stays on the
/// same filesystem, so rename/replace is the only commit operation.
fn write_atomic_with(
    path: &Path,
    data: &StoreData,
    replace: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), CoreError> {
    let bytes = serde_json::to_vec_pretty(data).map_err(|e| CoreError::Storage(e.to_string()))?;
    ensure_store_parent(path)?;
    write_atomic_bytes_with(path, &bytes, replace)
}

fn ensure_store_parent(path: &Path) -> Result<(), CoreError> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| CoreError::Storage(format!("create store directory: {e}")))?;
    }
    Ok(())
}

fn write_atomic_bytes_with(
    path: &Path,
    bytes: &[u8],
    replace: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), CoreError> {
    let tmp = path.with_extension(format!("json.{}.tmp", uuid::Uuid::new_v4()));
    // create_new prevents truncating a temp file owned by another writer, even
    // in the unlikely event of a random-name collision.
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)
        .map_err(|e| CoreError::Storage(format!("create temp store: {e}")))?;
    let result = (|| {
        use std::io::Write;
        f.write_all(bytes).map_err(|e| CoreError::Storage(format!("write temp store: {e}")))?;
        f.sync_all().map_err(|e| CoreError::Storage(format!("sync temp store: {e}")))?;
        Ok(())
    })();
    // Close before replacing, particularly on Windows.
    drop(f);
    let result = result.and_then(|()| {
        replace(&tmp, path).map_err(|e| CoreError::Storage(format!("replace store: {e}")))
    });
    if result.is_err() {
        // Only remove our own file. A failed save remains dirty and can retry.
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::{Keyframe, Interp};

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dewpoint-store-test-{}-{name}.json", uuid::Uuid::new_v4()))
    }

    #[test]
    fn committed_history_witness_has_explicit_memory_cap() {
        let large = CommittedStore::new(vec![0; MAX_COMMITTED_WITNESS_BYTES + 1], &StoreData::default());
        assert!(matches!(large, CommittedStore::Large { .. }));
    }
    #[test]
    fn settings_only_save_skips_archive_and_rejects_external_replacement() {
        let p = temp_path("history-digest");
        let archive = p.with_extension("history.json");
        let mut data = StoreData::default();
        data.sessions.push(SessionRecord::new("original", "a", "b"));
        write_atomic(&p, &data).unwrap();
        let mut store = Store::load(&p);
        store.data.settings.api_port = 8138;
        store.mark_dirty();
        store.save().unwrap();
        assert!(!archive.exists());
        let mut external = StoreData::default();
        external.sessions.push(SessionRecord::new("outside", "a", "b"));
        write_atomic(&p, &external).unwrap();
        store.data.settings.api_port = 8139;
        store.mark_dirty();
        assert!(store.save().is_err());
        assert!(!archive.exists());
        assert_eq!(Store::load(&p).data.sessions[0].id, "outside");
        std::fs::remove_file(p.with_added_extension("lock")).unwrap();
        std::fs::remove_file(&p).unwrap();
    }
    #[test]
    fn curve_vault_legacy_backup_keeps_missing_scratch_provenance() {
        let raw = r#"{"curve_id":"legacy","slot":3,"original_slot":0,"leaves":[],"created_at":"old"}"#;
        let mut backup: CurveVaultBackup = serde_json::from_str(raw).unwrap();
        assert!(backup.owner.is_none());
        assert!(backup.expected_scratch.is_none());
        assert!(!serde_json::to_value(&backup).unwrap().as_object().unwrap().contains_key("expected_scratch"));
        backup.expected_scratch = Some(vec![("name".to_string(), b"Dewpoint Curve".to_vec())]);
        let serialized = serde_json::to_vec(&backup).unwrap();
        assert_eq!(serde_json::from_slice::<CurveVaultBackup>(&serialized).unwrap(), backup);
    }

    #[test]
    fn failed_atomic_replace_preserves_committed_store_and_removes_only_owned_temp() {
        let p = temp_path("replace-failure");
        let stale = p.with_extension("json.tmp");
        let mut committed = StoreData::default();
        committed.settings.api_port = 8137;
        write_atomic(&p, &committed).unwrap();
        let old_bytes = std::fs::read(&p).unwrap();
        std::fs::write(&stale, b"unrelated old temp").unwrap();

        let mut new = committed.clone();
        new.settings.api_port = 9001;
        let mut attempted = None;
        let err = write_atomic_with(&p, &new, |temp, dest| {
            assert_eq!(temp.parent(), p.parent());
            assert_ne!(temp, stale);
            assert_eq!(dest, p);
            let candidate: StoreData = serde_json::from_slice(&std::fs::read(temp).unwrap()).unwrap();
            assert_eq!(candidate.settings.api_port, 9001);
            attempted = Some(temp.to_path_buf());
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "fixture lock"))
        }).unwrap_err();
        assert!(matches!(err, CoreError::Storage(_)));
        assert_eq!(std::fs::read(&p).unwrap(), old_bytes);
        assert!(!attempted.unwrap().exists());
        assert_eq!(std::fs::read(&stale).unwrap(), b"unrelated old temp");

        // Real replacement over an existing destination must still work.
        write_atomic(&p, &new).unwrap();
        assert_eq!(Store::load(&p).data.settings.api_port, 9001);
        assert_eq!(std::fs::read(&stale).unwrap(), b"unrelated old temp");
        std::fs::remove_file(&p).unwrap();
        std::fs::remove_file(&stale).unwrap();
    }

    #[test]
    fn failed_save_stays_dirty_for_retry() {
        let p = temp_path("dirty-retry");
        let mut store = Store::load(&p);
        std::fs::create_dir(&p).unwrap();
        store.mutate(|data| data.settings.api_port = 9002);
        assert!(store.save_if_dirty().is_err());
        assert!(store.is_dirty());
        assert!(p.is_dir());
        std::fs::remove_dir(&p).unwrap();
        store.save_if_dirty().unwrap();
        assert!(!store.is_dirty());
        assert_eq!(Store::load(&p).data.settings.api_port, 9002);
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn stale_save_preserves_newer_history_settings_and_previous_archive() {
        let path = temp_path("stale-owner");
        let archive = path.with_extension("history.json");
        let mut writer = Store::load(&path);
        writer.data.push_session(SessionRecord::new("first", "a", "b"));
        writer.save().unwrap();
        let mut stale = Store::load(&path);
        writer.data.push_session(SessionRecord::new("second", "c", "d"));
        writer.data.settings.api_port = 9001;
        writer.save().unwrap();
        let active_bytes = std::fs::read(&path).unwrap();
        let archive_bytes = std::fs::read(&archive).unwrap();

        stale.mutate(|d| d.settings.theme = "night".into());
        let result = stale.save_if_dirty();
        let reopened = Store::load(&path);
        assert_eq!(reopened.data.sessions.len(), 2);
        assert_eq!(reopened.data.settings.api_port, 9001);
        assert!(matches!(result, Err(CoreError::Storage(_))));
        assert!(stale.is_dirty());
        assert!(stale.save().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), active_bytes);
        assert_eq!(std::fs::read(&archive).unwrap(), archive_bytes);
        std::fs::remove_file(path.with_added_extension("lock")).unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(archive).unwrap();
    }

    #[test]
    fn busy_store_defers_save_and_recovery_without_rotating_history() {
        let path = temp_path("concurrent-owner");
        let archive = path.with_extension("history.json");
        let marker = path.with_extension("recover");
        let lock_path = path.with_extension("json.lock");
        let mut store = Store::load(&path);
        store.data.push_session(SessionRecord::new("original", "a", "b"));
        store.save().unwrap();
        store.data.push_session(SessionRecord::new("active", "c", "d"));
        store.save().unwrap();
        let active_bytes = std::fs::read(&path).unwrap();
        let archive_bytes = std::fs::read(&archive).unwrap();
        let writer = std::fs::File::options().write(true).create(true).truncate(false).open(&lock_path).unwrap();
        writer.try_lock().unwrap();
        store.mutate(|d| d.sessions.clear());
        assert!(store.save_if_dirty().is_err());
        assert!(store.is_dirty());
        assert!(Store::request_history_recovery(&path).is_err());
        assert!(!marker.exists());
        assert_eq!(std::fs::read(&path).unwrap(), active_bytes);
        assert_eq!(std::fs::read(&archive).unwrap(), archive_bytes);

        drop(writer);
        store.save_if_dirty().unwrap();
        assert!(Store::load(&path).data.sessions.is_empty());
        Store::request_history_recovery(&path).unwrap();
        let writer = std::fs::File::open(&lock_path).unwrap();
        writer.try_lock().unwrap();
        let mut blocked = Store::load(&path);
        blocked.recover_history();
        assert!(blocked.load_warning().is_some());
        assert!(blocked.data.sessions.is_empty());
        assert!(Store::load(&path).data.sessions.is_empty());
        assert!(marker.exists());
        drop(writer);
        let mut retry = Store::load(&path);
        retry.recover_history();
        assert_eq!(retry.data.sessions.len(), 2);
        assert!(!marker.exists());
        retry.mutate(|d| d.settings.api_port = 9003);
        retry.save_if_dirty().unwrap();
        assert_eq!(Store::load(&path).data.settings.api_port, 9003);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(archive).unwrap();
        std::fs::remove_file(lock_path).unwrap();
    }

    #[test]
    fn newer_store_cannot_be_silently_downgraded() {
        let p = temp_path("newer");
        for sessions in [serde_json::json!([]), serde_json::json!({"new": true})] {
            let bytes = serde_json::to_vec(&serde_json::json!({
                "version": STORE_VERSION + 1, "sessions": sessions, "new_field": 17
            })).unwrap();
            std::fs::write(&p, &bytes).unwrap();
            let mut store = Store::load(&p);
            store.mutate(|data| data.settings.api_port = 9004);
            assert!(store.save_if_dirty().is_err());
            assert!(store.save().is_err());
            assert!(store.load_warning().unwrap().contains("newer"));
            assert_eq!(std::fs::read(&p).unwrap(), bytes);
            assert!(!p.with_extension("json.corrupt").exists());
        }
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn unreadable_store_cannot_later_replace_valid_data() {
        let p = temp_path("unreadable");
        std::fs::create_dir(&p).unwrap();
        let mut store = Store::load(&p);
        assert!(store.load_warning().unwrap().contains("Saving disabled"));
        // A temporary I/O failure disappears. This owner must not overwrite
        // the newly accessible existing history with its in-memory defaults.
        std::fs::remove_dir(&p).unwrap();
        let mut valid = StoreData::default();
        valid.settings.api_port = 9003;
        write_atomic(&p, &valid).unwrap();
        let old_bytes = std::fs::read(&p).unwrap();
        store.mutate(|data| data.settings.api_port = 9004);
        assert!(store.save_if_dirty().is_err());
        assert_eq!(std::fs::read(&p).unwrap(), old_bytes);
        assert!(store.is_dirty());
        // A fresh owner can read and use the valid store again.
        let mut reopened = Store::load(&p);
        assert!(reopened.load_warning().is_none());
        assert_eq!(reopened.data.settings.api_port, 9003);
        reopened.mutate(|data| data.settings.api_port = 9005);
        reopened.save_if_dirty().unwrap();
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn corrupt_store_backup_failure_blocks_later_writes() {
        let p = temp_path("backup-failure");
        let raw = b"malformed original bytes";
        std::fs::write(&p, raw).unwrap();
        let mut store = Store::load_with_backup(p.clone(), |dest, bytes| {
            assert_eq!(dest, p);
            assert_eq!(bytes, raw);
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "fixture backup denied"))
        });
        assert!(store.load_warning().unwrap().contains("backup failed"));
        store.mark_dirty();
        assert!(store.save_if_dirty().is_err());
        assert_eq!(std::fs::read(&p).unwrap(), raw);
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn repeated_corruption_backup_never_replaces_prior_evidence() {
        let p = temp_path("repeated-corruption");
        let first = backup_corrupt_store(&p, b"first malformed file").unwrap();
        let second = backup_corrupt_store(&p, b"second malformed file").unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), b"first malformed file");
        assert_eq!(std::fs::read(&second).unwrap(), b"second malformed file");
        std::fs::remove_file(first).unwrap();
        std::fs::remove_file(second).unwrap();
    }

    #[test]
    fn recovery_merges_only_missing_sessions() {
        let path = temp_path("session-recovery");
        let mut store = Store::load(&path);
        store.data.sessions.push(crate::session::SessionRecord::new("old","a","b"));
        store.save().unwrap();
        store.data.sessions.clear();
        store.save().unwrap();
        Store::request_history_recovery(&path).unwrap();
        store.data.sessions.push(crate::session::SessionRecord::new("new","c","d"));
        store.save().unwrap();
        let mut next = Store::load(&path);
        next.recover_history();
        assert_eq!(Store::load(&path).data.sessions.len(), 2);
        assert!(!path.with_extension("recover").exists());
        let _ = std::fs::remove_file(path.with_extension("history.json"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn interrupted_legacy_copy_never_publishes_partial_destination() {
        let root = std::env::temp_dir().join(format!("dewpoint-migrate-test-{}", uuid::Uuid::new_v4()));
        let legacy = root.join("DabAI");
        let modern = root.join("Dewpoint");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("store.json"), b"existing history").unwrap();
        std::fs::write(legacy.join("voice.json"), b"voice preferences").unwrap();
        let chosen = migrate_legacy_dir_with(modern.clone(), legacy.clone(), |from, to| {
            if from.file_name().unwrap() == "voice.json" {
                std::fs::write(to, b"partial")?;
                return Err(std::io::Error::other("copy interrupted"));
            }
            std::fs::copy(from, to)
        });
        assert_eq!(chosen, legacy);
        assert!(!modern.exists());
        assert_eq!(std::fs::read(legacy.join("store.json")).unwrap(), b"existing history");
        assert_eq!(std::fs::read(legacy.join("voice.json")).unwrap(), b"voice preferences");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(migrate_legacy_dir(modern.clone(), legacy.clone()), modern);
        assert_eq!(std::fs::read(modern.join("voice.json")).unwrap(), b"voice preferences");
        assert_eq!(std::fs::read(legacy.join("store.json")).unwrap(), b"existing history");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn future_history_archive_is_never_restored_or_overwritten() {
        let path = temp_path("future-history");
        let archive = path.with_extension("history.json");
        let marker = path.with_extension("recover");
        let mut store = Store::load(&path);
        store.data.sessions.push(crate::session::SessionRecord::new("old", "a", "b"));
        store.save().unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut future = StoreData::default();
        future.version = STORE_VERSION + 1;
        future.sessions.push(crate::session::SessionRecord::new("future", "c", "d"));
        write_atomic(&archive, &future).unwrap();
        let archive_bytes = std::fs::read(&archive).unwrap();
        assert_eq!(Store::request_history_recovery(&path).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
        assert!(!marker.exists());
        // Archive may change after a prior request was queued.
        std::fs::write(&marker, b"").unwrap();
        let mut reopened = Store::load(&path);
        reopened.recover_history();
        assert_eq!(reopened.data.sessions.len(), 1);
        assert!(reopened.load_warning().unwrap().contains("newer"));
        assert!(marker.exists());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read(&archive).unwrap(), archive_bytes);
        std::fs::remove_file(&marker).unwrap();
        store.mutate(|data| data.sessions.clear());
        assert!(store.save_if_dirty().is_err());
        assert!(store.is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read(&archive).unwrap(), archive_bytes);
        std::fs::remove_file(&archive).unwrap();
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn recovery_over_capacity_does_not_mutate_or_commit_history() {
        let path = temp_path("history-capacity");
        let archive = path.with_extension("history.json");
        let marker = path.with_extension("recover");
        let mut data = StoreData::default();
        for n in 0..MAX_STORED_SESSIONS {
            data.sessions.push(crate::session::SessionRecord::new(format!("{n}"), "a", "b"));
        }
        write_atomic(&path, &data).unwrap();
        let mut backup = StoreData::default();
        backup.sessions.push(crate::session::SessionRecord::new("missing", "a", "b"));
        write_atomic(&archive, &backup).unwrap();
        let original = std::fs::read(&path).unwrap();
        Store::request_history_recovery(&path).unwrap();
        let mut store = Store::load(&path);
        store.recover_history();
        assert_eq!(store.data.sessions.len(), MAX_STORED_SESSIONS);
        assert!(store.load_warning().unwrap().contains("capacity"));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(marker.exists());
        std::fs::remove_file(marker).unwrap();
        std::fs::remove_file(archive).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn roundtrip_and_atomic_save() {
        let p = temp_path("rt");
        let mut store = Store::load(&p);
        assert_eq!(store.data.version, STORE_VERSION);
        let c = Curve::new("my-curve", "My Curve", vec![Keyframe::new(0.0, 460.0, Interp::Smooth), Keyframe::new(20.0, 510.0, Interp::Linear)], 45.0);
        store.mutate(|d| {
            d.upsert_curve(c.clone()).unwrap();
            assert!(d.upsert_curve(c.clone()).is_ok());
            assert_eq!(d.curves.len(), 1);
        });
        // builtin id collision is rejected
        let mut d = StoreData::default();
        let mut sneaky = c.clone();
        sneaky.id = "step-down".into();
        assert!(d.upsert_curve(sneaky).is_err());
        // save + reload
        store.save().unwrap();
        assert!(!store.is_dirty());
        let again = Store::load(&p);
        assert_eq!(again.data.curves.len(), 1);
        assert_eq!(again.data.curves[0].name, "My Curve");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn legacy_store_without_led_loads_and_led_fields_roundtrip() {
        let p = temp_path("led");
        let legacy = r#"{"version":2,"sessions":[],"curves":[],"unlocked":{},"settings":{}}"#;
        std::fs::write(&p, legacy).unwrap();
        let mut store = Store::load(&p);
        assert_eq!(store.data.led, LedPrefs::default());
        assert!(store.data.led_shows.is_empty());
        store.data.led.kind = LanternKind::Aurora;
        store.data.led.auto_session_led = true;
        store.data.led.schedule.enabled = true;
        store.data.led.schedule.start_hm = "21:30".into();
        store.data.led.params.speed = 2.0;
        store.mark_dirty();
        store.save().unwrap();
        let again = Store::load(&p);
        assert_eq!(again.data.led.kind, LanternKind::Aurora);
        assert!(again.data.led.auto_session_led);
        assert!(again.data.led.schedule.enabled);
        assert_eq!(again.data.led.schedule.start_hm, "21:30");
        assert_eq!(again.data.led.schedule.end_hm, "23:00");
        assert_eq!(again.data.led.params.speed, 2.0);
        // Partial led objects fill missing fields with defaults.
        let partial = r#"{"led":{"auto_session_led":true,"schedule":{"enabled":true,"start_hm":"08:00","end_hm":"09:00"}}}"#;
        let parsed: StoreData = serde_json::from_str(partial).unwrap();
        assert!(parsed.led.auto_session_led);
        assert_eq!(parsed.led.kind, LanternKind::Static);
        assert!(parsed.led.schedule.enabled);
        assert_eq!(parsed.led.schedule.start_hm, "08:00");
        assert_eq!(parsed.led.schedule.kind, LanternKind::Static);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn last_device_family_defaults_to_peak_and_roundtrips() {
        use crate::fields::DeviceFamily;
        let legacy: StoreData = serde_json::from_str(r#"{"settings":{}}"#).unwrap();
        assert_eq!(legacy.settings.last_device_family, DeviceFamily::Peak);
        assert_eq!(Settings::default().last_device_family, DeviceFamily::Peak);
        for (family, wire) in [(DeviceFamily::Peak, "\"peak\""), (DeviceFamily::Proxy, "\"proxy\""), (DeviceFamily::Carta, "\"carta\"")] {
            let mut d = StoreData::default();
            d.settings.last_device_family = family;
            let json = serde_json::to_string(&d).unwrap();
            assert!(json.contains(&format!("\"last_device_family\":{wire}")), "{json}");
            let back: StoreData = serde_json::from_str(&json).unwrap();
            assert_eq!(back.settings.last_device_family, family);
        }
        let p = temp_path("family");
        let mut store = Store::load(&p);
        store.mutate(|d| d.settings.last_device_family = DeviceFamily::Proxy);
        store.save().unwrap();
        assert_eq!(Store::load(&p).data.settings.last_device_family, DeviceFamily::Proxy);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn corrupt_store_recovers() {
        let p = temp_path("corrupt");
        std::fs::write(&p, b"{not json").unwrap();
        let store = Store::load(&p);
        assert!(store.data.sessions.is_empty());
        assert_eq!(store.data.version, STORE_VERSION);
        assert!(p.with_extension("json.corrupt").exists());
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("json.corrupt"));
    }

    #[test]
    fn unique_names_and_all_curves() {
        let mut d = StoreData::default();
        let builtin_count = Curve::builtin_presets().len();
        assert_eq!(d.all_curves().len(), builtin_count);
        let mut c = Curve::new("", "Step Down", vec![Keyframe::new(0.0, 460.0, Interp::Linear), Keyframe::new(10.0, 500.0, Interp::Linear)], 30.0);
        c.id = "step-down-2".into();
        d.upsert_curve(c).unwrap();
        assert_eq!(d.all_curves().len(), builtin_count + 1);
        assert!(d.find_curve("step-down").unwrap().builtin);
        assert!(d.delete_curve("step-down-2"));
        assert!(!d.delete_curve("step-down"));
        assert_eq!(d.unique_curve_name("Decay", None), "Decay 2");
        assert_eq!(d.unique_curve_name("Fresh", None), "Fresh");
        // auto id dedupe
        let mk = |name: &str| Curve::new("", name, vec![Keyframe::new(0.0, 460.0, Interp::Linear), Keyframe::new(10.0, 500.0, Interp::Linear)], 30.0);
        d.upsert_curve(mk("Twice")).unwrap();
        d.upsert_curve(mk("Twice")).unwrap();
        assert_eq!(d.curves.len(), 2);
        assert_ne!(d.curves[0].id, d.curves[1].id);
    }
}
