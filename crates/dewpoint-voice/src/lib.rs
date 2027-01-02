//! Voice control engine for Dewpoint.
//!
//! Hands-free control of the app through the built-in Windows speech recognizer, running on the
//! worker thread spawned by [`VoiceEngine::start`]. The in-process SAPI recognizer binds a chosen
//! capture endpoint (or the Windows default) in shared mode, so apps such as Discord or games keep
//! using the microphone while Dewpoint listens; the engine never opens the microphone in exclusive mode.
//! Selecting a microphone and enabling online dictation uses SAPI's dictation grammar; the WinRT
//! recognizer is used for online dictation on the Windows default microphone.
//!
//! # Polling from a UI (eframe)
//!
//! ```no_run
//! use dewpoint_voice::{VoiceEngine, VoiceEvent, VoiceState};
//! use tokio::sync::broadcast::error::TryRecvError;
//!
//! let engine = VoiceEngine::start();
//! let mut commands = engine.subscribe_commands();
//!
//! loop {
//!     // 1. Drain recognized commands (non-blocking).
//!     loop {
//!         match commands.try_recv() {
//!             Ok(VoiceEvent { command, phrase }) => {
//!                 println!("voice: {phrase:?} -> {command:?}");
//!                 // dispatch `command` to the app
//!             }
//!             Err(TryRecvError::Empty) | Err(TryRecvError::Closed) => break,
//!             Err(TryRecvError::Lagged(skipped)) => {
//!                 eprintln!("voice: skipped {skipped} commands");
//!             }
//!         }
//!     }
//!
//!     // 2. Read the status snapshot for the mic meter, captions and state chips.
//!     let status = engine.status();
//!     let _ = (status.state == VoiceState::Listening, status.input_level, status.partial_phrase, status.last_command);
//!
//!     // 3. Mute button: releases the microphone; unmute restarts listening.
//!     // engine.set_muted(true);
//!     break;
//! }
//! ```
//!
//! Saying "mute" emits [`VoiceCommand::Mute`] and also mutes the engine itself (releasing the
//! microphone); the UI un-mutes through [`VoiceEngine::set_muted`]`(false)`.

pub mod engine;
#[cfg(any(windows, test))]
mod conversation;
#[cfg(any(windows, test))]
pub use conversation::{preview_request, recording_ui_request, retry_hint};
mod hands_free;
pub use hands_free::HandsFree;
pub mod local_settings;
pub mod capture_owner;
#[cfg(any(windows, test))]
mod auto_input;
#[cfg(any(windows, test))]
mod whisper_live;
pub mod parser;
mod phrasebook;
pub mod types;
#[cfg(windows)]
mod winrt;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
pub mod sapi;

pub use engine::{VoiceEngine,VoiceStopReceipt};
#[cfg(any(windows, test))]
pub use whisper_live::{LocalCaptionMode,exact_direct_start_phrase,practice};
pub use parser::{
    parse_command, parse_number_words, parse_wake_phrase, wake_word, WakePhrase, WakeWord,
    DEFAULT_TIME_STEP, DEFAULT_WAKE_WORD, WAKE_WORDS,
};
pub use types::{
    clamp_dab_duration, command_label, AppPreference, HistoryFilterVoice, HudPosition, VoiceCommand, VoiceEvent, VoicePrefs, VoiceStatusQuery,
    VoiceReviewDecision, VoiceReviewDecisionEvent, VoiceReviewEvent, VoiceStartEvidence, VoiceStartMode, VoiceStopEvidence, VoiceState, VoiceStatus, DAB_MAX_DURATION_S, DAB_MIN_DURATION_S, DEFAULT_HUD_ANCHOR,
    DEFAULT_PHRASE_WINDOW_MS, HUD_ANCHORS, MAX_HUD_OFFSET_PX, MAX_PHRASE_WINDOW_MS,
    MIN_PHRASE_WINDOW_MS, PHRASE_WINDOW_STEP_MS,
};
#[cfg(windows)]
pub use sapi::{auto_input_endpoint_checked, input_devices, input_devices_checked};

/// One active Windows audio capture endpoint verified by WASAPI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDevice {
    /// Native endpoint ID, or a matching legacy SAPI token ID if available.
    pub id: String,
    /// Friendly endpoint name such as "Headset Microphone (OBS Virtual Audio)".
    pub name: String,
    /// Whether Windows currently uses this endpoint as the default capture device.
    pub is_default: bool,
}

/// Legacy SAPI audio tokens previously persisted a registry path ending
/// in the actual MMDevice endpoint ID. Unwrap only the exact supported prefix;
/// arbitrary paths and display names are never accepted as a device identity.
pub(crate) fn native_input_endpoint_id(id: &str) -> &str {
    let Some((prefix, endpoint)) = id.rsplit_once('\\') else { return id; };
    if !endpoint.is_empty() && [
        r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\AudioInput\TokenEnums\MMAudioIn",
        r"HKLM\SOFTWARE\Microsoft\Speech\AudioInput\TokenEnums\MMAudioIn",
    ].iter().any(|known| prefix.eq_ignore_ascii_case(known)) {
        endpoint
    } else {
        id
    }
}

/// Compare exact endpoint identity across native IDs and supported legacy
/// tokens. No friendly-name, substring, or new-default fallback.
pub fn same_input_endpoint(left: &str, right: &str) -> bool {
    !left.trim().is_empty() && !right.trim().is_empty()
        && native_input_endpoint_id(left).eq_ignore_ascii_case(native_input_endpoint_id(right))
}

#[cfg(not(windows))]
pub fn auto_input_endpoint_checked() -> Result<String, String> {
    Err("Automatic audio endpoint selection is available on Windows only.".into())
}

#[cfg(not(windows))]
pub fn input_devices_checked() -> Result<Vec<InputDevice>, String> {
    Err("Audio endpoint enumeration is available on Windows only.".into())
}

#[cfg(not(windows))]
pub fn input_devices() -> Vec<InputDevice> {
    Vec::new()
}

/// Generic engine identifier shown before a concrete recognition mode is active.
pub const ENGINE_NAME: &str = "Windows Speech (shared mic)";

#[cfg(windows)]
fn open_ms_settings(page: &str) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new("cmd")
        .args(["/C", "start", "", page])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
}

/// Opens the Windows microphone privacy settings page (`ms-settings:privacy-microphone`).
#[cfg(windows)]
pub fn open_mic_privacy_settings() -> std::io::Result<()> {
    open_ms_settings("ms-settings:privacy-microphone")
}

/// Opens the Windows speech privacy settings page (`ms-settings:privacy-speech`), where
/// "Online speech recognition" is toggled for free-form dictation.
#[cfg(windows)]
pub fn open_speech_privacy_settings() -> std::io::Result<()> {
    open_ms_settings("ms-settings:privacy-speech")
}

/// Opens the Windows microphone privacy settings page. Windows only.
#[cfg(not(windows))]
pub fn open_mic_privacy_settings() -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "Windows only"))
}

/// Opens the Windows speech privacy settings page. Windows only.
#[cfg(not(windows))]
pub fn open_speech_privacy_settings() -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "Windows only"))
}
pub fn open_sound_settings() -> std::io::Result<()> {
    #[cfg(windows)]
    { open_ms_settings("ms-settings:sound") }
    #[cfg(not(windows))]
    { Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "Windows only")) }
}
