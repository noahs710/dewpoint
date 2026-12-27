use crate::error::CoreError;
use async_trait::async_trait;

/// Frame-level transport (BLE GATT notifications or an in-process virtual device).
#[async_trait]
pub trait Link: Send + Sync {
    fn mtu(&self) -> Option<u16> { None }
    async fn send(&self, data: Vec<u8>) -> Result<(), CoreError>;
    async fn recv(&self) -> Result<Vec<u8>, CoreError>;
    async fn disconnect(&self) {}
}
