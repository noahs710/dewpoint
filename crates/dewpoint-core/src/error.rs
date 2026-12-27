use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartStage {
    Wake,
    SelectProfile,
    StartCommand,
}

impl std::fmt::Display for StartStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Wake => "waking the device",
            Self::SelectProfile => "selecting the profile",
            Self::StartCommand => "requesting session start",
        })
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum CoreError {
    #[error("bluetooth: {0}")]
    Ble(String),
    #[error("device not connected")]
    NotConnected,
    #[error("device timed out")]
    Timeout,
    #[error("device rejected command (status {0:#04x})")]
    Lorax(u8),
    #[error("Device rejected the command while {stage} (status {code:#04x}). No automatic retry.")]
    StartRejected { stage: StartStage, code: u8 },
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("pairing needed: {0}")]
    NotPaired(String),
    #[error("unsupported device: {0}")]
    Unsupported(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("io: {0}")]
    Io(String),
    #[error("storage: {0}")]
    Storage(String),
    #[error("interrupted")]
    Interrupted,
    #[error("{0}")]
    Other(String),
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::Io(e.to_string())
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::Storage(e.to_string())
    }
}

impl CoreError {
    /// Preserve protocol status and distinguish the failing step. Do not reinterpret
    /// status values without verified firmware evidence, or hide disconnection/timeouts.
    pub fn at_start_stage(self, stage: StartStage) -> Self {
        match self {
            Self::Lorax(code) => Self::StartRejected { stage, code },
            other => other,
        }
    }

    pub fn is_timeout(&self) -> bool {
        matches!(self, CoreError::Timeout)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub error: String,
}

#[cfg(test)]
mod start_diagnostic_tests {
    use super::*;
    #[test]
    fn identical_raw_status_is_distinguished_by_rejected_step() {
        for stage in [StartStage::Wake, StartStage::SelectProfile, StartStage::StartCommand] {
            let err = CoreError::Lorax(0x02).at_start_stage(stage);
            assert!(matches!(err, CoreError::StartRejected { stage: actual, code: 0x02 } if actual == stage));
            assert!(err.to_string().contains(&stage.to_string()));
            assert!(err.to_string().contains("status 0x02"));
            assert!(!err.to_string().contains("not found")); // Physical meaning is not established.
        }
    }
    #[test]
    fn disconnect_and_timeout_retain_their_meaning() {
        assert!(CoreError::Timeout.at_start_stage(StartStage::Wake).is_timeout());
        assert!(matches!(CoreError::NotConnected.at_start_stage(StartStage::SelectProfile), CoreError::NotConnected));
    }
}
