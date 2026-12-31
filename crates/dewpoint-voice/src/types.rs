//! Public data types for the voice control engine.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Shortest session lengthcartaoint accepts for a profile or timed carta, in seconds
/// (matches `dewpoint_core::fields::UI_DURATION_MIN_S`).
pub const DAB_MIN_DURATION_S: u32 = 15;
/// Longest session lengthcartaoint accepts for a profile or timed carta, in seconds
/// (matches `dewpoint_core::fields::UI_DURATION_MAX_S`).
pub const DAB_MAX_DURATION_S: u32 = 120;

/// Clamps a requested carta length into the device-safe range.
pub fn clamp_dab_duration(requested_s: u32) -> u32 {
    requested_s.clamp(DAB_MIN_DURATION_S, DAB_MAX_DURATION_S)
}

/// Read-only questions answered from the current observed app/device snapshot.
/// These never request a device command, mutation, or synthetic telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceStatusQuery {
    WeekBest, PreviousProfile, LatestScore, SavedSlot(u8),
    Battery,
    Temperature,
    Session,
    Device,
    Profile,
    Theme,
}

/// Safe, local appearance preferences that voice may change directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppPreference {
    Captions,
    HighContrast,
    ReducedMotion,
    LargeHud,
    Ambient,
    Humor,
}

/// Read-only history filters that voice may select.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryFilterVoice {
    All,
    Profiles,
    Curves,
}

/// A control command recognized from a spoken phrase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VoiceCommand {
    HandsFree(crate::HandsFree),
    StartSession,
    /// Start the active flash profile now while overriding only the session length
    /// (temperature stays the profile's own). `duration_s` is the requested length; use
    /// [`clamp_dab_duration`] for the effective device-range value.
    StartDabTimed { duration_s: u32 },
    /// Review-only request specifying both temperature (Fahrenheit) and time.
    /// Host must not execute or persist it via a generic command route.
    StartDabSpecified { temp_f: f64, duration_s: u32 },
    StopSession,
    Boost,
    /// Temperature delta in degrees Fahrenheit (may be negative).
    AddTemp(f64),
    /// Time delta in seconds (may be negative).
    AddTime(f64),
    /// Absolute target temperature in degrees Fahrenheit.
    SetTemp(f64),
    /// Absolute time value in seconds.
    SetTime(f64),
    /// Zero-based profile slot: 0..=3 (spoken "profile one".."profile four").
    SelectSlot(u8),
    /// Run a named curve; the string holds name keywords ("step down", "cold start").
    /// None means the active/current curve ("run active curve", "run curve").
    RunCurve(Option<String>),
    StopCurve,
    LanternOn,
    LanternOff,
    /// Lantern effect id: static, breathing, flicker, campfire, night_light,
    /// rainbow, waterfall, disco, aurora, pulse, strobe, fireworks, meteor,
    /// tide, glitter.
    LanternSelect(String),
    /// Absolute LED brightness channel value (0..=255; callers clamp to the device range).
    SetBrightness(u8),
    BrightnessUp,
    BrightnessDown,
    /// Speed up the active LED animation.
    LedSpeedUp,
    /// Slow down the active LED animation.
    LedSpeedDown,
    /// Run a named LED show; the string holds name keywords. None means the first show.
    RunLedShow(Option<String>),
    StopLedShow,
    /// Auto session glow: lantern turns on with a session and off when it ends.
    AutoSessionGlow(bool),
    /// LED palette id or name keywords ("ocean", "neon").
    SetPalette(String),
    Scan,
    Disconnect,
    /// Tab id: dashboard, curves, profiles, lantern, sessions, achievements, settings.
    OpenTab(String),
    OpenHud,
    CloseHud,
    /// Move/open the HUD to a screen position preset (clears any pixel offset).
    MoveHud(HudPosition),
    /// Relative HUD move in physical pixels (right/down positive, left/up negative).
    NudgeHud { dx: i32, dy: i32 },
    /// Return the HUD to its default anchor and clear any pixel offset.
    ResetHudPosition,
    ShowScores,
    ReadStatus(VoiceStatusQuery),
    PowerOff,
    Sleep,
    Mute,
    Unmute,
    /// Switch to a named built-in theme (canonical theme id, e.g. "nord").
    SetTheme(String),
    NextTheme,
    PreviousTheme,
    /// Toggle or explicitly set a local appearance preference (`on: None` toggles).
    SetPreference { option: AppPreference, on: Option<bool> },
    /// Typography size: 0 standard, 1 compact, 2 large.
    SetTextSize(u8),
    /// Spoken reply length: 0 normal, 1 short, 2 detailed.
    SetReplyLength(u8),
    OpenDevicePicker,
    ShowShortcuts,
    OpenCommandPalette,
    CloseDialog,
    ShowDailyChallenge,
    OpenLastSession,
    FilterHistory(HistoryFilterVoice),
}

/// Lifecycle state of the voice engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceState {
    Off,
    Starting,
    Listening,
    Muted,
    NoMic,
    PermissionDenied,
    Unsupported,
    Error,
}

impl std::fmt::Display for VoiceState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            VoiceState::Off => "off",
            VoiceState::Starting => "starting",
            VoiceState::Listening => "listening",
            VoiceState::Muted => "muted",
            VoiceState::NoMic => "no microphone",
            VoiceState::PermissionDenied => "permission denied",
            VoiceState::Unsupported => "unsupported",
            VoiceState::Error => "error",
        };
        f.write_str(text)
    }
}

/// Screen position for the HUD overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HudPosition {
    TopCenter,
    MiddleLeft,
    MiddleRight,
    BottomCenter,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

impl std::fmt::Display for HudPosition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            HudPosition::TopCenter => "top center",
            HudPosition::MiddleLeft => "middle left",
            HudPosition::MiddleRight => "middle right",
            HudPosition::BottomCenter => "bottom center",
            HudPosition::TopLeft => "top left",
            HudPosition::TopRight => "top right",
            HudPosition::BottomLeft => "bottom left",
            HudPosition::BottomRight => "bottom right",
            HudPosition::Center => "center",
        })
    }
}

/// Shortest selectable phrase window after the wake word, in milliseconds.
pub const MIN_PHRASE_WINDOW_MS: u64 = 1_500;
/// Longest selectable phrase window after the wake word, in milliseconds.
pub const MAX_PHRASE_WINDOW_MS: u64 = 10_000;
/// Step for adjusting the phrase window, in milliseconds.
pub const PHRASE_WINDOW_STEP_MS: u64 = 500;
/// Default phrase window after the wake word, in milliseconds.
pub const DEFAULT_PHRASE_WINDOW_MS: u64 = 4_000;

fn default_wake_enabled() -> bool {
    true
}

fn default_wake_word() -> String {
    crate::parser::DEFAULT_WAKE_WORD.to_string()
}

fn default_phrase_window_ms() -> u64 {
    DEFAULT_PHRASE_WINDOW_MS
}

fn default_hud_anchor() -> String {
    DEFAULT_HUD_ANCHOR.to_string()
}

/// Default HUD anchor preset (ids shared with `HudPlacement` in the app).
pub const DEFAULT_HUD_ANCHOR: &str = "top_right";
/// HUD anchor ids accepted in preferences.
pub const HUD_ANCHORS: &[&str] = &["top_left", "top_center", "top_right", "middle_left", "center", "middle_right", "bottom_left", "bottom_center", "bottom_right"];
/// Largest HUD pixel offset magnitude kept in preferences; the window is clamped to the work area.
pub const MAX_HUD_OFFSET_PX: i32 = 10_000;

/// Local start review policy. Fresh voice preferences default to Direct but
/// capture itself still requires explicit enable. The enum's serde default
/// preserves Confirmation for an older saved record missing this field.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceStartMode {
    #[default]
    Confirm,
    Direct,
}

/// User-adjustable voice options. Persisted as JSON by the host; applied live to a running engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicePrefs {
    #[serde(default)]
    pub aliases:std::collections::BTreeMap<String,String>,
    /// Optional personal vocabulary words passed to the local recognizer as a
    /// bounded hint. Never interpreted as commands; independent parser decides.
    #[serde(default)]
    pub vocabulary:Vec<String>,
    /// Require the wake word before any command is accepted. Default on.
    #[serde(default = "default_wake_enabled")]
    pub wake_enabled: bool,
    /// Missing field in old serialized preferences migrates conservatively.
    #[serde(default)]
    pub start_mode: VoiceStartMode,
    /// Wake word id from [`crate::parser::WAKE_WORDS`].
    #[serde(default = "default_wake_word")]
    pub wake_word: String,
    /// Optional per-family wake override; absent uses the family default (or legacy custom).
    #[serde(default)]
    pub puffco_wake_word: Option<String>,
    #[serde(default)]
    pub carta_wake_word: Option<String>,
    /// How long a wake-only phrase arms the engine for a follow-up command, in milliseconds.
    #[serde(default = "default_phrase_window_ms")]
    pub phrase_window_ms: u64,
    /// HUD anchor preset id (`top_right`, `bottom_left`, ...). Presets and offsets persist with voice options.
    #[serde(default = "default_hud_anchor")]
    pub hud_anchor: String,
    /// Accumulated HUD pixel offset `[dx, dy]` from the anchor placement (physical pixels).
    #[serde(default)]
    pub hud_offset: [i32; 2],
}

impl Default for VoicePrefs {
    fn default() -> Self {
        Self {
            aliases:Default::default(),
            vocabulary:Default::default(),
            wake_enabled: true,
            start_mode: VoiceStartMode::Direct,
            wake_word: default_wake_word(),
            puffco_wake_word: None,
            carta_wake_word: None,
            phrase_window_ms: DEFAULT_PHRASE_WINDOW_MS,
            hud_anchor: default_hud_anchor(),
            hud_offset: [0, 0],
        }
    }
}

impl VoicePrefs {
    pub fn valid_alias(phrase:&str, target:&str)->bool {
        phrase.len()<=40 && (1..=5).contains(&phrase.split_whitespace().count()) &&
        phrase.split_whitespace().all(|w|w.bytes().all(|c|c.is_ascii_lowercase()) && !matches!(w,"start"|"stop"|"begin"|"heat"|"confirm"|"cancel"|"never"|"not"|"no"|"mute"|"unmute")) &&
        phrase.split_whitespace().collect::<Vec<_>>().join(" ")==phrase &&
        crate::parse_command(phrase).is_none() &&
        !matches!(crate::HandsFree::parse(phrase), Some(crate::HandsFree::Pause | crate::HandsFree::Resume | crate::HandsFree::Cancel)) &&
        matches!(target,"battery"|"temperature"|"open history"|"open settings"|"open hud"|"best session this week"|"slot one"|"slot two"|"slot three"|"slot four")
    }
    pub fn family_default(carta: bool) -> &'static str { if carta { "carta" } else { "puffco" } }

    pub fn effective_wake(&self, carta: bool) -> String {
        let override_word = if carta { &self.carta_wake_word } else { &self.puffco_wake_word };
        if let Some(word) = override_word { return word.clone(); }
        // Old built-in selections represented a device default, not an explicit override.
        if crate::parser::wake_word(&self.wake_word.to_ascii_lowercase()).is_some() {
            Self::family_default(carta).into()
        } else {
            crate::parser::custom_wake_phrase(&self.wake_word).unwrap_or_else(|| Self::family_default(carta).into())
        }
    }

    pub fn for_family(&self, carta: bool) -> Self {
        let mut prefs = self.clone();
        prefs.wake_word = self.effective_wake(carta);
        prefs
    }

    pub fn set_family_wake(&mut self, carta: bool, phrase: &str) -> bool {
        let Some(phrase) = crate::parser::custom_wake_phrase(phrase) else { return false; };
        if carta { self.carta_wake_word = Some(phrase); } else { self.puffco_wake_word = Some(phrase); }
        true
    }

    /// Compare only the active recognition policy. Call on resolved preferences
    /// (after `for_family`) when applying a connected-device family selection.
    /// HUD placement and inactive-family overrides must not consume a wake or
    /// retire queued commands.
    pub fn valid_vocabulary_word(word: &str) -> bool {
        (2..=16).contains(&word.len()) && word.bytes().all(|c| c.is_ascii_lowercase())
            && !matches!(word, "start"|"stop"|"begin"|"heat"|"confirm"|"cancel"|"never"|"not"|"no"|"mute"|"unmute"|"open"|"close"|"set"|"run"|"scan"|"power"|"sleep"|"turn"|"move"|"add"|"show"|"launch"|"abort"|"resume"|"dab"|"session"|"sesh")
    }
    pub fn vocabulary_words(text: &str) -> Vec<String> {
        let mut seen = std::collections::BTreeSet::new();
        text.split(|ch: char| !ch.is_ascii_alphabetic())
            .map(str::to_ascii_lowercase)
            .filter(|word| Self::valid_vocabulary_word(word) && seen.insert(word.clone()))
            .take(12)
            .collect()
    }
    pub fn same_recognition_options(&self, other: &Self) -> bool {
        self.aliases==other.aliases && self.vocabulary == other.vocabulary && self.wake_enabled == other.wake_enabled
            && self.start_mode == other.start_mode
            && self.wake_word == other.wake_word
            && self.phrase_window_ms == other.phrase_window_ms
    }

    /// Clamps the phrase window to the supported range and step, and replaces unknown wake words.
    pub fn sanitized(mut self) -> Self {
        self.aliases.retain(|name,target|Self::valid_alias(name,target));
        self.aliases = std::mem::take(&mut self.aliases).into_iter().take(12).collect();
        let mut seen = std::collections::BTreeSet::new();
        self.vocabulary.retain(|word| Self::valid_vocabulary_word(word) && seen.insert(word.clone()));
        self.vocabulary.truncate(12);
        let clamped = self.phrase_window_ms.clamp(MIN_PHRASE_WINDOW_MS, MAX_PHRASE_WINDOW_MS);
        let rounded = ((clamped + PHRASE_WINDOW_STEP_MS / 2) / PHRASE_WINDOW_STEP_MS)
            * PHRASE_WINDOW_STEP_MS;
        self.phrase_window_ms = rounded.clamp(MIN_PHRASE_WINDOW_MS, MAX_PHRASE_WINDOW_MS);
        let trimmed = self.wake_word.trim().to_string();
        if trimmed.is_empty() {
            self.wake_word = default_wake_word();
        } else {
            self.wake_word = trimmed;
        }
        self.puffco_wake_word = self.puffco_wake_word.as_deref().and_then(crate::parser::custom_wake_phrase);
        self.carta_wake_word = self.carta_wake_word.as_deref().and_then(crate::parser::custom_wake_phrase);
        if !HUD_ANCHORS.contains(&self.hud_anchor.as_str()) {
            self.hud_anchor = default_hud_anchor();
        }
        self.hud_offset[0] = self.hud_offset[0].clamp(-MAX_HUD_OFFSET_PX, MAX_HUD_OFFSET_PX);
        self.hud_offset[1] = self.hud_offset[1].clamp(-MAX_HUD_OFFSET_PX, MAX_HUD_OFFSET_PX);
        self
    }

    /// Phrase window as a duration.
    pub fn phrase_window(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.phrase_window_ms)
    }

    /// A missing file represents fresh preferences. An existing but invalid or
    /// unreadable file fails closed to confirmation (never silently Direct).
    pub fn load(path: &Path) -> Self {
        let fallback = || Self { start_mode: VoiceStartMode::Confirm, ..Self::default() };
        match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<VoicePrefs>(&bytes).map(VoicePrefs::sanitized).unwrap_or_else(|_| fallback()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => fallback(),
        }
    }

    /// Writes preferences atomically (temp file in the same folder, then rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let prefs = self.clone().sanitized();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = std::path::PathBuf::from(tmp);
        let bytes = serde_json::to_vec_pretty(&prefs)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod family_wake_tests {
    use super::*;
    #[test]
    fn defaults_and_independent_custom_wake_round_trip() {
        let mut prefs = VoicePrefs::default();
        assert_eq!(prefs.effective_wake(false), "puffco");
        assert_eq!(prefs.effective_wake(true), "carta");
        assert!(prefs.set_family_wake(false, "Opal Assistant"));
        assert!(prefs.set_family_wake(true, "Blue Moon"));
        assert_eq!(prefs.effective_wake(false), "opal assistant");
        assert_eq!(prefs.effective_wake(true), "blue moon");
        assert!(!prefs.set_family_wake(true, "boost"));
        assert!(!prefs.set_family_wake(true, "  "));
        let saved = serde_json::to_string(&prefs).unwrap();
        let mut back: VoicePrefs = serde_json::from_str(&saved).unwrap();
        assert_eq!(back.for_family(false).wake_word, "opal assistant");
        assert!(back.set_family_wake(true, "carta"));
        assert_eq!(back.effective_wake(true), "carta");
        assert_eq!(back.effective_wake(false), "opal assistant");
    }
    #[test]
    fn fresh_start_mode_is_direct_but_legacy_and_explicit_confirm_are_preserved() {
        let old: VoicePrefs = serde_json::from_str(r#"{"wake_word":"puffco"}"#).unwrap();
        assert_eq!(old.start_mode, VoiceStartMode::Confirm);
        let new = VoicePrefs::default();
        assert_eq!(new.start_mode, VoiceStartMode::Direct);
        assert_eq!(VoiceStartMode::default(), VoiceStartMode::Confirm, "serde migration default");
        assert!(!old.same_recognition_options(&new));
        for prefs in [old, new] {
            assert_eq!(serde_json::from_str::<VoicePrefs>(&serde_json::to_string(&prefs).unwrap()).unwrap(), prefs);
        }
        let explicit: VoicePrefs = serde_json::from_str(r#"{"start_mode":"confirm"}"#).unwrap();
        assert_eq!(explicit.start_mode, VoiceStartMode::Confirm);
    }
    #[test]
    fn legacy_default_selects_family_but_custom_is_preserved() {
        let legacy: VoicePrefs = serde_json::from_str(r#"{"wake_word":"puffco"}"#).unwrap();
        assert_eq!(legacy.effective_wake(true), "carta");
        let legacy: VoicePrefs = serde_json::from_str(r#"{"wake_word":"Dab AI"}"#).unwrap();
        assert_eq!(legacy.effective_wake(false), "dab ai");
    }
}
/// Scores collected from the selected Whisper hypothesis; NOT calibrated
/// probabilities of word correctness, command intent or wake identity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalTokenScores {
    pub mean: f32,
    pub minimum: f32,
    pub count: u32,
}
impl LocalTokenScores {
    pub fn checked(mean: f32, minimum: f32, count: u32) -> Option<Self> {
        (count > 0 && count <= 16384 && mean.is_finite() && minimum.is_finite()
            && (0.0..=1.0).contains(&mean) && (0.0..=mean).contains(&minimum))
            .then_some(Self { mean, minimum, count })
    }
    pub fn diagnostic(self) -> String {
        format!("Whisper uncalibrated token scores (not command confidence): mean {:.2}, min {:.2}, {} tokens.", self.mean, self.minimum, self.count)
    }
}

/// One decoder result. Metadata is display-only; parsing sees the unchanged text.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalTranscript {
    pub text: String,
    pub scores: Option<LocalTokenScores>,
}
impl From<String> for LocalTranscript {
    fn from(text: String) -> Self { Self { text, scores: None } }
}
impl From<&str> for LocalTranscript {
    fn from(text: &str) -> Self { text.to_owned().into() }
}

/// Snapshot of the engine, cheap to clone for UI polling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceStatus {
    pub state: VoiceState,
    /// Human reacartale message when not listening, or error/recovery info.
    pub detail: String,
    /// Last finalized phrase from the recognizer (whether or not it was a command).
    pub last_phrase: Option<String>,
    /// Increments for every finalized phrase, so UIs can notice a repeated phrase.
    #[serde(default)]
    pub last_phrase_seq: u64,
    /// Reacartale label of the last executed command.
    pub last_command: Option<String>,
    pub last_command_at: Option<std::time::SystemTime>,
    /// Normalized microphone level in 0..=1 for a level meter (0 when unknown/muted).
    pub input_level: f32,
    /// Recognition engine identifier.
    pub engine: String,
    /// Live (not yet finalized) hypothesis from the recognizer, for a live caption.
    pub partial_phrase: Option<String>,
    /// Whether the wake word gate is enabled.
    pub wake_enabled: bool,
    /// Active wake word id; when `wake_enabled` is false commands use the legacy ungated parser.
    pub wake_word: String,
    /// Phrase window after the wake word, in milliseconds.
    pub phrase_window_ms: u64,
    /// True while a wake-only phrase is waiting for its follow-up command.
    pub wake_armed: bool,
    /// Remaining time in the armed phrase window, in milliseconds (0 when not armed).
    pub wake_armed_remaining_ms: u64,
}

/// Emitted for every accepted voice command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceEvent {
    pub command: VoiceCommand,
    pub phrase: String,
}

/// Exact lexical evidence for an explicitly selected direct-start mode.
/// Even ExactLiteral is a proposal, not a command or execution authorization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceStartEvidence {
    ExactLiteral,
    ReviewOnly,
}

/// Evidence for a stop request. A follow-up can only target the host's
/// still-current scope from a preceding admitted Start; never a new device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceStopEvidence {
    Addressed,
    FollowupAfterStart,
    /// Explicit Stop without a reliable wake; only for a verified, already active session.
    ActiveSessionStop,
    NotStop,
}

/// Local recognizer proposal for explicit manual review only. Never submit it
/// to an ordinary voice command dispatcher or device-control route.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceReviewEvent {
    pub command: VoiceCommand,
    pub start_evidence: VoiceStartEvidence,
    pub stop_evidence: VoiceStopEvidence,
    /// Recognition policy captured before publication; cannot be promoted by a later toggle.
    pub start_mode: VoiceStartMode,
    pub phrase: String,
    /// Conservative host-side earliest capture estimate, not decode completion.
    pub utterance_started_at: std::time::Instant,
    pub emitted_at: std::time::Instant,
}

/// An exact explicitly addressed decision on a previously reviewed start.
/// The host owns proposal identity, expiry, physical admission and execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceReviewDecision {
    ConfirmStart,
    CancelStart,
    /// A later non-command utterance invalidates a pending proposal.
    Invalidate,
}

/// Distinct from ordinary commands or review proposals. This is never proof
/// that a start is admitted or has taken place; it is only the spoken decision.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceReviewDecisionEvent {
    pub decision: VoiceReviewDecision,
    pub phrase: String,
    /// Conservative host-side earliest capture estimate, including buffered
    /// PCM and pre-roll; distinct from the later inference/publication time.
    pub utterance_started_at: std::time::Instant,
    pub emitted_at: std::time::Instant,
}

/// Reacartale one-line label for a command (used for last_command and logs).
pub fn command_label(command: &VoiceCommand) -> String {
    match command {
        VoiceCommand::StartSession => "Start session".to_string(),
        VoiceCommand::StartDabTimed { duration_s } => {
            let effective = clamp_dab_duration(*duration_s);
            if effective == *duration_s {
                format!("Start dab for {effective} s")
            } else {
                format!("Start dab for {effective} s (clamped from {duration_s} s)")
            }
        }
        VoiceCommand::StartDabSpecified { temp_f, duration_s } => format!("Review dab at {} F for {duration_s} s", format_delta(*temp_f)),
        VoiceCommand::StopSession => "Stop session".to_string(),
        VoiceCommand::Boost => "Boost".to_string(),
        VoiceCommand::AddTemp(d) if *d >= 0.0 => format!("Add {} F", format_delta(*d)),
        VoiceCommand::AddTemp(d) => format!("Subtract {} F", format_delta(-*d)),
        VoiceCommand::AddTime(d) if *d >= 0.0 => format!("Add {} s", format_delta(*d)),
        VoiceCommand::AddTime(d) => format!("Subtract {} s", format_delta(-*d)),
        VoiceCommand::SetTemp(t) => format!("Set temp to {} F", format_delta(*t)),
        VoiceCommand::SetTime(t) => format!("Set time to {} s", format_delta(*t)),
        VoiceCommand::SelectSlot(slot) => format!("Select profile {}", slot.saturating_add(1)),
        VoiceCommand::RunCurve(Some(name)) => format!("Run curve: {name}"),
        VoiceCommand::RunCurve(None) => "Run active curve".to_string(),
        VoiceCommand::StopCurve => "Stop curve".to_string(),
        VoiceCommand::LanternOn => "Lantern on".to_string(),
        VoiceCommand::LanternOff => "Lantern off".to_string(),
        VoiceCommand::LanternSelect(effect) => format!("Lantern: {effect}"),
        VoiceCommand::SetBrightness(value) => format!("Set brightness to {value}"),
        VoiceCommand::BrightnessUp => "Brighter".to_string(),
        VoiceCommand::BrightnessDown => "Dimmer".to_string(),
        VoiceCommand::LedSpeedUp => "Lights faster".to_string(),
        VoiceCommand::LedSpeedDown => "Lights slower".to_string(),
        VoiceCommand::RunLedShow(Some(name)) => format!("Run LED show: {name}"),
        VoiceCommand::RunLedShow(None) => "Run LED show".to_string(),
        VoiceCommand::StopLedShow => "Stop LED show".to_string(),
        VoiceCommand::AutoSessionGlow(true) => "Session glow on".to_string(),
        VoiceCommand::AutoSessionGlow(false) => "Session glow off".to_string(),
        VoiceCommand::SetPalette(id) => format!("Palette: {id}"),
        VoiceCommand::Scan => "Scan for devices".to_string(),
        VoiceCommand::Disconnect => "Disconnect".to_string(),
        VoiceCommand::OpenTab(tab) => format!("Open {tab}"),
        VoiceCommand::OpenHud => "Open HUD".to_string(),
        VoiceCommand::CloseHud => "Close HUD".to_string(),
        VoiceCommand::MoveHud(pos) => format!("Move HUD to {pos}"),
        VoiceCommand::NudgeHud { dx, dy } => format!("Move HUD {}", hud_delta_label(*dx, *dy)),
        VoiceCommand::ResetHudPosition => "Reset HUD position".to_string(),
        VoiceCommand::ShowScores => "Show live score".to_string(),
        VoiceCommand::ReadStatus(query) => match query {
            VoiceStatusQuery::Battery => "Read battery status",
            VoiceStatusQuery::Temperature => "Read temperature",
            VoiceStatusQuery::Session => "Read session status",
            VoiceStatusQuery::Device => "Read device status",
            VoiceStatusQuery::Profile => "Read active profile",
            VoiceStatusQuery::SavedSlot(_)=>"Read saved profile",
            VoiceStatusQuery::WeekBest | VoiceStatusQuery::PreviousProfile | VoiceStatusQuery::LatestScore => "Read session history",
            VoiceStatusQuery::Theme => "Read current theme",
        }.to_string(),
        VoiceCommand::PowerOff => "Power off".to_string(),
        VoiceCommand::Sleep => "Sleep".to_string(),
        VoiceCommand::Mute => "Mute".to_string(),
        VoiceCommand::Unmute => "Unmute".to_string(),
        VoiceCommand::SetTheme(id) => format!("Theme: {id}"),
        VoiceCommand::NextTheme => "Next theme".to_string(),
        VoiceCommand::PreviousTheme => "Previous theme".to_string(),
        VoiceCommand::SetPreference { option, on } => format!("Preference: {option:?} {}", match on { Some(true) => "on", Some(false) => "off", None => "toggle" }),
        VoiceCommand::SetTextSize(size) => format!("Text size: {size}"),
        VoiceCommand::SetReplyLength(length) => format!("Reply length: {length}"),
        VoiceCommand::HandsFree(action) => action.label().to_owned(),
        VoiceCommand::OpenDevicePicker => "Open device picker".to_string(),
        VoiceCommand::ShowShortcuts => "Show shortcuts".to_string(),
        VoiceCommand::OpenCommandPalette => "Open command palette".to_string(),
        VoiceCommand::CloseDialog => "Close dialog".to_string(),
        VoiceCommand::ShowDailyChallenge => "Show daily challenge".to_string(),
        VoiceCommand::OpenLastSession => "Open latest session replay".to_string(),
        VoiceCommand::FilterHistory(filter) => format!("History filter: {filter:?}"),
    }
}

fn hud_delta_label(dx: i32, dy: i32) -> String {
    let mut parts = Vec::new();
    if dx != 0 {
        parts.push(format!("{} {} px", if dx < 0 { "left" } else { "right" }, dx.abs()));
    }
    if dy != 0 {
        parts.push(format!("{} {} px", if dy < 0 { "up" } else { "down" }, dy.abs()));
    }
    if parts.is_empty() {
        "0 px".to_string()
    } else {
        parts.join(", ")
    }
}

fn format_delta(value: f64) -> String {
    if value.fract().abs() < 1e-9 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_reacartale() {
        assert_eq!(command_label(&VoiceCommand::AddTemp(10.0)), "Add 10 F");
        assert_eq!(command_label(&VoiceCommand::AddTemp(-10.0)), "Subtract 10 F");
        assert_eq!(command_label(&VoiceCommand::AddTemp(2.5)), "Add 2.5 F");
        assert_eq!(command_label(&VoiceCommand::AddTime(15.0)), "Add 15 s");
        assert_eq!(command_label(&VoiceCommand::AddTime(-10.0)), "Subtract 10 s");
        assert_eq!(command_label(&VoiceCommand::SetTemp(500.0)), "Set temp to 500 F");
        assert_eq!(command_label(&VoiceCommand::SetTemp(-5.0)), "Set temp to -5 F");
        assert_eq!(command_label(&VoiceCommand::SetTime(90.0)), "Set time to 90 s");
        assert_eq!(command_label(&VoiceCommand::SelectSlot(1)), "Select profile 2");
        assert_eq!(command_label(&VoiceCommand::RunCurve(Some("step down".into()))), "Run curve: step down");
        assert_eq!(command_label(&VoiceCommand::RunCurve(None)), "Run active curve");
        assert_eq!(command_label(&VoiceCommand::LanternSelect("night_light".into())), "Lantern: night_light");
        assert_eq!(command_label(&VoiceCommand::OpenTab("curves".into())), "Open curves");
        assert_eq!(command_label(&VoiceCommand::ShowScores), "Show live score");
        assert_eq!(command_label(&VoiceCommand::PowerOff), "Power off");
        assert_eq!(command_label(&VoiceCommand::Sleep), "Sleep");
        assert_eq!(command_label(&VoiceCommand::Mute), "Mute");
        assert_eq!(command_label(&VoiceCommand::Unmute), "Unmute");
        assert_eq!(command_label(&VoiceCommand::SetBrightness(150)), "Set brightness to 150");
        assert_eq!(command_label(&VoiceCommand::BrightnessUp), "Brighter");
        assert_eq!(command_label(&VoiceCommand::BrightnessDown), "Dimmer");
        assert_eq!(command_label(&VoiceCommand::LedSpeedUp), "Lights faster");
        assert_eq!(command_label(&VoiceCommand::LedSpeedDown), "Lights slower");
        assert_eq!(command_label(&VoiceCommand::RunLedShow(Some("chill vibe".into()))), "Run LED show: chill vibe");
        assert_eq!(command_label(&VoiceCommand::RunLedShow(None)), "Run LED show");
        assert_eq!(command_label(&VoiceCommand::StopLedShow), "Stop LED show");
        assert_eq!(command_label(&VoiceCommand::AutoSessionGlow(true)), "Session glow on");
        assert_eq!(command_label(&VoiceCommand::AutoSessionGlow(false)), "Session glow off");
        assert_eq!(command_label(&VoiceCommand::SetPalette("ocean".into())), "Palette: ocean");
        assert_eq!(command_label(&VoiceCommand::NudgeHud { dx: -2, dy: 0 }), "Move HUD left 2 px");
        assert_eq!(command_label(&VoiceCommand::NudgeHud { dx: 0, dy: -5 }), "Move HUD up 5 px");
        assert_eq!(command_label(&VoiceCommand::NudgeHud { dx: 10, dy: 4 }), "Move HUD right 10 px, down 4 px");
        assert_eq!(command_label(&VoiceCommand::ResetHudPosition), "Reset HUD position");
        assert_eq!(command_label(&VoiceCommand::StartDabTimed { duration_s: 120 }), "Start dab for 120 s");
        assert_eq!(command_label(&VoiceCommand::StartDabTimed { duration_s: 300 }), "Start dab for 120 s (clamped from 300 s)");
        assert_eq!(clamp_dab_duration(5), DAB_MIN_DURATION_S);
        assert_eq!(clamp_dab_duration(90), 90);
        assert_eq!(clamp_dab_duration(1000), DAB_MAX_DURATION_S);
    }

    #[test]
    fn led_commands_serde_round_trip() {
        for cmd in [
            VoiceCommand::SetBrightness(80),
            VoiceCommand::BrightnessUp,
            VoiceCommand::BrightnessDown,
            VoiceCommand::LedSpeedUp,
            VoiceCommand::LedSpeedDown,
            VoiceCommand::RunLedShow(Some("party mode".into())),
            VoiceCommand::RunLedShow(None),
            VoiceCommand::StopLedShow,
            VoiceCommand::AutoSessionGlow(true),
            VoiceCommand::SetPalette("neon".into()),
        ] {
            let json = serde_json::to_string(&cmd).unwrap();
            let back: VoiceCommand = serde_json::from_str(&json).unwrap();
            assert_eq!(back, cmd);
        }
    }

    #[test]
    fn state_display_and_serde_round_trip() {
        assert_eq!(VoiceState::Listening.to_string(), "listening");
        assert_eq!(VoiceState::PermissionDenied.to_string(), "permission denied");
        let json = serde_json::to_string(&VoiceCommand::SetTemp(500.0)).unwrap();
        let back: VoiceCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(back, VoiceCommand::SetTemp(500.0));
        let status = VoiceStatus {
            state: VoiceState::Listening,
            detail: "ok".into(),
            last_phrase: Some("boost".into()),
            last_phrase_seq: 3,
            last_command: Some("Boost".into()),
            last_command_at: Some(std::time::SystemTime::UNIX_EPOCH),
            input_level: 0.5,
            engine: "test".into(),
            partial_phrase: None,
            wake_enabled: true,
            wake_word: "dewpoint".into(),
            phrase_window_ms: 4000,
            wake_armed: false,
            wake_armed_remaining_ms: 0,
        };
        let json = serde_json::to_string(&status).unwrap();
        let back: VoiceStatus = serde_json::from_str(&json).unwrap();
        assert_eq!(back.state, VoiceState::Listening);
        assert_eq!(back.last_command.as_deref(), Some("Boost"));
        assert!(back.wake_enabled && !back.wake_armed);
    }

    #[test]
    fn prefs_sanitize_clamps_window_and_rounds_to_step() {
        let prefs = VoicePrefs { wake_enabled: false, wake_word: "unknown".into(), phrase_window_ms: 10, ..VoicePrefs::default() }.sanitized();
        assert!(!prefs.wake_enabled);
        assert_eq!(prefs.wake_word, "unknown");
        assert_eq!(prefs.phrase_window_ms, MIN_PHRASE_WINDOW_MS);
        let high = VoicePrefs { phrase_window_ms: 99_000, ..VoicePrefs::default() }.sanitized();
        assert_eq!(high.phrase_window_ms, MAX_PHRASE_WINDOW_MS);
        let stepped = VoicePrefs { phrase_window_ms: 3_760, ..VoicePrefs::default() }.sanitized();
        assert_eq!(stepped.phrase_window_ms, 4_000);
        let low_step = VoicePrefs { phrase_window_ms: 3_740, ..VoicePrefs::default() }.sanitized();
        assert_eq!(low_step.phrase_window_ms, 3_500);
        let kept = VoicePrefs { wake_word: "carta".into(), phrase_window_ms: 6_500, ..VoicePrefs::default() }.sanitized();
        assert_eq!(kept.wake_word, "carta");
        assert_eq!(kept.phrase_window_ms, 6_500);
        assert_eq!(VoicePrefs::default().phrase_window_ms, DEFAULT_PHRASE_WINDOW_MS);
        assert_eq!(VoicePrefs::default().hud_anchor, DEFAULT_HUD_ANCHOR);
        assert_eq!(VoicePrefs::default().hud_offset, [0, 0]);
    }

    #[test]
    fn prefs_file_round_trip_and_fallback() {
        let dir = std::env::temp_dir().join(format!("dewpoint-voice-prefs-{}", std::process::id()));
        let path = dir.join("voice.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(VoicePrefs::load(&path), VoicePrefs::default());
        let wanted = VoicePrefs { wake_enabled: true, wake_word: "dewp".into(), phrase_window_ms: 5_500, ..VoicePrefs::default() };
        wanted.save(&path).unwrap();
        assert_eq!(VoicePrefs::load(&path), wanted);
        assert!(!dir.join("voice.json.tmp").exists());
        std::fs::write(&path, b"{ not json").unwrap();
        assert_eq!(VoicePrefs::load(&path).start_mode, VoiceStartMode::Confirm);
        std::fs::write(&path, b"{\"phrase_window_ms\": 20000}").unwrap();
        let partial = VoicePrefs::load(&path);
        assert!(partial.wake_enabled);
        assert_eq!(partial.start_mode, VoiceStartMode::Confirm);
        assert_eq!(partial.wake_word, "puffco");
        assert_eq!(partial.phrase_window_ms, MAX_PHRASE_WINDOW_MS);
        let moved = VoicePrefs { hud_anchor: "bottom_left".into(), hud_offset: [-12, 34], ..VoicePrefs::default() }.sanitized();
        assert_eq!(moved.hud_anchor, "bottom_left");
        for anchor in HUD_ANCHORS {
            assert_eq!(VoicePrefs { hud_anchor: (*anchor).into(), ..VoicePrefs::default() }.sanitized().hud_anchor, *anchor);
        }
        assert_eq!(moved.hud_offset, [-12, 34]);
        assert_eq!(VoicePrefs { hud_anchor: "nope".into(), ..VoicePrefs::default() }.sanitized().hud_anchor, DEFAULT_HUD_ANCHOR);
        assert_eq!(VoicePrefs { hud_offset: [99_999, 0], ..VoicePrefs::default() }.sanitized().hud_offset, [MAX_HUD_OFFSET_PX, 0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_alias_map_is_bounded_not_wiped() {
        let words = ["alpha","bravo","charlie","delta","echo","foxtrot","golf","hotel","india","juliet","kilo","lima","mike","november"];
        let mut prefs = VoicePrefs::default();
        for word in words { assert!(VoicePrefs::valid_alias(word, "battery")); prefs.aliases.insert(word.into(), "battery".into()); }
        let clean = prefs.sanitized();
        assert_eq!(clean.aliases.len(), 12);
        assert!(clean.aliases.contains_key("alpha") && clean.aliases.contains_key("lima"));
        assert!(!clean.aliases.contains_key("mike"));
        let words = VoicePrefs {
            vocabulary: vec!["Citrus".into(), "start".into(), "jesse".into(), "jesse".into(), "x".into()],
            ..VoicePrefs::default()
        }.sanitized();
        assert_eq!(words.vocabulary, vec!["jesse"]);
        assert_eq!(VoicePrefs::vocabulary_words("Citrus, start, Jesse 710"), vec!["citrus", "jesse"]);
    }
}
