use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

use crate::error::CoreError;
use crate::link::Link;
use crate::protocol::*;

pub const REQUEST_TIMEOUT: Duration = Duration::from_millis(4500);

struct Request {
    opcode: u8,
    payload: Vec<u8>,
    close: bool,
    reply: oneshot::Sender<Result<Vec<u8>, CoreError>>,
}

/// Serialized Lorax VFS client: one transaction in flight, sequence-matched replies.
pub struct LoraxClient {
    tx: mpsc::Sender<Request>,
    limits: Arc<RwLock<Limits>>,
    dead: Arc<AtomicBool>,
}

impl LoraxClient {
    pub fn spawn(link: Arc<dyn Link>) -> Arc<Self> {
        let (tx, mut rx) = mpsc::channel::<Request>(64);
        let limits = Arc::new(RwLock::new(Limits::default()));
        let dead = Arc::new(AtomicBool::new(false));
        let limits_bg = limits.clone();
        let dead_bg = dead.clone();
        tokio::spawn(async move {
            let mut seq: u16 = 0;
            let mut failures: u32 = 0;
            while let Some(req) = rx.recv().await {
                if req.close {
                    dead_bg.store(true, Ordering::Relaxed);
                    link.disconnect().await;
                    let _ = req.reply.send(Ok(Vec::new()));
                    break;
                }
                if dead_bg.load(Ordering::Relaxed) {
                    let _ = req.reply.send(Err(CoreError::NotConnected));
                    continue;
                }
                seq = seq.wrapping_add(1);
                if seq == 0 {
                    seq = 1;
                }
                let frame = build_command(seq, req.opcode, &req.payload);
                let send_res = match tokio::time::timeout(std::time::Duration::from_secs(4), link.send(frame)).await {
                    Ok(r) => r,
                    Err(_) => Err(CoreError::Timeout),
                };
                if let Err(e) = send_res {
                    failures += 1;
                    if failures >= 3 {
                        dead_bg.store(true, Ordering::Relaxed);
                    }
                    let _ = req.reply.send(Err(e));
                    continue;
                }
                let res = wait_reply(link.as_ref(), seq).await;
                match &res {
                    Ok(_) => failures = 0,
                    Err(CoreError::Timeout) => {
                        failures += 1;
                        if failures >= 5 {
                            dead_bg.store(true, Ordering::Relaxed);
                        }
                    }
                    Err(_) => {}
                }
                if req.opcode == OP_GET_LIMITS {
                    if let Ok(data) = &res {
                        if let Ok(mut l) = limits_bg.write() {
                            *l = parse_limits(data);
                        }
                    }
                }
                let _ = req.reply.send(res);
            }
            let _ = limits_bg;
        });
        Arc::new(LoraxClient { tx, limits, dead })
    }

    pub fn limits(&self) -> Limits {
        self.limits.read().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    pub fn mark_dead(&self) {
        self.dead.store(true, Ordering::Relaxed);
    }

    pub async fn request(&self, opcode: u8, payload: Vec<u8>) -> Result<Vec<u8>, CoreError> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(Request { opcode, payload, close: false, reply: tx })
            .await
            .map_err(|_| CoreError::NotConnected)?;
        rx.await.map_err(|_| CoreError::NotConnected)?
    }

    /// Stop the background task and disconnect the underlying link.
    pub async fn shutdown(&self) {
        self.dead.store(true, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        if self.tx.send(Request { opcode: 0, payload: Vec::new(), close: true, reply: tx }).await.is_ok() {
            let _ = rx.await;
        }
    }

    pub async fn fetch_limits(&self) -> Result<Limits, CoreError> {
        self.request(OP_GET_LIMITS, Vec::new()).await?;
        Ok(self.limits())
    }

    pub async fn unlock(&self) -> Result<(), CoreError> {
        let seed = self.request(OP_GET_ACCESS_SEED, Vec::new()).await?;
        let token = auth_token(&seed).ok_or_else(|| CoreError::Protocol(format!("short seed ({} bytes)", seed.len())))?;
        self.request(OP_UNLOCK_ACCESS, token.to_vec()).await?;
        Ok(())
    }

    fn max_read(&self, want: u16) -> u16 {
        let payload_cap = self.limits().max_payload.saturating_sub(12).max(16);
        want.min(payload_cap.max(64))
    }

    pub async fn read(&self, path: &str, max_len: u16) -> Result<Vec<u8>, CoreError> {
        let payload = read_short_payload(path, self.max_read(max_len));
        self.request(OP_READ_SHORT, payload).await
    }

    /// Complete bounded register read, with exact stat and offset chunks. A failed,
    /// changing or unsupported stat is not a complete read and cannot admit flash writes.
    pub(crate) async fn read_complete(&self, path: &str, limit: usize) -> Result<Vec<u8>, CoreError> {
        let stat = |d: &[u8]| -> Result<usize, CoreError> {
            let arr: [u8; 4] = d.try_into().map_err(|_| CoreError::Protocol("invalid register stat".into()))?;
            let n = u32::from_le_bytes(arr) as usize;
            if n == 0 || n > limit || n > u16::MAX as usize {
                return Err(CoreError::Unsupported("register length outside safe bounds".into()));
            }
            Ok(n)
        };
        let n = stat(&self.request(OP_STAT_SHORT, path.as_bytes().to_vec()).await?)?;
        let chunk_limit = self.limits().max_payload.saturating_sub(12) as usize;
        if chunk_limit < 8 { return Err(CoreError::Unsupported("register transport limit".into())); }
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let count = (n - out.len()).min(chunk_limit);
            let mut payload = read_short_payload(path, count as u16);
            payload[..2].copy_from_slice(&(out.len() as u16).to_le_bytes());
            let chunk = self.request(OP_READ_SHORT, payload).await?;
            if chunk.len() != count { return Err(CoreError::Protocol("incomplete register read".into())); }
            out.extend(chunk);
        }
        if stat(&self.request(OP_STAT_SHORT, path.as_bytes().to_vec()).await?)? != n {
            return Err(CoreError::Protocol("register changed while reading".into()));
        }
        Ok(out)
    }

    pub async fn write(&self, path: &str, data: &[u8], flags: u8) -> Result<(), CoreError> {
        let payload = write_short_payload(path, flags, data);
        let cap = self.limits().max_payload as usize;
        if payload.len() + 3 > cap {
            return Err(CoreError::Protocol(format!(
                "write too large for one frame ({} + 3 > {cap})",
                payload.len()
            )));
        }
        self.request(OP_WRITE_SHORT, payload).await.map(|_| ())
    }

    pub async fn stat(&self, path: &str) -> Result<u32, CoreError> {
        let data = self.request(OP_STAT_SHORT, path.as_bytes().to_vec()).await?;
        Ok(data.get(0..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(data.len() as u32))
    }
}

async fn wait_reply(link: &dyn Link, seq: u16) -> Result<Vec<u8>, CoreError> {
    let deadline = tokio::time::Instant::now() + REQUEST_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(CoreError::Timeout);
        }
        match tokio::time::timeout(remaining, link.recv()).await {
            Err(_) => return Err(CoreError::Timeout),
            Ok(Err(e)) => return Err(e),
            Ok(Ok(frame)) => {
                if let Some(r) = parse_reply(&frame) {
                    if r.seq == seq {
                        return if r.status == 0 { Ok(r.data) } else { Err(CoreError::Lorax(r.status)) };
                    }
                }
            }
        }
    }
}
