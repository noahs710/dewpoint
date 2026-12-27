use serde::{Deserialize, Serialize};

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
    pub fn is_timeout(&self) -> bool {
        matches!(self, CoreError::Timeout)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub error: String,
}
