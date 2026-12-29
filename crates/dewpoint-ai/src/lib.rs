//! Optional local-AI voice and sight for Dewpoint.
//!
//! - [catalog]: pinned artifact URLs, sizes, SHA-256 digests, and installed file layouts.
//! - [store]: ai_dir resolution, verified downloads, install/uninstall, status, enable flag.
//! - [speech]: whisper.cpp transcription and PCM16 WAV helpers.
//! - [screen]: GDI primary-screen capture to BMP and foreground window info.
//! - [vision]: SmolVLM-256M interpretation with schema-constrained output and tolerant parsing.
//! - [commands]: deterministic, model-free voice command parsing.
//! - [audio]: WASAPI 16 kHz mono capture with an energy-based utterance detector.

pub mod audio;
pub mod catalog;
pub mod commands;
mod image_input;
mod process;
pub mod screen;
pub mod speech;
pub mod speech_acceleration;
pub mod store;
pub mod tts;
pub mod pocket_tts;
pub mod vision;

pub use store::{
    Config, InstallError, InstallPhase, InstallProgress, InstallReport, InstallState, Status,
    ai_dir, install, install_in, status, status_in, uninstall, uninstall_in,
};
pub use vision::{
    AiAction, AiContext, AiResult, HudAnchor, HudRect, effective_actions, interpret, interpret_in,
    parse_model_output,
};

/// Total download size of every component in bytes.
pub fn download_bytes() -> u64 {
    catalog::total_download_bytes()
}

/// Total on-disk size after a complete install in bytes.
pub fn disk_bytes() -> u64 {
    catalog::total_disk_bytes()
}
