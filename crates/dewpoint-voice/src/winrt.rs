//! Windows recognizer backend.
//!
//! Uses the built-in WinRT `SpeechRecognizer` with a continuous recognition session on the default
//! microphone. WinRT opens the microphone in shared mode, so voice chat apps keep recording while
//! Dewpoint listens. When explicitly enabled, free-form dictation is tried first; when Windows dictation is unavailable
//! (for example "Online speech recognition" is off or the speech service is unreachable), the
//! backend falls back to an on-device list grammar built from fixed command phrases, which needs
//! only an installed speech language pack and works offline.

use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;

use windows::core::{Error, Ref, HSTRING};
use windows::Devices::Enumeration::{DeviceAccessInformation, DeviceAccessStatus, DeviceClass, DeviceInformation};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Globalization::Language;
use windows::Media::Devices::{AudioDeviceRole, MediaDevice};
use windows::Media::SpeechRecognition::{
    SpeechContinuousRecognitionCompletedEventArgs, SpeechContinuousRecognitionResultGeneratedEventArgs,
    SpeechRecognitionConfidence, SpeechContinuousRecognitionSession, SpeechRecognitionHypothesisGeneratedEventArgs, SpeechRecognitionListConstraint,
    SpeechRecognitionResultStatus, SpeechRecognizer, SpeechRecognizerState, SpeechRecognizerStateChangedEventArgs,
};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_collections::IIterable;

use crate::engine::{Backend, Inner, SessionOutcome, CONTROL_POLL};
use crate::types::VoiceState;

/// Engine identifier while free-form Windows dictation is listening.
pub(crate) const ENGINE_DICTATION: &str = "Windows Speech (dictation, shared mic)";
/// Engine identifier while the on-device command grammar is listening.
pub(crate) const ENGINE_GRAMMAR: &str = "Windows Speech (offline grammar, shared mic)";

/// `SPERR_SPEECH_PRIVACY_POLICY_NOT_ACCEPTED`: "Online speech recognition" is turned off.
const HR_PRIVACY_DECLINED: u32 = 0x8004_5509;
/// `E_ACCESSDENIED`: microphone privacy settings block the app.
const HR_ACCESS_DENIED: u32 = 0x8007_0005;
/// `MF_E_NO_CAPTURE_DEVICES_AVAILABLE`.
const HR_NO_CAPTURE_DEVICE: u32 = 0xC00D_ABE0;
/// WinINet errors (`HRESULT_FROM_WIN32(12000..=12175)`): the speech service is unreachable.
const WININET_ERRORS: RangeInclusive<u32> = 0x8007_2EE0..=0x8007_2F8F;
/// Silence timeout requested for one continuous session (10 minutes); sessions restart if they end.
const AUTO_STOP_SILENCE: TimeSpan = TimeSpan { Duration: 600 * 10_000_000 };

/// Fixed phrases recognized by the on-device fallback grammar (no online speech needed).
pub(crate) const OFFLINE_PHRASES: &[&str] = &[
    "start session",
    "start the session",
    "start dab",
    "start the dab",
    "start heating",
    "begin session",
    "begin dab",
    "start",
    "stop session",
    "stop the session",
    "stop dab",
    "stop the dab",
    "stop heating",
    "stop",
    "abort",
    "abort session",
    "kill it",
    "end session",
    "boost",
    "boost it",
    "full boost",
    "max boost",
    "add five degrees",
    "add ten degrees",
    "add fifteen degrees",
    "add twenty degrees",
    "add twenty five degrees",
    "add fifty degrees",
    "add a hundred degrees",
    "subtract five degrees",
    "subtract ten degrees",
    "subtract twenty degrees",
    "subtract twenty five degrees",
    "set temp to four hundred",
    "set temp to four hundred fifty",
    "set temp to five hundred",
    "set temp to five hundred fifty",
    "set temp to six hundred",
    "set temperature to five hundred",
    "add thirty seconds",
    "add one minute",
    "add two minutes",
    "add five minutes",
    "subtract thirty seconds",
    "subtract one minute",
    "more time",
    "less time",
    "set time to one minute",
    "set time to two minutes",
    "set time to five minutes",
    "set timer to five minutes",
    "set timer to ten minutes",
    "profile one",
    "profile two",
    "profile three",
    "profile four",
    "select profile one",
    "select profile two",
    "select profile three",
    "select profile four",
    "run curve",
    "run active curve",
    "run the active curve",
    "stop curve",
    "stop the curve",
    "lantern on",
    "lantern off",
    "turn on the lantern",
    "turn off the lantern",
    "lantern rainbow",
    "lantern disco",
    "lantern campfire",
    "lantern night light",
    "lantern breathing",
    "lantern flicker",
    "lantern static",
    "lantern waterfall",
    "lantern aurora",
    "lantern pulse",
    "lantern strobe",
    "lantern fireworks",
    "lantern meteor",
    "lantern tide",
    "lantern glitter",
    "brightness 40",
    "brightness 80",
    "brightness 120",
    "brightness 150",
    "brightness 200",
    "brightness 255",
    "set brightness to 80",
    "set brightness to 150",
    "brighter",
    "brightness up",
    "brighten",
    "dimmer",
    "brightness down",
    "dim the lights",
    "turn up the lights",
    "turn the lights down",
    "faster",
    "faster lights",
    "speed up the lights",
    "slower",
    "slow down the lights",
    "slow the lights down",
    "run led show",
    "start led show",
    "run show chill vibe",
    "run show party mode",
    "start led show party mode",
    "stop led show",
    "stop the led show",
    "stop show",
    "stop the light show",
    "session glow on",
    "session glow off",
    "turn session glow on",
    "turn session glow off",
    "auto session glow on",
    "auto session glow off",
    "enable session glow",
    "disable session glow",
    "lantern palette ocean",
    "lantern palette neon",
    "lantern palette sunset",
    "lantern palette fire",
    "lantern palette ice",
    "set palette to ocean",
    "set palette to neon",
    "set palette to sunset",
    "set palette to fire",
    "set palette to ice",
    "scan",
    "scan for devices",
    "rescan",
    "disconnect",
    "open dashboard",
    "open control deck",
    "open profiles",
    "open flash profiles",
    "open curves",
    "open heat curve studio",
    "open curve studio",
    "open lantern",
    "open mood lights",
    "open sessions",
    "open history",
    "open achievements",
    "open settings",
    "open appearance",
    "show appearance",
    "open themes",
    "show settings",
    "show hud",
    "show heads up display",
    "hide hud",
    "close hud",
    "open hud",
    "open hud top left",
    "open hud top right",
    "open hud bottom left",
    "open hud bottom right",
    "open hud in the top left",
    "open hud in the top right",
    "open hud in the bottom left",
    "open hud in the bottom right",
    "put the hud in the top left",
    "put the hud in the top right",
    "put the hud in the bottom left",
    "put the hud in the bottom right",
    "move hud to the top left",
    "move hud to the top right",
    "move hud to the bottom left",
    "move hud to the bottom right",
    "open hud top center",
    "open hud in the top center",
    "put the hud in the top center",
    "move hud to the top center",
    "open hud middle left",
    "open hud in the middle left",
    "put the hud in the middle left",
    "move hud to the middle left",
    "open hud middle right",
    "open hud in the middle right",
    "put the hud in the middle right",
    "move hud to the middle right",
    "open hud bottom center",
    "open hud in the bottom center",
    "put the hud in the bottom center",
    "move hud to the bottom center",
    "move the hud one pixel left",
    "move the hud one pixel right",
    "move the hud one pixel up",
    "move the hud one pixel down",
    "move the hud two pixels left",
    "move the hud two pixels right",
    "move the hud two pixels up",
    "move the hud two pixels down",
    "move the hud three pixels left",
    "move the hud three pixels right",
    "move the hud three pixels up",
    "move the hud three pixels down",
    "move the hud four pixels left",
    "move the hud four pixels right",
    "move the hud four pixels up",
    "move the hud four pixels down",
    "move the hud fifty pixels left",
    "move the hud fifty pixels right",
    "move the hud fifty pixels up",
    "move the hud fifty pixels down",
    "move the hud one hundred pixels left",
    "move the hud one hundred pixels right",
    "move the hud one hundred pixels up",
    "move the hud one hundred pixels down",
    "move hud to center",
    "center hud",
    "move the hud five pixels left",
    "move the hud five pixels right",
    "move the hud five pixels up",
    "move the hud five pixels down",
    "move the hud ten pixels left",
    "move the hud ten pixels right",
    "move the hud ten pixels up",
    "move the hud ten pixels down",
    "move the hud twenty pixels left",
    "move the hud twenty pixels right",
    "move the hud twenty pixels up",
    "move the hud twenty pixels down",
    "move the hud twenty five pixels left",
    "move the hud twenty five pixels right",
    "move the hud twenty five pixels up",
    "move the hud twenty five pixels down",
    "reset hud",
    "reset hud position",
    "go to settings",
    "open preferences",
    "open session history",
    "show me the dashboard",
    "show the scores",
    "show overlay",
    "hide overlay",
    "show scores",
    "show live score",
    "power off",
    "sleep",
    "go to sleep",
    "mute",
    "unmute",
    "mute microphone",
    "unmute microphone",
    "Begin the dab",
    "Stop it",
    "boost the heater",
    "turn the lantern on",
    "turn the lantern off",
    "Make the lights brighter",
    "Make the lights dimmer",
    "Make the lights faster",
    "Make the lights slower",
    "Start the light show",
    "End the light show",
    "Turn on session glow",
    "Turn off session glow",
    "scan for nearby dab devices",
    "disconnect Bluetooth",
    "power off the device",
    "put the device to sleep",
    "mute the microphone",
    "unmute the microphone",
    "show the HUD",
    "hide the HUD",
    "Reset the HUD to default",
    "Show my scores",
    "Stop heat curve",
    "Run the curve",
    "open the dashboard",
    "open the heat curve studio",
    "open the profiles tab",
    "show the lantern settings",
    "show past sessions",
    "show awards",
    "show preferences",
    "show theme settings",
    "What's my battery level",
    "What's the temperature right now",
    "Is a session running",
    "Is my device connected",
    "Which profile is active",
    "Which session was best this week",
    "Which profile did I use before",
    "What was my latest score",
    "Set the mood lights to static",
    "Set the mood lights to breathing",
    "Set the mood lights to flicker",
    "Set the mood lights to campfire",
    "Soft night light please",
    "Set the mood lights to rainbow",
    "Set the mood lights to waterfall",
    "Set the mood lights to disco",
    "Set the mood lights to aurora",
    "Set the mood lights to pulse",
    "Set the lantern to fast strobe",
    "Set the lantern to fireworks",
    "Set lantern to meteor",
    "Set lantern to tide",
    "Set lantern to glitter",
    "Set the mood lights to ocean",
    "Set the mood lights to neon",
    "Set the mood lights to sunset",
    "Set the mood lights to fire",
    "Set the mood lights to ice",
    "next theme",
    "previous theme",
    "reset the theme",
    "set theme to nord",
    "set theme to graphite",
    "set theme to vaporwave",
    "turn on captions",
    "turn off captions",
    "toggle captions",
    "turn on high contrast",
    "turn off high contrast",
    "toggle high contrast",
    "turn on reduced motion",
    "turn off reduced motion",
    "toggle reduced motion",
    "turn on large hud",
    "turn off large hud",
    "toggle large hud",
    "turn on ambient particles",
    "turn off ambient particles",
    "toggle ambient",
    "turn on humor",
    "turn off humor",
    "toggle humor",
    "large text",
    "compact text",
    "normal text",
    "short replies",
    "detailed replies",
    "normal replies",
    "open device picker",
    "show shortcuts",
    "open command palette",
    "close dialog",
    "show daily challenge",
    "open challenges",
    "show weekly challenge",
    "show monthly challenge",
    "replay last session",
    "show profile sessions",
    "show curve sessions",
    "show all sessions",
    "what theme is this",
];

/// Default wake-word catalogue used by the WinRT/SAPI grammar compatibility tests.
/// Production recognition builds a grammar for the configured wake through grammar_phrases_for.
#[cfg(test)]
pub(crate) const GRAMMAR_WAKES: &[&str] = &["Puffco", "Carta"];

/// Test fixture: plain commands, default wake words, and wake-prefixed commands.
#[cfg(test)]
pub(crate) fn grammar_phrases() -> Vec<String> {
    grammar_phrases_with_wakes(GRAMMAR_WAKES)
}

pub(crate) fn grammar_phrases_for(wake: &str) -> Vec<String> {
    grammar_phrases_with_wakes(&[wake])
}

/// Recognizers need lexical alternatives for uncommon brand names, not only
/// parser aliases after recognition. Exact split-word forms use common words
/// the Windows engines can pronounce; custom wake phrases remain unchanged.
fn grammar_wake_forms(wake: &str) -> Vec<&str> {
    match wake.to_ascii_lowercase().as_str() {
        "puffco" => vec![wake, "puff co"],
        "carta" => vec![wake, "car ta", "car tah"],
        _ => vec![wake],
    }
}

fn grammar_phrases_with_wakes(wakes: &[&str]) -> Vec<String> {
    let forms: Vec<&str> = wakes.iter().flat_map(|wake| grammar_wake_forms(wake)).collect();
    let mut phrases =
        Vec::with_capacity(2 * forms.len() + OFFLINE_PHRASES.len() * (2 * forms.len() + 1));
    for wake in forms {
        phrases.push(wake.to_string());
        phrases.push(format!("hey {wake}"));
        for phrase in OFFLINE_PHRASES {
            phrases.push(format!("{wake}, {phrase}"));
            phrases.push(format!("hey {wake}, {phrase}"));
        }
    }
    phrases.extend(OFFLINE_PHRASES.iter().map(|phrase| (*phrase).to_string()));
    phrases
}

/// Which recognizer grammar a session uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Free-form Windows dictation (needs microphone access and "Online speech recognition").
    Dictation,
    /// On-device list grammar of fixed command phrases (needs an installed speech language pack).
    Grammar,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Mode::Dictation => "dictation",
            Mode::Grammar => "offline grammar",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureKind {
    Permission,
    NoMic,
    Unsupported,
    Transient,
}

#[derive(Debug, Clone)]
struct StartError {
    kind: FailureKind,
    code: u32,
    detail: String,
}

impl StartError {
    fn from_error(step: &str, error: &Error, mode: Mode) -> Self {
        let message = error.message();
        let kind = classify(error.code(), &message);
        StartError {
            kind,
            code: error.code().0 as u32,
            detail: format!("{step} ({}) failed: {message}", mode.label()),
        }
    }

    fn from_status(status: SpeechRecognitionResultStatus, mode: Mode) -> Self {
        let (kind, reason) = if status == SpeechRecognitionResultStatus::TopicLanguageNotSupported {
            (FailureKind::Unsupported, "topic language not supported")
        } else if status == SpeechRecognitionResultStatus::GrammarLanguageMismatch
            || status == SpeechRecognitionResultStatus::GrammarCompilationFailure
        {
            (FailureKind::Unsupported, "grammar language not installed")
        } else if status == SpeechRecognitionResultStatus::MicrophoneUnavailable {
            (FailureKind::NoMic, "microphone unavailable")
        } else {
            (FailureKind::Transient, "constraints could not be compiled")
        };
        StartError {
            kind,
            code: status.0 as u32,
            detail: format!("{reason} ({})", mode.label()),
        }
    }
}

fn classify(code: windows::core::HRESULT, message: &str) -> FailureKind {
    let raw = code.0 as u32;
    let lower = message.to_ascii_lowercase();
    if raw == HR_PRIVACY_DECLINED || raw == HR_ACCESS_DENIED {
        FailureKind::Permission
    } else if raw == HR_NO_CAPTURE_DEVICE {
        FailureKind::NoMic
    } else if WININET_ERRORS.contains(&raw) {
        FailureKind::Transient
    } else if lower.contains("privacy") || lower.contains("denied") || lower.contains("permission") || lower.contains("not allowed") {
        FailureKind::Permission
    } else if lower.contains("language") || lower.contains("not supported") {
        FailureKind::Unsupported
    } else if lower.contains("microphone") || lower.contains("capture device") || lower.contains("audio device") {
        FailureKind::NoMic
    } else {
        FailureKind::Transient
    }
}

fn detail_for(kind: FailureKind) -> String {
    match kind {
        FailureKind::Permission => {
            "Microphone or speech access is blocked. Allow desktop apps to use the microphone in Settings > Privacy & security > Microphone, and turn on Online speech recognition in Settings > Privacy & security > Speech (needed for free-form dictation).".to_string()
        }
        FailureKind::NoMic => "No microphone was found. Connect or enable a microphone in Windows sound settings.".to_string(),
        FailureKind::Unsupported => {
            "Windows speech recognition language data is missing. Add a speech language pack in Settings > Time & Language > Speech (for example English (United States)).".to_string()
        }
        FailureKind::Transient => "Windows speech recognition is unavailable right now; retrying.".to_string(),
    }
}


/// Keeps the worker thread in the multithreaded apartment for as long as WinRT objects live.
struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn init() -> Self {
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        ComGuard { initialized }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { RoUninitialize() };
        }
    }
}

/// Recognizer backend backed by `Windows.Media.SpeechRecognition`.
pub(crate) struct WindowsBackend { online: bool }

impl WindowsBackend {
    pub(crate) fn new(online: bool) -> Self {
        WindowsBackend { online }
    }
}

impl Backend for WindowsBackend {
    fn run(&mut self, inner: &Arc<Inner>) -> SessionOutcome {
        let _com = ComGuard::init();
        if inner.is_stopped() {
            return SessionOutcome::Stopped;
        }
        if inner.is_muted() {
            return SessionOutcome::Muted;
        }
        if let Some(outcome) = missing_microphone() {
            return outcome;
        }
        if self.online {
            match run_session(inner, Mode::Dictation) {
                Ok(SessionOutcome::Failed { .. }) => {},
                Ok(outcome) => return outcome,
                Err(e) => tracing::info!(code = e.code, "Dictation unavailable, switching to local commands"),
            }
            self.online = false;
            if inner.is_stopped() { return SessionOutcome::Stopped; }
            if inner.is_muted() { return SessionOutcome::Muted; }
        }
        match run_session(inner, Mode::Grammar) {
            Ok(outcome) => outcome,
            Err(e) => {
                let state = match e.kind {
                    FailureKind::Permission => VoiceState::PermissionDenied,
                    FailureKind::NoMic => VoiceState::NoMic,
                    FailureKind::Unsupported => VoiceState::Unsupported,
                    FailureKind::Transient => VoiceState::Error,
                };
                SessionOutcome::Failed { state, detail: format!("{} {} (0x{:08X})", detail_for(e.kind), e.detail, e.code) }
            }
        }
    }
}

fn missing_microphone() -> Option<SessionOutcome> {
    let access = DeviceAccessInformation::CreateFromDeviceClass(DeviceClass::AudioCapture)
        .and_then(|device| device.CurrentStatus());
    if matches!(access, Ok(DeviceAccessStatus::DeniedByUser | DeviceAccessStatus::DeniedBySystem)) {
        return Some(SessionOutcome::Failed { state: VoiceState::PermissionDenied, detail: detail_for(FailureKind::Permission) });
    }
    let missing = match MediaDevice::GetDefaultAudioCaptureId(AudioDeviceRole::Default) {
        Ok(id) => id.is_empty(),
        Err(e) if e.code().0 as u32 == 0x80070005 => return Some(SessionOutcome::Failed { state: VoiceState::PermissionDenied, detail: detail_for(FailureKind::Permission) }),
        Err(_) => true,
    };
    missing.then(|| SessionOutcome::Failed { state: VoiceState::NoMic, detail: detail_for(FailureKind::NoMic) })
}

/// Creates a recognizer for the system speech language, then en-US, then any supported language.
fn create_recognizer() -> Result<SpeechRecognizer, StartError> {
    let first_error = match SpeechRecognizer::new() {
        Ok(recognizer) => return Ok(recognizer),
        Err(error) => error,
    };
    if let Ok(language) = Language::CreateLanguage(&HSTRING::from("en-US")) {
        if let Ok(recognizer) = SpeechRecognizer::Create(&language) {
            return Ok(recognizer);
        }
    }
    if let Ok(languages) = SpeechRecognizer::SupportedTopicLanguages() {
        for index in 0..languages.Size().unwrap_or(0) {
            if let Ok(language) = languages.GetAt(index) {
                if let Ok(recognizer) = SpeechRecognizer::Create(&language) {
                    return Ok(recognizer);
                }
            }
        }
    }
    if let Ok(languages) = SpeechRecognizer::SupportedGrammarLanguages() {
        for index in 0..languages.Size().unwrap_or(0) {
            if let Ok(language) = languages.GetAt(index) {
                if let Ok(recognizer) = SpeechRecognizer::Create(&language) {
                    return Ok(recognizer);
                }
            }
        }
    }
    Err(StartError::from_error("create recognizer", &first_error, Mode::Dictation))
}

fn install_grammar(recognizer: &SpeechRecognizer, wake: &str) -> windows::core::Result<()> {
    let phrases: Vec<HSTRING> = grammar_phrases_for(wake).iter().map(|phrase| HSTRING::from(phrase.as_str())).collect();
    let iterable = IIterable::<HSTRING>::from(phrases);
    let constraint = SpeechRecognitionListConstraint::Create(&iterable)?;
    let constraints = recognizer.Constraints()?;
    constraints.Clear()?;
    constraints.Append(&constraint)?;
    Ok(())
}

fn detach_handlers(recognizer: &SpeechRecognizer, session: &SpeechContinuousRecognitionSession, tokens: [i64; 4]) {
    let [result, completed, hypothesis, state] = tokens;
    let _ = session.RemoveResultGenerated(result);
    let _ = session.RemoveCompleted(completed);
    let _ = recognizer.RemoveHypothesisGenerated(hypothesis);
    let _ = recognizer.RemoveStateChanged(state);
}

fn level_for_state(state: SpeechRecognizerState) -> f32 {
    if state == SpeechRecognizerState::SpeechDetected {
        0.65
    } else if state == SpeechRecognizerState::SoundStarted {
        0.35
    } else if state == SpeechRecognizerState::SoundEnded || state == SpeechRecognizerState::Processing {
        0.3
    } else if state == SpeechRecognizerState::Capturing {
        0.15
    } else if state == SpeechRecognizerState::Paused {
        0.1
    } else {
        0.0
    }
}

fn outcome_for_status(code: i32, inner: &Inner) -> SessionOutcome {
    let status = SpeechRecognitionResultStatus(code);
    if status == SpeechRecognitionResultStatus::MicrophoneUnavailable {
        return SessionOutcome::Failed { state: VoiceState::NoMic, detail: detail_for(FailureKind::NoMic) };
    }
    if status == SpeechRecognitionResultStatus::TopicLanguageNotSupported
        || status == SpeechRecognitionResultStatus::GrammarLanguageMismatch
        || status == SpeechRecognitionResultStatus::GrammarCompilationFailure
    {
        return SessionOutcome::Failed { state: VoiceState::Unsupported, detail: detail_for(FailureKind::Unsupported) };
    }
    if inner.is_stopped() {
        SessionOutcome::Stopped
    } else if inner.is_muted() {
        SessionOutcome::Muted
    } else {
        // Success, silence timeouts, user cancel, network/audio-quality failures and the like all
        // simply restart the session; the next attempt re-evaluates dictation vs offline grammar.
        SessionOutcome::Ended
    }
}

/// Runs one continuous session and returns its outcome. `Err` means the session never started.
fn run_session(inner: &Arc<Inner>, mode: Mode) -> Result<SessionOutcome, StartError> {
    let session_seq = inner.control().seq;
    let wake = inner.prefs().wake_word;
    let recognizer = create_recognizer().map_err(|mut error| {
        error.detail = format!("{} [{}]", error.detail, mode.label());
        error
    })?;
    if mode == Mode::Grammar {
        install_grammar(&recognizer, &wake).map_err(|error| StartError::from_error("install command grammar", &error, mode))?;
    }
    let compiled = recognizer
        .CompileConstraintsAsync()
        .and_then(|operation| operation.join())
        .map_err(|error| StartError::from_error("compile speech constraints", &error, mode))?;
    let compiled_status = compiled
        .Status()
        .map_err(|error| StartError::from_error("read constraint status", &error, mode))?;
    if compiled_status != SpeechRecognitionResultStatus::Success {
        return Err(StartError::from_status(compiled_status, mode));
    }
    let session = recognizer
        .ContinuousRecognitionSession()
        .map_err(|error| StartError::from_error("open continuous session", &error, mode))?;
    let _ = session.SetAutoStopSilenceTimeout(AUTO_STOP_SILENCE);

    let completed = Arc::new(AtomicBool::new(false));
    let completion_status = Arc::new(AtomicI32::new(-1));

    let result_token = session
        .ResultGenerated(&TypedEventHandler::new({
            let inner = Arc::clone(inner);
            move |_sender: Ref<SpeechContinuousRecognitionSession>, args: Ref<SpeechContinuousRecognitionResultGeneratedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    if let Ok(result) = args.Result() {
                        if result.Status().ok() != Some(SpeechRecognitionResultStatus::Success) {
                            inner.on_untrusted_result("", "Speech result unavailable; no command executed.");
                        } else if let Ok(text) = result.Text() {
                            let text = text.to_string_lossy();
                            match result.Confidence() {
                                Ok(SpeechRecognitionConfidence::High) => inner.on_result(&text),
                                Ok(SpeechRecognitionConfidence::Medium) => {
                                    // Windows exposes alternatives, but not every grammar
                                    // provides them. Do not guess from a competing intent.
                                    let conflict = result.GetAlternates(3).ok().is_some_and(|alternates| {
                                        (0..alternates.Size().unwrap_or(0).min(3)).any(|index| {
                                            alternates.GetAt(index).ok().is_some_and(|a| {
                                                a.Status().ok() == Some(SpeechRecognitionResultStatus::Success)
                                                    && matches!(a.Confidence(), Ok(SpeechRecognitionConfidence::High | SpeechRecognitionConfidence::Medium))
                                                    && a.Text().ok().is_some_and(|alternate| inner.alternative_conflicts(&text, &alternate.to_string_lossy()))
                                            })
                                        })
                                    });
                                    if conflict {
                                        inner.on_untrusted_result(&text, "Ambiguous words; no command executed. Try again.");
                                    } else {
                                        inner.on_result(&text);
                                    }
                                }
                                _ => inner.on_untrusted_result(&text, "Low or unknown speech confidence; no command executed. Try again."),
                            }
                        } else {
                            inner.on_untrusted_result("", "Speech text unavailable; no command executed.");
                        }
                    }
                }
                Ok(())
            }
        }))
        .map_err(|error| StartError::from_error("register result handler", &error, mode))?;
    let hypothesis_token = recognizer
        .HypothesisGenerated(&TypedEventHandler::new({
            let inner = Arc::clone(inner);
            move |_sender: Ref<SpeechRecognizer>, args: Ref<SpeechRecognitionHypothesisGeneratedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    if let Ok(hypothesis) = args.Hypothesis() {
                        if let Ok(text) = hypothesis.Text() {
                            inner.on_partial(&text.to_string_lossy());
                        }
                    }
                }
                Ok(())
            }
        }))
        .map_err(|error| StartError::from_error("register hypothesis handler", &error, mode))?;
    let state_token = recognizer
        .StateChanged(&TypedEventHandler::new({
            let inner = Arc::clone(inner);
            move |_sender: Ref<SpeechRecognizer>, args: Ref<SpeechRecognizerStateChangedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    if let Ok(state) = args.State() {
                        inner.on_level(level_for_state(state));
                    }
                }
                Ok(())
            }
        }))
        .map_err(|error| StartError::from_error("register state handler", &error, mode))?;
    let completed_token = session
        .Completed(&TypedEventHandler::new({
            let completed = Arc::clone(&completed);
            let completion_status = Arc::clone(&completion_status);
            let inner = Arc::clone(inner);
            move |_sender: Ref<SpeechContinuousRecognitionSession>, args: Ref<SpeechContinuousRecognitionCompletedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    if let Ok(status) = args.Status() {
                        completion_status.store(status.0, Ordering::SeqCst);
                    }
                }
                completed.store(true, Ordering::SeqCst);
                inner.wake();
                Ok(())
            }
        }))
        .map_err(|error| StartError::from_error("register completed handler", &error, mode))?;
    let tokens = [result_token, completed_token, hypothesis_token, state_token];

    if let Err(error) = session.StartAsync().and_then(|operation| operation.join()) {
        detach_handlers(&recognizer, &session, tokens);
        let _ = recognizer.Close();
        return Err(StartError::from_error("start listening", &error, mode));
    }

    let outcome = if inner.is_stopped() || inner.is_muted() {
        if inner.is_stopped() {
            SessionOutcome::Stopped
        } else {
            SessionOutcome::Muted
        }
    } else {
        let language = recognizer
            .CurrentLanguage()
            .and_then(|language| language.DisplayName())
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        let language_suffix = if language.is_empty() { String::new() } else { format!(", {language}") };
        let (engine, detail) = match mode {
            Mode::Dictation => (
                ENGINE_DICTATION,
                format!("Listening with Windows dictation{language_suffix}. Microphone is shared with other apps."),
            ),
            Mode::Grammar => (
                ENGINE_GRAMMAR,
                format!("Listening with the on-device command grammar{language_suffix}. Free-form dictation is off; fixed command phrases only."),
            ),
        };
        let microphone = MediaDevice::GetDefaultAudioCaptureId(AudioDeviceRole::Default)
            .and_then(|id| DeviceInformation::CreateFromIdAsync(&id))
            .and_then(|op| op.join()).and_then(|device| device.Name());
        let detail = match microphone {
            Ok(name) if !name.is_empty() => format!("Input: {name}. {detail}"),
            _ => detail,
        };
        inner.set_listening(engine, detail);

        loop {
            if inner.is_stopped() {
                break SessionOutcome::Stopped;
            }
            if inner.is_muted() {
                break SessionOutcome::Muted;
            }
            if mode == Mode::Grammar && !inner.wake_word_matches(&wake) {
                break SessionOutcome::Ended;
            }
            if inner.control().seq != session_seq {
                // Mute was toggled during this session (possibly already undone): release and recycle it.
                break SessionOutcome::Muted;
            }
            if completed.load(Ordering::SeqCst) {
                let code = completion_status.load(Ordering::SeqCst);
                if mode == Mode::Dictation && SpeechRecognitionResultStatus(code) == SpeechRecognitionResultStatus::NetworkFailure {
                    break SessionOutcome::Failed { state: VoiceState::Error, detail: "Dictation network failure".into() };
                }
                break outcome_for_status(code, inner);
            }
            let _ = inner.wait_control(session_seq, CONTROL_POLL);
        }
    };

    // Handlers are detached first so a phrase still in flight cannot emit a command after mute/stop.
    detach_handlers(&recognizer, &session, tokens);
    if !completed.load(Ordering::SeqCst) {
        if let Ok(cancel) = session.CancelAsync() {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while cancel.Status().is_ok_and(|s| s.0 == 0) && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    let _ = recognizer.Close();
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::VoiceEngine;
    use std::time::{Duration, Instant};

    fn wait_for_state(engine: &VoiceEngine, want: VoiceState, timeout: Duration) -> crate::VoiceStatus {
        let deadline = Instant::now() + timeout;
        loop {
            let status = engine.status();
            if status.state == want {
                return status;
            }
            assert!(Instant::now() < deadline, "state {want:?} not reached; current: {status:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Opt-in live check: starts the real recognizer, reports which mode came up and cycles mute/unmute/stop.
    /// Run with `cargo test -p dewpoint-voice -- --ignored live_recognizer --nocapture`.
    #[test]
    #[ignore = "needs Windows speech recognition and a microphone"]
    fn live_recognizer_reports_state() {
        let _ = tracing_subscriber::fmt().with_env_filter("dewpoint_voice=debug").try_init();
        let engine = VoiceEngine::start_with_device(true, None);
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut last = String::new();
        let first_state = loop {
            let status = engine.status();
            let line = format!("state={:?} engine={:?} detail={:?}", status.state, status.engine, status.detail);
            if line != last {
                println!("{line}");
                last = line;
            }
            if status.state != VoiceState::Starting {
                break status.state;
            }
            assert!(Instant::now() < deadline, "voice engine stayed in Starting for 12 seconds");
            std::thread::sleep(Duration::from_millis(100));
        };

        assert_eq!(first_state, VoiceState::Listening);
        for _ in 0..3 {
            engine.set_muted(true);
            let muted = wait_for_state(&engine, VoiceState::Muted, Duration::from_secs(5));
            println!("muted: detail={:?}", muted.detail);
            // Let the worker finish tearing the session down, then confirm it stays muted.
            std::thread::sleep(Duration::from_millis(700));
            assert!(engine.is_muted());
            assert_eq!(engine.status().state, VoiceState::Muted);

            engine.set_muted(false);
            let resumed = wait_for_state(&engine, VoiceState::Listening, Duration::from_secs(12));
            assert!(resumed.engine.contains("Windows Speech"));
            println!("resumed: engine={:?} detail={:?}", resumed.engine, resumed.detail);
        }

        engine.stop();
        let stopped = engine.status();
        println!("stopped: state={:?} detail={:?}", stopped.state, stopped.detail);
        assert_eq!(stopped.state, VoiceState::Off);
    }

    #[test]
    fn common_nonphysical_hud_and_navigation_phrases_compile_to_exact_intent() {
        use crate::{parse_command, parse_wake_phrase, VoiceCommand, WakePhrase};
        for (phrase, expected) in [
            ("move hud to the top center", VoiceCommand::MoveHud(crate::HudPosition::TopCenter)),
            ("move hud to the middle left", VoiceCommand::MoveHud(crate::HudPosition::MiddleLeft)),
            ("move hud to the middle right", VoiceCommand::MoveHud(crate::HudPosition::MiddleRight)),
            ("move hud to the bottom center", VoiceCommand::MoveHud(crate::HudPosition::BottomCenter)),
            ("move the hud two pixels left", VoiceCommand::NudgeHud {dx:-2,dy:0}),
            ("move the hud five pixels left", VoiceCommand::NudgeHud {dx:-5,dy:0}),
            ("move the hud ten pixels right", VoiceCommand::NudgeHud {dx:10,dy:0}),
            ("move the hud twenty pixels up", VoiceCommand::NudgeHud {dx:0,dy:-20}),
            ("move the hud twenty five pixels down", VoiceCommand::NudgeHud {dx:0,dy:25}),
            ("reset hud position", VoiceCommand::ResetHudPosition),
            ("go to settings", VoiceCommand::OpenTab("settings".into())),
            ("open session history", VoiceCommand::OpenTab("sessions".into())),
        ] {
            assert!(OFFLINE_PHRASES.contains(&phrase));
            assert_eq!(parse_command(phrase), Some(expected.clone()));
            assert_eq!(parse_wake_phrase(&format!("Puffco, {phrase}"), "puffco"), WakePhrase::Command(expected));
            assert_eq!(parse_wake_phrase(phrase, "puffco"), WakePhrase::NoWake);
        }
    }
    #[test]
    fn offline_phrases_all_parse_to_commands() {
        for phrase in OFFLINE_PHRASES {
            assert!(crate::parse_command(phrase).is_some(), "offline grammar phrase does not parse: {phrase}");
        }
    }

#[test]
    fn wake_grammar_phrases_cover_every_wake_word_and_command() {
        use crate::{parse_command, parse_wake_phrase, WakePhrase};
        use std::collections::HashSet;
        let phrases = grammar_phrases();
        let mut seen = HashSet::new();
        for phrase in &phrases {
            assert!(seen.insert(phrase.as_str()), "duplicate grammar phrase: {phrase}");
        }
        for wake in &[("Puffco", "puffco"), ("Carta", "carta")] {
            assert!(phrases.contains(&wake.0.to_string()));
            assert_eq!(parse_wake_phrase(wake.0, wake.1), WakePhrase::WakeOnly, "wake only {}", wake.0);
            for command in OFFLINE_PHRASES {
                let spoken = format!("{}, {command}", wake.0);
                assert!(phrases.contains(&spoken));
                let expected = parse_command(command).expect("command phrase");
                assert_eq!(parse_wake_phrase(&spoken, wake.1), WakePhrase::Command(expected), "phrase: {spoken} for {}", wake.1);
            }
            // The same spoken phrase is rejected under a different selected wake word.
            let other = if wake.1 == "puffco" { "carta" } else { "puffco" };
            assert_eq!(parse_wake_phrase(&format!("{}, boost", wake.0), other), WakePhrase::NoWake);
        }
    }

    #[test]
    fn brand_wake_grammar_supplies_exact_split_forms_and_real_page_names() {
        use crate::{parse_wake_phrase, VoiceCommand, WakePhrase};
        for (wake, forms) in [("puffco", &["puffco", "puff co"][..]),
            ("carta", &["carta", "car ta", "car tah"][..])] {
            let phrases = grammar_phrases_for(wake);
            for form in forms {
                assert!(phrases.contains(&form.to_string()), "{form}");
                assert!(phrases.contains(&format!("{form}, open hud")));
                assert!(phrases.contains(&format!("hey {form}, open control deck")));
                assert_eq!(parse_wake_phrase(form, wake), WakePhrase::WakeOnly);
                assert_eq!(parse_wake_phrase(&format!("hey {form}, open control deck"), wake),
                    WakePhrase::Command(VoiceCommand::OpenTab("dashboard".into())));
            }
            for (spoken, page) in [("open heat curve studio", "curves"),
                ("open flash profiles", "profiles"), ("open mood lights", "lantern"),
                ("open history", "sessions"), ("show settings", "settings"),
                ("show appearance", "appearance")] {
                assert!(phrases.contains(&format!("{wake}, {spoken}")));
                assert_eq!(parse_wake_phrase(&format!("{wake}, {spoken}"), wake),
                    WakePhrase::Command(VoiceCommand::OpenTab(page.into())));
            }
            assert!(!phrases.contains(&"puff company".to_string()));
            assert!(!phrases.contains(&"car talk".to_string()));
        }
    }

    #[test]
    fn custom_phrase_is_compiled_and_gated() {
        use crate::{parse_wake_phrase, WakePhrase, VoiceCommand};
        let phrases = grammar_phrases_for("opal assistant");
        assert!(phrases.contains(&"opal assistant".to_string()));
        assert!(phrases.contains(&"opal assistant, open hud".to_string()));
        assert!(phrases.contains(&"hey opal assistant, open hud".to_string()));
        assert!(!phrases.contains(&"Puffco".to_string()));
        assert_eq!(parse_wake_phrase("Opal assistant, open hud", "opal assistant"), WakePhrase::Command(VoiceCommand::OpenHud));
        assert_eq!(parse_wake_phrase("opal, open hud", "opal assistant"), WakePhrase::NoWake);
    }
    #[test]
    fn offline_phrases_are_unique_and_cover_led_commands() {
        use crate::VoiceCommand;
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        for phrase in OFFLINE_PHRASES {
            assert!(seen.insert(*phrase), "duplicate offline grammar phrase: {phrase}");
        }
        assert!(OFFLINE_PHRASES.len() >= 140, "expected the LED phrases in the grammar, got {}", OFFLINE_PHRASES.len());
        let parsed: Vec<VoiceCommand> = OFFLINE_PHRASES.iter().filter_map(|p| crate::parse_command(p)).collect();
        let has = |pred: &dyn Fn(&VoiceCommand) -> bool| parsed.iter().any(pred);
        assert!(has(&|c| matches!(c, VoiceCommand::SetBrightness(_))));
        assert!(has(&|c| matches!(c, VoiceCommand::BrightnessUp)));
        assert!(has(&|c| matches!(c, VoiceCommand::BrightnessDown)));
        assert!(has(&|c| matches!(c, VoiceCommand::LedSpeedUp)));
        assert!(has(&|c| matches!(c, VoiceCommand::LedSpeedDown)));
        assert!(has(&|c| matches!(c, VoiceCommand::RunLedShow(Some(name)) if name.as_str() == "chill vibe")));
        assert!(has(&|c| matches!(c, VoiceCommand::RunLedShow(Some(name)) if name.as_str() == "party mode")));
        assert!(has(&|c| matches!(c, VoiceCommand::RunLedShow(None))));
        assert!(has(&|c| matches!(c, VoiceCommand::StopLedShow)));
        assert!(has(&|c| matches!(c, VoiceCommand::AutoSessionGlow(true))));
        assert!(has(&|c| matches!(c, VoiceCommand::AutoSessionGlow(false))));
        assert!(has(&|c| matches!(c, VoiceCommand::SetPalette(_))));
        for kind in ["pulse", "strobe", "fireworks", "meteor", "tide", "glitter"] {
            assert!(has(&|c| matches!(c, VoiceCommand::LanternSelect(id) if id.as_str() == kind)), "missing lantern effect in grammar: {kind}");
        }
        // Fixed list: every phrase parses to the same command on repeated calls.
        for phrase in OFFLINE_PHRASES {
            let first = crate::parse_command(phrase);
            assert_eq!(first, crate::parse_command(phrase), "non-deterministic grammar phrase: {phrase}");
        }
    }
}
