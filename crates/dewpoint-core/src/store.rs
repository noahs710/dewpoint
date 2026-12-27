use crate::achievements::{self, Counters};
use crate::codec::Rgb;
use crate::curve::{Curve, CURVE_NAME_MAX};
use crate::error::CoreError;
use crate::lantern::{LanternKind, LedParams};
use crate::led_show::LedShow;
use crate::session::SessionRecord;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const STORE_VERSION: u32 = 2;
pub const MAX_STORED_SESSIONS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupDevice {
    pub id: String,
    pub name: String,
}

/// Microphone the user picked for speech control. None follows the Windows default input.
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
        v.extend(self.curves.iter().cloned());
        v
    }

    pub fn find_curve(&self, id: &str) -> Option<Curve> {
        self.curves
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .or_else(|| Curve::builtin_presets().into_iter().find(|c| c.id == id))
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

/// One-time move of the pre-rename DabAI folder so existing sessions and curves carry over.
fn migrate_legacy_dir(new_dir: PathBuf, legacy_dir: PathBuf) -> PathBuf {
    if !new_dir.exists() && legacy_dir.is_dir() {
        if std::fs::create_dir_all(&new_dir).is_ok() {
            if let Ok(entries) = std::fs::read_dir(&legacy_dir) {
                for entry in entries.flatten() {
                    let from = entry.path();
                    if from.is_file() {
                        if let Some(name) = from.file_name() {
                            let _ = std::fs::copy(&from, new_dir.join(name));
                        }
                    }
                }
            }
        }
    }
    new_dir
}

pub fn default_store_path() -> PathBuf {
    data_dir().join("store.json")
}

#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
    pub data: StoreData,
    dirty: bool,
}

impl Store {
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let data = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<StoreData>(&bytes) {
                Ok(mut d) => {
                    d.version = STORE_VERSION;
                    d
                }
                Err(e) => {
                    tracing::warn!("store at {} is corrupt ({e}); keeping a backup as .corrupt and starting fresh", path.display());
                    let _ = std::fs::copy(&path, path.with_extension("json.corrupt"));
                    StoreData::default()
                }
            },
            Err(_) => StoreData::default(),
        };
        Self { path, data, dirty: false }
    }

    pub fn load_default() -> Self {
        Self::load(default_store_path())
    }

    pub fn load_in_memory() -> Self {
        Self { path: PathBuf::new(), data: StoreData::default(), dirty: false }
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
        if self.path.as_os_str().is_empty() {
            self.dirty = false;
            return Ok(());
        }
        write_atomic(&self.path, &self.data)?;
        self.dirty = false;
        Ok(())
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

pub fn write_atomic(path: &Path, data: &StoreData) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CoreError::Storage(format!("create dir {}: {e}", parent.display())))?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(data).map_err(|e| CoreError::Storage(e.to_string()))?;
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp).map_err(|e| CoreError::Storage(format!("create temp store: {e}")))?;
        f.write_all(&bytes).map_err(|e| CoreError::Storage(format!("write temp store: {e}")))?;
        f.sync_all().ok();
    }
    if std::fs::rename(&tmp, path).is_err() {
        // Windows can fail a rename over an existing/locked file; fall back to copy.
        std::fs::copy(&tmp, path).map_err(|e| CoreError::Storage(format!("replace store: {e}")))?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::{Keyframe, Interp};

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("dewpoint-store-test-{}-{name}.json", uuid::Uuid::new_v4()))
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
