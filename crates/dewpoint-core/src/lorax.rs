use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

use crate::error::CoreError;
use crate::link::Link;
use crate::protocol::*;

pub const REQUEST_TIMEOUT: Duration = Duration::from_millis(4500);
pub const SEND_TIMEOUT: Duration = Duration::from_millis(4000);
const REPLY_FAILURES_BEFORE_DEAD: u32 = 5;
const SEND_FAILURES_BEFORE_DEAD: u32 = 3;
const DISCONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const REQUEST_GRACE: Duration = Duration::from_millis(250);

struct Request {
    opcode: u8,
    payload: Vec<u8>,
    reply: oneshot::Sender<Result<Vec<u8>, CoreError>>,
    deadline: tokio::time::Instant,
}

#[derive(Debug)]
enum BatchFailure {
    Send(CoreError),
    Reply(CoreError),
}

pub struct LoraxClient {
    tx: mpsc::Sender<Request>,
    limits: Arc<RwLock<Limits>>,
    dead: Arc<AtomicBool>,
    grouping: Arc<AtomicBool>,
    link: Arc<dyn Link>,
    worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
    request_timeout: Duration,
}

impl Drop for LoraxClient {
    fn drop(&mut self) {
        self.dead.store(true, Ordering::Release);
        if let Some(handle) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
            handle.abort();
        }
    }
}

impl LoraxClient {
    pub fn spawn(link: Arc<dyn Link>) -> Arc<Self> {
        Self::spawn_with(link, SEND_TIMEOUT, REQUEST_TIMEOUT)
    }

    fn spawn_with(link: Arc<dyn Link>, send_timeout: Duration, reply_timeout: Duration) -> Arc<Self> {
        let (tx, mut rx) = mpsc::channel::<Request>(64);
        let limits = Arc::new(RwLock::new(Limits::default()));
        let dead = Arc::new(AtomicBool::new(false));
        // Default limits describe the legacy fallback, not a negotiated
        // ability to handle simultaneous reads. Publish only confirmed
        // negotiation and disable after an actor-side grouping failure.
        let grouping = Arc::new(AtomicBool::new(false));
        let limits_bg = limits.clone();
        let dead_bg = dead.clone();
        let grouping_bg = grouping.clone();
        let link_bg = link.clone();
        let worker = tokio::spawn(async move {
            let mut seq: u16 = 0;
            let mut failures: u32 = 0;
            let mut read_window = 1;
            let mut next = None;
            loop {
                let Some(req) = (match next.take() {
                    Some(request) => Some(request),
                    None => rx.recv().await,
                }) else { break };
                if req.reply.is_closed() { continue; }
                if dead_bg.load(Ordering::Acquire) {
                    let _ = req.reply.send(Err(CoreError::NotConnected));
                    continue;
                }
                // The caller's absolute deadline includes time spent queued.
                // Never start transmitting an expired request even if its
                // receiver has not yet been polled to observe the timeout.
                let now = tokio::time::Instant::now();
                if now >= req.deadline {
                    let _ = req.reply.send(Err(CoreError::Timeout));
                    continue;
                }
                seq = next_client_seq(seq);
                let frame = build_command(seq, req.opcode, &req.payload);
                // Bound both transport readiness (including reconnection) and
                // the wire send by the caller's remaining absolute budget.
                // Timeout may still mean a write was submitted to the OS; it
                // is never retried automatically or treated as unexecuted.
                let send_deadline = req.deadline.min(now + send_timeout);
                let send_res = send_before_deadline(link_bg.as_ref(), frame, send_deadline).await;
                if let Err(e) = send_res {
                    failures += 1;
                    if matches!(e, CoreError::NotConnected) || failures >= SEND_FAILURES_BEFORE_DEAD {
                        dead_bg.store(true, Ordering::Release);
                    }
                    let _ = req.reply.send(Err(e));
                    continue;
                }
                if req.opcode == OP_READ_SHORT && read_window > 1 && !rx.is_empty() {
                    let first_seq = seq;
                    let mut group = Vec::with_capacity(read_window);
                    while group.len() + 1 < read_window {
                        let Ok(read) = rx.try_recv() else { break };
                        if read.opcode != OP_READ_SHORT {
                            next = Some(read);
                            break;
                        }
                        if read.reply.is_closed() { continue; }
                        if tokio::time::Instant::now() >= read.deadline {
                            let _ = read.reply.send(Err(CoreError::Timeout));
                            continue;
                        }
                        seq = next_client_seq(seq);
                        group.push((seq, read));
                    }
                    // A queued write (or only canceled reads) is not a batch.
                    // Preserve the ordinary reply-timeout policy in that case.
                    if !group.is_empty() {
                        let batch_deadline = req.deadline.min(tokio::time::Instant::now() + reply_timeout);
                        group.insert(0, (first_seq, req));
                        let result = complete_reads(link_bg.as_ref(), &mut group, send_timeout,
                            batch_deadline, dead_bg.as_ref()).await;
                        if let Err(failure) = result {
                            read_window = 1;
                            grouping_bg.store(false, Ordering::Release);
                            let (error, send_failure) = match failure {
                                BatchFailure::Send(error) => (error, true),
                                BatchFailure::Reply(error) => (error, false),
                            };
                            if matches!(error, CoreError::NotConnected) {
                                dead_bg.store(true, Ordering::Release);
                            } else if send_failure || matches!(error, CoreError::Timeout) {
                                failures += 1;
                                let threshold = if send_failure { SEND_FAILURES_BEFORE_DEAD } else { REPLY_FAILURES_BEFORE_DEAD };
                                if failures >= threshold {
                                    dead_bg.store(true, Ordering::Release);
                                }
                            }
                            for (_, read) in group { let _ = read.reply.send(Err(error.clone())); }
                        } else {
                            failures = 0;
                        }
                        continue;
                    }
                }
                let reply_deadline = req.deadline.min(tokio::time::Instant::now() + reply_timeout);
                let res = match wait_reply(link_bg.as_ref(), seq, reply_deadline).await {
                    Ok(reply) => {
                        // A valid reply with this request's sequence proves transport
                        // liveness even when the device rejected the operation. Keep
                        // the rejection itself visible, but end the failure streak.
                        failures = 0;
                        if reply.status == 0 { Ok(reply.data) } else { Err(CoreError::Lorax(reply.status)) }
                    }
                    Err(error) => {
                        match &error {
                            CoreError::Timeout => {
                                failures += 1;
                                if failures >= REPLY_FAILURES_BEFORE_DEAD {
                                    dead_bg.store(true, Ordering::Release);
                                }
                            }
                            CoreError::NotConnected => dead_bg.store(true, Ordering::Release),
                            _ => {}
                        }
                        Err(error)
                    }
                };
                if req.opcode == OP_GET_LIMITS {
                    if let Ok(data) = &res {
                        if let Ok(mut l) = limits_bg.write() {
                            *l = parse_limits(data);
                            read_window = if data.len() >= 6 { usize::from(l.max_commands).clamp(1, 4) } else { 1 };
                            grouping_bg.store(read_window > 1, Ordering::Release);
                        }
                    }
                }
                let _ = req.reply.send(res);
            }
        });
        Arc::new(LoraxClient {
            tx,
            limits,
            dead,
            grouping,
            link,
            worker: Mutex::new(Some(worker)),
            request_timeout: send_timeout + reply_timeout + REQUEST_GRACE,
        })
    }

    #[cfg(test)]
    fn spawn_timed(link: Arc<dyn Link>, send_timeout: Duration, reply_timeout: Duration) -> Arc<Self> {
        Self::spawn_with(link, send_timeout, reply_timeout)
    }

    pub fn limits(&self) -> Limits {
        self.limits.read().map(|l| l.clone()).unwrap_or_default()
    }

    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Acquire)
    }

    /// A negotiated read window is currently usable. Advisory only: the
    /// actor still serializes whenever the window narrows after this check.
    pub(crate) fn can_group_reads(&self) -> bool {
        self.grouping.load(Ordering::Acquire) && !self.is_dead()
    }

    pub fn mark_dead(&self) {
        self.dead.store(true, Ordering::Release);
    }

    pub async fn request(&self, opcode: u8, payload: Vec<u8>) -> Result<Vec<u8>, CoreError> {
        if self.dead.load(Ordering::Acquire) {
            return Err(CoreError::NotConnected);
        }
        let (tx, rx) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + self.request_timeout;
        tokio::time::timeout_at(deadline, self.tx.send(Request { opcode, payload, reply: tx, deadline }))
            .await.map_err(|_| CoreError::Timeout)?
            .map_err(|_| CoreError::NotConnected)?;
        match tokio::time::timeout_at(deadline, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(CoreError::NotConnected),
            Err(_) => Err(CoreError::Timeout),
        }
    }

    /// Stop the background task and disconnect the underlying link. A stale
    /// client can never disconnect a newer connection: the worker is aborted
    /// and disconnection is owned by the link's generation check.
    pub async fn shutdown(&self) {
        self.dead.store(true, Ordering::Release);
        let worker = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(handle) = worker {
            handle.abort();
            let _ = tokio::time::timeout(DISCONNECT_TIMEOUT, handle).await;
        }
        let _ = tokio::time::timeout(DISCONNECT_TIMEOUT, self.link.disconnect()).await;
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

    fn frame_cap(&self) -> usize {
        let protocol_cap = self.limits().max_payload as usize;
        match self.link.mtu() {
            Some(mtu) => protocol_cap.min((mtu as usize).saturating_sub(3).max(1)),
            None => protocol_cap,
        }
    }

    fn max_read(&self, want: u16) -> u16 {
        let payload_cap = self.frame_cap().saturating_sub(12).max(16);
        want.min(payload_cap.min(u16::MAX as usize) as u16)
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
        let chunk_limit = self.frame_cap().saturating_sub(12);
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
        let cap = self.frame_cap();
        let overhead = 7 + path.len();
        let max_data = cap.checked_sub(overhead).filter(|n| *n >= 1)
            .ok_or_else(|| CoreError::Protocol(format!("write path too long for frame ({overhead} > {cap})")))?;
        if data.len() > u16::MAX as usize {
            return Err(CoreError::Protocol("write exceeds 65535 bytes".into()));
        }
        if data.len() <= max_data {
            let payload = write_short_payload(path, flags, data);
            return self.request(OP_WRITE_SHORT, payload).await.map(|_| ());
        }
        self.write_file(path, flags, data, cap).await
    }

    async fn write_file(&self, path: &str, flags: u8, data: &[u8], cap: usize) -> Result<(), CoreError> {
        let open_overhead = 4 + path.len();
        if open_overhead > cap {
            return Err(CoreError::Protocol(format!("write path too long for file open ({open_overhead} > {cap})")));
        }
        let chunk_len = cap.saturating_sub(7);
        if chunk_len == 0 {
            return Err(CoreError::Protocol("frame too small for file write".into()));
        }
        let mut open = Vec::with_capacity(1 + path.len());
        open.push(flags);
        open.extend_from_slice(path.as_bytes());
        let handle = self.request(OP_FILE_OPEN, open).await?;
        let fd = handle.get(..2).ok_or_else(|| CoreError::Protocol("short file handle".into()))?.to_vec();
        let mut result = Ok(());
        for (index, chunk) in data.chunks(chunk_len).enumerate() {
            let mut packet = Vec::with_capacity(4 + chunk.len());
            packet.extend_from_slice(&fd);
            packet.extend_from_slice(&((index * chunk_len) as u16).to_le_bytes());
            packet.extend_from_slice(chunk);
            if let Err(e) = self.request(OP_FILE_WRITE, packet).await {
                result = Err(e);
                break;
            }
        }
        let close = self.request(OP_FILE_CLOSE, fd).await;
        match result {
            Err(e) => {
                let _ = close;
                Err(e)
            }
            Ok(()) => close.map(|_| ()),
        }
    }

    pub async fn stat(&self, path: &str) -> Result<u32, CoreError> {
        let data = self.request(OP_STAT_SHORT, path.as_bytes().to_vec()).await?;
        Ok(data.get(0..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(data.len() as u32))
    }
}

/// Prioritize expiry when the transport becomes ready on the same wake as its
/// deadline. The transport future can be dropped while waiting for readiness;
/// a send submitted to the OS before expiry is still potentially executed.
async fn send_before_deadline(link: &dyn Link, frame: Vec<u8>, deadline: tokio::time::Instant) -> Result<(), CoreError> {
    if tokio::time::Instant::now() >= deadline {
        return Err(CoreError::Timeout);
    }
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(deadline) => Err(CoreError::Timeout),
        result = link.send(frame) => result,
    }
}

async fn recv_before_deadline(link: &dyn Link, deadline: tokio::time::Instant) -> Result<Vec<u8>, CoreError> {
    if tokio::time::Instant::now() >= deadline {
        return Err(CoreError::Timeout);
    }
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(deadline) => Err(CoreError::Timeout),
        result = link.recv() => result,
    }
}

async fn complete_reads(
    link: &dyn Link,
    group: &mut Vec<(u16, Request)>,
    send_timeout: Duration,
    mut deadline: tokio::time::Instant,
    dead: &AtomicBool,
) -> Result<(), BatchFailure> {
    // The first request is already sent; retain its sequence until its reply is
    // drained even if its caller canceled. Do not transmit canceled extra reads.
    let mut index = 1;
    while index < group.len() {
        if dead.load(Ordering::Acquire) {
            return Err(BatchFailure::Send(CoreError::NotConnected));
        }
        let now = tokio::time::Instant::now();
        let (seq, read) = &group[index];
        if read.reply.is_closed() || now >= read.deadline {
            let (_, expired) = group.remove(index);
            let _ = expired.reply.send(Err(CoreError::Timeout));
            continue;
        }
        if now >= deadline {
            return Err(BatchFailure::Send(CoreError::Timeout));
        }
        let send_deadline = deadline.min(read.deadline).min(now + send_timeout);
        send_before_deadline(link, build_command(*seq, OP_READ_SHORT, &read.payload), send_deadline)
            .await.map_err(BatchFailure::Send)?;
        // A transmitted read remains in the window until a matching reply
        // arrives or the bounded window expires; no later write can overtake it.
        deadline = deadline.min(read.deadline);
        index += 1;
    }
    while !group.is_empty() {
        if dead.load(Ordering::Acquire) {
            return Err(BatchFailure::Reply(CoreError::NotConnected));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(BatchFailure::Reply(CoreError::Timeout));
        }
        let frame = recv_before_deadline(link, deadline).await.map_err(BatchFailure::Reply)?;
        let Some(reply) = parse_reply(&frame) else { continue };
        if let Some(index) = group.iter().position(|(seq, _)| *seq == reply.seq) {
            let (_, read) = group.swap_remove(index);
            let result = if reply.status == 0 { Ok(reply.data) } else { Err(CoreError::Lorax(reply.status)) };
            let _ = read.reply.send(result);
        }
    }
    Ok(())
}

async fn wait_reply(link: &dyn Link, seq: u16, deadline: tokio::time::Instant) -> Result<Reply, CoreError> {
    loop {
        let frame = recv_before_deadline(link, deadline).await?;
        if let Some(r) = parse_reply(&frame) {
            if r.seq == seq { return Ok(r); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Mutex as AsyncMutex;

    type AutoReply = Box<dyn FnMut(&[u8]) -> Vec<Vec<u8>> + Send>;

    struct MockInner {
        sent: Vec<Vec<u8>>,
        queued_before_send: Vec<usize>,
        queue: VecDeque<Result<Vec<u8>, CoreError>>,
        auto: Option<AutoReply>,
        recv_hang: bool,
        send_hang: bool,
        send_error: Option<CoreError>,
        disconnects: usize,
    }

    struct MockLink {
        inner: AsyncMutex<MockInner>,
    }

    impl MockLink {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                inner: AsyncMutex::new(MockInner {
                    sent: Vec::new(),
                    queued_before_send: Vec::new(),
                    queue: VecDeque::new(),
                    auto: None,
                    recv_hang: false,
                    send_hang: false,
                    send_error: None,
                    disconnects: 0,
                }),
            })
        }
        async fn set_auto(&self, f: impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static) {
            self.inner.lock().await.auto = Some(Box::new(f));
        }
        async fn push(&self, frame: Vec<u8>) {
            self.inner.lock().await.queue.push_back(Ok(frame));
        }
        async fn set_recv_hang(&self, v: bool) {
            self.inner.lock().await.recv_hang = v;
        }
        async fn set_send_hang(&self, v: bool) {
            self.inner.lock().await.send_hang = v;
        }
        async fn set_send_error(&self, e: Option<CoreError>) {
            self.inner.lock().await.send_error = e;
        }
        async fn sent(&self) -> Vec<Vec<u8>> {
            self.inner.lock().await.sent.clone()
        }
        async fn disconnects(&self) -> usize {
            self.inner.lock().await.disconnects
        }
    }

    #[async_trait]
    impl Link for MockLink {
        async fn send(&self, data: Vec<u8>) -> Result<(), CoreError> {
            let mut g = self.inner.lock().await;
            if g.send_hang {
                drop(g);
                return std::future::pending::<Result<(), CoreError>>().await;
            }
            if let Some(e) = g.send_error.clone() {
                return Err(e);
            }
            let queued = g.queue.len();
            g.queued_before_send.push(queued);
            g.sent.push(data.clone());
            if let Some(auto) = g.auto.as_mut() {
                let frames = auto(&data);
                for f in frames {
                    g.queue.push_back(Ok(f));
                }
            }
            Ok(())
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> {
            loop {
                let hang = {
                    let mut g = self.inner.lock().await;
                    if let Some(f) = g.queue.pop_front() {
                        return f;
                    }
                    g.recv_hang
                };
                if hang {
                    return std::future::pending::<Result<Vec<u8>, CoreError>>().await;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        async fn disconnect(&self) {
            self.inner.lock().await.disconnects += 1;
        }
    }

    fn reply(frame: &[u8], status: u8, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(3 + data.len());
        out.extend_from_slice(&frame[..2]);
        out.push(status);
        out.extend_from_slice(data);
        out
    }

    fn ok_echo(data: Vec<u8>) -> impl FnMut(&[u8]) -> Vec<Vec<u8>> + Send + 'static {
        move |frame| vec![reply(frame, 0, &data)]
    }

    #[tokio::test]
    async fn negotiated_reads_match_reversed_replies_and_keep_writes_ordered() {
        let link = MockLink::new();
        let mut held = None;
        link.set_auto(move |frame| match frame[2] {
            OP_GET_LIMITS => vec![reply(frame, 0, &[241,0,36,0,2,0])],
            OP_READ_SHORT if held.is_none() => {
                held = Some(reply(frame, 0, &[11]));
                Vec::new()
            }
            OP_READ_SHORT => vec![
                vec![1, 2], // malformed
                vec![0x00, 0xf0, 0, 99], // transport ACK sequence
                reply(frame, 0, &[22]),
                reply(frame, 0, &[99]), // duplicate matching an already completed read
                held.take().unwrap(),
            ],
            _ => vec![reply(frame,0,&[])],
        }).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_secs(1), Duration::from_millis(100));
        assert!(!client.can_group_reads(), "default limits are not negotiation");
        client.fetch_limits().await.unwrap();
        assert!(client.can_group_reads());
        let (a,b,c) = tokio::join!(biased; client.read("/a",4), client.read("/b",4), client.write("/c",&[3],WRITE_FLAG_TRUNCATE));
        assert_eq!(a.unwrap(), [11]);
        assert_eq!(b.unwrap(), [22]);
        c.unwrap();
        assert_eq!(link.sent().await.iter().map(|f| f[2]).collect::<Vec<_>>(),[OP_GET_LIMITS,OP_READ_SHORT,OP_READ_SHORT,OP_WRITE_SHORT]);
        // The queued write starts only after the pending replies are consumed, not
        // just after all the read frames were sent.
        assert_eq!(link.inner.lock().await.queued_before_send[3], 0);
    }

    #[tokio::test]
    async fn missing_read_reply_disables_grouping_and_does_not_replay() {
        let link = MockLink::new();
        link.set_auto(|f| match f[2] {
            OP_GET_LIMITS => vec![reply(f,0,&[241,0,36,0,4,0])],
            OP_READ_SHORT if f[0] == 2 => Vec::new(),
            _ => vec![reply(f,0,&[f[0]])],
        }).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_secs(1), Duration::from_millis(80));
        client.fetch_limits().await.unwrap();
        assert!(client.can_group_reads());
        let (a,b) = tokio::join!(biased; client.read("/a",4), client.read("/b",4));
        assert!(matches!(a,Err(CoreError::Timeout)));
        assert_eq!(b.unwrap(),[3]);
        assert!(!client.can_group_reads(), "caller can avoid queuing more pairs after serial fallback");
        assert_eq!(client.read("/c",4).await.unwrap(),[4]);
        assert_eq!(link.sent().await.len(),4);
    }

    #[tokio::test]
    async fn incomplete_or_single_command_limits_never_admit_grouping() {
        for limits in [vec![], vec![241, 0, 36, 0, 1, 0]] {
            let link = MockLink::new();
            link.set_auto(move |f| if f[2] == OP_GET_LIMITS {
                vec![reply(f, 0, &limits)]
            } else {
                vec![reply(f, 0, &[f[0]])]
            }).await;
            let client = LoraxClient::spawn_timed(link.clone(), Duration::from_secs(1), Duration::from_millis(80));
            client.fetch_limits().await.unwrap();
            assert!(!client.can_group_reads());
            let (a,b) = tokio::join!(biased; client.read("/a",4), client.read("/b",4));
            assert_eq!(a.unwrap(), [2]);
            assert_eq!(b.unwrap(), [3]);
            assert_eq!(link.inner.lock().await.queued_before_send, [0, 0, 0]);
            client.shutdown().await;
        }
    }

    #[tokio::test]
    async fn queued_write_does_not_disable_read_batching_on_single_read_timeout() {
        let link = MockLink::new();
        let mut held = None;
        link.set_auto(move |f| match (f[2], f[0]) {
            (OP_GET_LIMITS, _) => vec![reply(f, 0, &[241, 0, 36, 0, 4, 0])],
            (OP_READ_SHORT, 2) => Vec::new(),
            (OP_READ_SHORT, 4) => {
                held = Some(reply(f, 0, &[4]));
                Vec::new()
            }
            (OP_READ_SHORT, 5) => vec![reply(f, 0, &[5]), held.take().unwrap()],
            _ => vec![reply(f, 0, &[])],
        }).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_secs(1), Duration::from_millis(80));
        client.fetch_limits().await.unwrap();
        let (a, write_result) = tokio::join!(biased; client.read("/a", 4), client.write("/b", &[1], WRITE_FLAG_TRUNCATE));
        assert!(matches!(a, Err(CoreError::Timeout)));
        write_result.unwrap();
        let (c, d) = tokio::join!(biased; client.read("/c", 4), client.read("/d", 4));
        assert_eq!(c.unwrap(), [4]);
        assert_eq!(d.unwrap(), [5]);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn batch_skips_canceled_unsent_read_and_drains_already_sent_read() {
        let link = MockLink::new();
        link.set_auto(|f| vec![reply(f, 0, &[f[0]])]).await;
        let (first_tx, first_rx) = oneshot::channel();
        let (second_tx, second_rx) = oneshot::channel();
        let (third_tx, third_rx) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        let req = |reply| Request { opcode: OP_READ_SHORT, payload: vec![], reply, deadline };
        let mut group = vec![(1, req(first_tx)), (2, req(second_tx)), (3, req(third_tx))];
        link.send(build_command(1, OP_READ_SHORT, &[])).await.unwrap();
        drop(first_rx);
        drop(second_rx);
        complete_reads(link.as_ref(), &mut group, Duration::from_secs(1), deadline, &AtomicBool::new(false)).await.unwrap();
        assert!(group.is_empty());
        assert_eq!(third_rx.await.unwrap().unwrap(), [3]);
        assert_eq!(link.sent().await.iter().map(|f| f[0]).collect::<Vec<_>>(), [1, 3]);
    }

    #[tokio::test]
    async fn batch_extra_send_has_its_own_timeout() {
        let link = MockLink::new();
        link.set_send_hang(true).await;
        let (first_tx, _first_rx) = oneshot::channel();
        let (second_tx, _second_rx) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        let req = |reply| Request { opcode: OP_READ_SHORT, payload: vec![], reply, deadline };
        let mut group = vec![(1, req(first_tx)), (2, req(second_tx))];
        let dead = AtomicBool::new(false);
        let result = tokio::time::timeout(Duration::from_millis(500),
            complete_reads(link.as_ref(), &mut group, Duration::from_millis(15), deadline, &dead)).await.unwrap();
        assert!(matches!(result, Err(BatchFailure::Send(CoreError::Timeout))));
        assert_eq!(group.len(), 2);
    }

    #[tokio::test]
    async fn batch_extra_send_respects_shorter_absolute_request_deadline() {
        let link = MockLink::new();
        link.set_send_hang(true).await;
        let (first_tx, _first_rx) = oneshot::channel();
        let (second_tx, _second_rx) = oneshot::channel();
        let now = tokio::time::Instant::now();
        let deadline = now + Duration::from_secs(2);
        let mut group = vec![
            (1, Request { opcode: OP_READ_SHORT, payload: vec![], reply: first_tx, deadline }),
            (2, Request { opcode: OP_READ_SHORT, payload: vec![], reply: second_tx, deadline: now + Duration::from_millis(100) }),
        ];
        // The long batch/phase budget cannot extend the second caller's short one.
        let result = tokio::time::timeout(Duration::from_millis(500), complete_reads(
            link.as_ref(), &mut group, Duration::from_secs(2), deadline, &AtomicBool::new(false),
        )).await.unwrap();
        assert!(matches!(result, Err(BatchFailure::Send(CoreError::Timeout))));
        assert!(link.sent().await.is_empty());
    }

    #[tokio::test]
    async fn batch_reply_timeout_does_not_use_send_failure_threshold() {
        let link = MockLink::new();
        link.set_auto(|f| match f[2] {
            OP_GET_LIMITS => vec![reply(f, 0, &[241, 0, 36, 0, 4, 0])],
            _ => Vec::new(),
        }).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_millis(20), Duration::from_millis(25));
        client.fetch_limits().await.unwrap();
        for _ in 0..2 {
            assert!(matches!(client.read("/a", 4).await, Err(CoreError::Timeout)));
        }
        let (a, b) = tokio::join!(biased; client.read("/a", 4), client.read("/b", 4));
        assert!(matches!(a, Err(CoreError::Timeout)));
        assert!(matches!(b, Err(CoreError::Timeout)));
        assert!(!client.is_dead(), "three reply timeouts are not three send failures");
        for _ in 0..2 {
            assert!(matches!(client.read("/a", 4).await, Err(CoreError::Timeout)));
        }
        assert!(client.is_dead());
        assert_eq!(link.sent().await.len(), 7, "no request replay");
        client.shutdown().await;
    }

    #[tokio::test]
    async fn batch_original_deadline_is_classified_in_extra_send_phase() {
        let link = MockLink::new();
        link.set_send_hang(true).await;
        let (first_tx, _first_rx) = oneshot::channel();
        let (second_tx, _second_rx) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        let req = |reply| Request { opcode: OP_READ_SHORT, payload: vec![], reply, deadline };
        let mut group = vec![(1, req(first_tx)), (2, req(second_tx))];
        let dead = AtomicBool::new(false);
        let batch_deadline = tokio::time::Instant::now() + Duration::from_millis(15);
        let result = tokio::time::timeout(Duration::from_millis(500),
            complete_reads(link.as_ref(), &mut group, Duration::from_secs(1), batch_deadline, &dead)).await.unwrap();
        assert!(matches!(result, Err(BatchFailure::Send(CoreError::Timeout))));
        assert_eq!(group.len(), 2);
    }

    #[tokio::test]
    async fn disconnected_send_marks_client_dead_immediately() {
        let link = MockLink::new();
        link.set_send_error(Some(CoreError::NotConnected)).await;
        let client = LoraxClient::spawn(link.clone());
        assert!(matches!(client.read("/a", 4).await, Err(CoreError::NotConnected)));
        assert!(client.is_dead());
        client.shutdown().await;
    }

    #[tokio::test]
    async fn enqueue_deadline_bounds_request_even_when_channel_is_full() {
        let link = MockLink::new();
        let (tx, rx) = mpsc::channel(1);
        let (reply, _answer) = oneshot::channel();
        tx.send(Request { opcode: OP_READ_SHORT, payload: vec![], reply,
            deadline: tokio::time::Instant::now() + Duration::from_secs(1) }).await.ok().unwrap();
        let client = LoraxClient {
            tx, limits: Arc::new(RwLock::new(Limits::default())),
            dead: Arc::new(AtomicBool::new(false)), grouping: Arc::new(AtomicBool::new(false)), link,
            worker: Mutex::new(None), request_timeout: Duration::from_millis(20),
        };
        let result = tokio::time::timeout(Duration::from_millis(500), client.write("/b", &[1], WRITE_FLAG_TRUNCATE))
            .await.unwrap();
        assert!(matches!(result, Err(CoreError::Timeout)));
        assert_eq!(rx.len(), 1, "expired admission cannot enqueue a delayed write");
    }

    #[tokio::test]
    async fn worker_never_sends_expired_pending_write_before_caller_poll() {
        let link = MockLink::new();
        link.set_auto(ok_echo(vec![7])).await;
        let client = LoraxClient::spawn(link.clone());
        let (reply, answer) = oneshot::channel();
        client.tx.send(Request { opcode: OP_WRITE_SHORT, payload: vec![1], reply,
            deadline: tokio::time::Instant::now() }).await.ok().unwrap();
        assert!(matches!(answer.await.unwrap(), Err(CoreError::Timeout)));
        assert_eq!(client.read("/a", 4).await.unwrap(), [7]);
        assert_eq!(link.sent().await.iter().map(|f| f[2]).collect::<Vec<_>>(), [OP_READ_SHORT]);
        client.shutdown().await;
    }

    struct DelayedWriteLink {
        inner: Arc<MockLink>,
        entered: AtomicBool,
    }

    #[async_trait]
    impl Link for DelayedWriteLink {
        async fn send(&self, frame: Vec<u8>) -> Result<(), CoreError> {
            if frame.get(2) == Some(&OP_WRITE_SHORT) {
                // Simulate transport readiness taking longer than this request.
                self.entered.store(true, Ordering::Release);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            self.inner.send(frame).await
        }
        async fn recv(&self) -> Result<Vec<u8>, CoreError> { self.inner.recv().await }
        async fn disconnect(&self) { self.inner.disconnect().await }
    }

    #[tokio::test]
    async fn serial_write_waiting_for_transport_readiness_is_not_sent_after_deadline() {
        let link = MockLink::new();
        link.set_auto(ok_echo(vec![7])).await;
        let delayed = Arc::new(DelayedWriteLink { inner: link.clone(), entered: AtomicBool::new(false) });
        let client = LoraxClient::spawn_timed(delayed.clone(),
            Duration::from_secs(2), Duration::from_secs(2));
        let (reply, answer) = oneshot::channel();
        client.tx.send(Request { opcode: OP_WRITE_SHORT, payload: vec![1], reply,
            deadline: tokio::time::Instant::now() + Duration::from_millis(100) }).await.ok().unwrap();
        // Receive the actor's result directly, rather than masking an
        // overlong actor-side wait with request()'s caller timeout.
        let actual = tokio::time::timeout(Duration::from_millis(500), answer).await.unwrap().unwrap();
        assert!(matches!(actual, Err(CoreError::Timeout)));
        assert!(delayed.entered.load(Ordering::Acquire), "write entered transport readiness rather than expiring in the queue");
        assert_eq!(client.read("/a", 4).await.unwrap(), [7]);
        assert_eq!(link.sent().await.iter().map(|f| f[2]).collect::<Vec<_>>(), [OP_READ_SHORT]);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn serial_write_reply_wait_does_not_extend_absolute_deadline_or_replay() {
        let link = MockLink::new();
        link.set_auto(|f| if f[2] == OP_WRITE_SHORT { Vec::new() } else { vec![reply(f, 0, &[7])] }).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_secs(2), Duration::from_secs(2));
        let (reply, answer) = oneshot::channel();
        client.tx.send(Request { opcode: OP_WRITE_SHORT, payload: vec![1], reply,
            deadline: tokio::time::Instant::now() + Duration::from_millis(100) }).await.ok().unwrap();
        let actual = tokio::time::timeout(Duration::from_millis(500), answer).await.unwrap().unwrap();
        assert!(matches!(actual, Err(CoreError::Timeout)));
        // Once submitted, a timed-out write can have executed. A new, explicit
        // read remains reachable but the previous write is never replayed.
        assert_eq!(client.read("/a", 4).await.unwrap(), [7]);
        assert_eq!(link.sent().await.iter().map(|f| f[2]).collect::<Vec<_>>(), [OP_WRITE_SHORT, OP_READ_SHORT]);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn write_and_read_frames_match_reference_layout() {
        let link = MockLink::new();
        link.set_auto(|frame| {
            let opcode = frame[2];
            if opcode == OP_WRITE_SHORT {
                vec![reply(frame, 0, &[])]
            } else {
                vec![reply(frame, 0, &[0x2a])]
            }
        }).await;
        let client = LoraxClient::spawn(link.clone());
        client.write("/p/app/mc", &[7], WRITE_FLAG_TRUNCATE).await.unwrap();
        assert_eq!(client.read("/x", 10).await.unwrap(), vec![0x2a]);
        let sent = link.sent().await;
        assert_eq!(sent[0], vec![1, 0, OP_WRITE_SHORT, 0, 0, 4, b'/', b'p', b'/', b'a', b'p', b'p', b'/', b'm', b'c', 0, 7]);
        assert_eq!(sent[1][..3], [2, 0, OP_READ_SHORT]);
        assert_eq!(&sent[1][3..], &[0, 0, 10, 0, b'/', b'x']);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn unlock_sends_reference_token() {
        let link = MockLink::new();
        let seed = [0x11u8; 16];
        link.set_auto(move |frame| match frame[2] {
            OP_GET_ACCESS_SEED => vec![reply(frame, 0, &seed)],
            _ => vec![reply(frame, 0, &[])],
        }).await;
        let client = LoraxClient::spawn(link.clone());
        client.unlock().await.unwrap();
        let sent = link.sent().await;
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0][2], OP_GET_ACCESS_SEED);
        assert_eq!(sent[1][2], OP_UNLOCK_ACCESS);
        assert_eq!(&sent[1][3..], &auth_token(&seed).unwrap());
        client.shutdown().await;
    }

    #[tokio::test]
    async fn stale_replies_and_junk_are_ignored_until_matching_seq() {
        let link = MockLink::new();
        link.push(vec![0x77, 0x77, 0, 9]).await;
        link.push(vec![1, 2]).await;
        link.set_auto(|frame| vec![reply(frame, 0, &[0x55])]).await;
        let client = LoraxClient::spawn(link.clone());
        assert_eq!(client.request(OP_READ_SHORT, vec![]).await.unwrap(), vec![0x55]);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn nonzero_status_maps_to_lorax_error() {
        let link = MockLink::new();
        link.set_auto(|frame| vec![reply(frame, 0x06, &[])]).await;
        let client = LoraxClient::spawn(link.clone());
        assert!(matches!(client.write("/p/app/mc", &[7], WRITE_FLAG_TRUNCATE).await, Err(CoreError::Lorax(0x06))));
        client.shutdown().await;
    }

    #[tokio::test]
    async fn timeout_is_bounded_and_next_request_recovers() {
        let link = MockLink::new();
        link.set_recv_hang(true).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_millis(20), Duration::from_millis(25));
        let start = tokio::time::Instant::now();
        assert!(matches!(client.request(OP_READ_SHORT, vec![]).await, Err(CoreError::Timeout)));
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(!client.is_dead());
        link.set_recv_hang(false).await;
        link.set_auto(ok_echo(vec![7])).await;
        assert_eq!(client.request(OP_READ_SHORT, vec![]).await.unwrap(), vec![7]);
        let sent = link.sent().await;
        assert_eq!(u16::from_le_bytes([sent[0][0], sent[0][1]]), 1);
        assert_eq!(u16::from_le_bytes([sent[1][0], sent[1][1]]), 2);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn late_reply_for_timed_out_seq_is_dropped() {
        let link = MockLink::new();
        link.set_recv_hang(true).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_millis(20), Duration::from_millis(20));
        assert!(client.request(OP_READ_SHORT, vec![]).await.is_err());
        link.set_recv_hang(false).await;
        link.push(vec![1, 0, 0, 0xEE]).await;
        link.set_auto(|frame| vec![reply(frame, 0, &[0xAB])]).await;
        assert_eq!(client.request(OP_READ_SHORT, vec![]).await.unwrap(), vec![0xAB]);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn five_reply_timeouts_mark_dead() {
        let link = MockLink::new();
        link.set_recv_hang(true).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_millis(20), Duration::from_millis(10));
        for _ in 0..5 {
            assert!(matches!(client.request(OP_READ_SHORT, vec![]).await, Err(CoreError::Timeout)));
        }
        assert!(client.is_dead());
        assert!(matches!(client.request(OP_READ_SHORT, vec![]).await, Err(CoreError::NotConnected)));
        assert_eq!(link.sent().await.len(), 5);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn matching_rejections_reset_isolated_timeout_streak_without_hiding_status() {
        let link = MockLink::new();
        link.set_recv_hang(true).await;
        let mut requests = 0u32;
        link.set_auto(move |frame| {
            requests += 1;
            if requests > REPLY_FAILURES_BEFORE_DEAD * 2 {
                vec![reply(frame, 0, &[7])]
            } else if requests % 2 == 0 {
                vec![reply(frame, 0x06, &[])]
            } else {
                Vec::new()
            }
        }).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_millis(100), Duration::from_millis(25));
        for _ in 0..REPLY_FAILURES_BEFORE_DEAD {
            assert!(matches!(client.read("/sample", 4).await, Err(CoreError::Timeout)));
            assert!(!client.is_dead());
            assert!(matches!(client.read("/optional", 4).await, Err(CoreError::Lorax(0x06))));
            assert!(!client.is_dead());
        }
        assert_eq!(client.read("/sample", 4).await.unwrap(), [7]);
        assert_eq!(link.sent().await.len(), (REPLY_FAILURES_BEFORE_DEAD * 2 + 1) as usize);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn wrong_sequence_rejections_do_not_prevent_transport_retirement() {
        let link = MockLink::new();
        link.set_recv_hang(true).await;
        link.set_auto(|frame| {
            let mut stale = reply(frame, 0x06, &[]);
            stale[0] ^= 0x80;
            vec![stale, vec![0x01, 0x00]] // mismatched valid reply and malformed frame
        }).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_millis(100), Duration::from_millis(25));
        for _ in 0..REPLY_FAILURES_BEFORE_DEAD {
            assert!(matches!(client.read("/sample", 4).await, Err(CoreError::Timeout)));
        }
        assert!(client.is_dead());
        assert!(matches!(client.read("/sample", 4).await, Err(CoreError::NotConnected)));
        assert_eq!(link.sent().await.len(), REPLY_FAILURES_BEFORE_DEAD as usize);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn three_send_failures_mark_dead() {
        let link = MockLink::new();
        link.set_send_error(Some(CoreError::Ble("write failed".into()))).await;
        let client = LoraxClient::spawn(link.clone());
        for _ in 0..3 {
            assert!(matches!(client.request(OP_READ_SHORT, vec![]).await, Err(CoreError::Ble(_))));
        }
        assert!(client.is_dead());
        assert!(matches!(client.request(OP_READ_SHORT, vec![]).await, Err(CoreError::NotConnected)));
        assert!(link.sent().await.is_empty());
        client.shutdown().await;
    }

    #[tokio::test]
    async fn shutdown_aborts_inflight_request_and_never_sends_late_close() {
        let link = MockLink::new();
        link.set_recv_hang(true).await;
        let client = LoraxClient::spawn(link.clone());
        let c = client.clone();
        let task = tokio::spawn(async move { c.request(OP_READ_SHORT, vec![]).await });
        while link.sent().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let start = tokio::time::Instant::now();
        client.shutdown().await;
        assert!(start.elapsed() < Duration::from_millis(500));
        assert!(matches!(task.await.unwrap(), Err(CoreError::NotConnected)));
        assert_eq!(link.disconnects().await, 1);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(link.disconnects().await, 1);
        assert_eq!(link.sent().await.len(), 1);
    }

    #[tokio::test]
    async fn dropping_client_aborts_worker_without_disconnecting() {
        let link = MockLink::new();
        link.set_recv_hang(true).await;
        let client = LoraxClient::spawn(link.clone());
        let c = client.clone();
        let task = tokio::spawn(async move { c.request(OP_READ_SHORT, vec![]).await });
        while link.sent().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // Drop the last client handle only after the task completes would keep c alive;
        // aborting the request task releases its Arc so the client Drop runs.
        task.abort();
        let _ = task.await;
        drop(client);
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(link.disconnects().await, 0);
    }

    #[tokio::test]
    async fn small_limits_cap_read_length_without_64_floor() {
        let link = MockLink::new();
        link.set_auto(|frame| match frame[2] {
            OP_GET_LIMITS => vec![reply(frame, 0, &[32, 0, 36, 0, 8, 0])],
            _ => vec![reply(frame, 0, &[])],
        }).await;
        let client = LoraxClient::spawn(link.clone());
        assert_eq!(client.fetch_limits().await.unwrap().max_payload, 32);
        client.read("/p/x", 64).await.unwrap();
        let sent = link.sent().await;
        let read_frame = &sent[1];
        assert_eq!(&read_frame[3..7], &[0, 0, 20, 0]);
        assert!(read_frame.len() <= 32);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn long_write_uses_file_handles_with_bounded_chunks() {
        let link = MockLink::new();
        let writes = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let writes_bg = writes.clone();
        link.set_auto(move |frame| match frame[2] {
            OP_GET_LIMITS => vec![reply(frame, 0, &[32, 0, 36, 0, 8, 0])],
            OP_FILE_OPEN => vec![reply(frame, 0, &[1, 0])],
            OP_FILE_WRITE => {
                writes_bg.lock().unwrap().push(frame[3..].to_vec());
                vec![reply(frame, 0, &[])]
            }
            OP_FILE_CLOSE => vec![reply(frame, 0, &[])],
            _ => vec![reply(frame, 0, &[])],
        }).await;
        let client = LoraxClient::spawn(link.clone());
        client.fetch_limits().await.unwrap();
        let data: Vec<u8> = (0..60u8).collect();
        client.write("/u/app/hc/0/name", &data, WRITE_FLAG_TRUNCATE).await.unwrap();
        let sent = link.sent().await;
        assert!(sent.iter().all(|f| f.len() <= 32));
        let opcodes: Vec<u8> = sent[1..].iter().map(|f| f[2]).collect();
        assert_eq!(opcodes, vec![OP_FILE_OPEN, OP_FILE_WRITE, OP_FILE_WRITE, OP_FILE_WRITE, OP_FILE_CLOSE]);
        assert_eq!(&sent[1][3..], b"/u/app/hc/0/name");
        let chunks = writes.lock().unwrap();
        let mut assembled = Vec::new();
        for (i, w) in chunks.iter().enumerate() {
            assert_eq!(&w[..2], &[1, 0]);
            assert_eq!(u16::from_le_bytes([w[2], w[3]]) as usize, i * 25);
            assembled.extend_from_slice(&w[4..]);
        }
        assert_eq!(assembled, data);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn write_boundary_stays_single_frame_until_cap() {
        let link = MockLink::new();
        link.set_auto(|frame| match frame[2] {
            OP_GET_LIMITS => vec![reply(frame, 0, &[32, 0, 36, 0, 8, 0])],
            _ => vec![reply(frame, 0, &[])],
        }).await;
        let client = LoraxClient::spawn(link.clone());
        client.fetch_limits().await.unwrap();
        client.write("/p/app/mc", &[7u8; 16], WRITE_FLAG_TRUNCATE).await.unwrap();
        let sent = link.sent().await;
        assert_eq!(sent[1][2], OP_WRITE_SHORT);
        assert_eq!(sent[1].len(), 32);
        client.shutdown().await;
    }

    #[tokio::test]
    async fn read_complete_chunks_offsets_and_verifies_stat() {
        let link = MockLink::new();
        let content: Vec<u8> = (0..50u8).map(|v| v.wrapping_mul(3)).collect();
        let content_bg = content.clone();
        link.set_auto(move |frame| match frame[2] {
            OP_GET_LIMITS => vec![reply(frame, 0, &[32, 0, 36, 0, 8, 0])],
            OP_STAT_SHORT => vec![reply(frame, 0, &(content_bg.len() as u32).to_le_bytes())],
            OP_READ_SHORT => {
                let off = u16::from_le_bytes([frame[3], frame[4]]) as usize;
                let len = u16::from_le_bytes([frame[5], frame[6]]) as usize;
                let end = (off + len).min(content_bg.len());
                vec![reply(frame, 0, &content_bg[off..end])]
            }
            _ => vec![reply(frame, 1, &[])],
        }).await;
        let client = LoraxClient::spawn(link.clone());
        client.fetch_limits().await.unwrap();
        let got = client.read_complete("/p/long", 128).await.unwrap();
        assert_eq!(got, content);
        let sent = link.sent().await;
        let reads: Vec<&Vec<u8>> = sent.iter().filter(|f| f[2] == OP_READ_SHORT).collect();
        assert_eq!(reads.len(), 3);
        assert_eq!(&reads[0][3..7], &[0, 0, 20, 0]);
        assert_eq!(&reads[1][3..7], &[20, 0, 20, 0]);
        assert_eq!(&reads[2][3..7], &[40, 0, 10, 0]);
        assert!(sent.iter().all(|f| f.len() <= 32));
        client.shutdown().await;
    }

    #[tokio::test]
    async fn read_complete_rejects_changed_or_invalid_stat() {
        let link = MockLink::new();
        let stats = Arc::new(AtomicUsize::new(0));
        let stats_bg = stats.clone();
        link.set_auto(move |frame| match frame[2] {
            OP_GET_LIMITS => vec![reply(frame, 0, &[32, 0, 36, 0, 8, 0])],
            OP_STAT_SHORT => {
                let n = stats_bg.fetch_add(1, Ordering::Relaxed);
                let len = if n == 0 { 10u32 } else { 8u32 };
                vec![reply(frame, 0, &len.to_le_bytes())]
            }
            OP_READ_SHORT => {
                let len = u16::from_le_bytes([frame[5], frame[6]]) as usize;
                vec![reply(frame, 0, &vec![0u8; len])]
            }
            _ => vec![reply(frame, 1, &[])],
        }).await;
        let client = LoraxClient::spawn(link.clone());
        client.fetch_limits().await.unwrap();
        let err = client.read_complete("/p/x", 128).await.unwrap_err();
        assert!(matches!(err, CoreError::Protocol(_)));
        client.shutdown().await;
    }

    #[tokio::test]
    async fn read_complete_rejects_zero_stat() {
        let link = MockLink::new();
        link.set_auto(move |frame| match frame[2] {
            OP_GET_LIMITS => vec![reply(frame, 0, &[32, 0, 36, 0, 8, 0])],
            OP_STAT_SHORT => vec![reply(frame, 0, &0u32.to_le_bytes())],
            _ => vec![reply(frame, 1, &[])],
        }).await;
        let client = LoraxClient::spawn(link.clone());
        client.fetch_limits().await.unwrap();
        assert!(matches!(client.read_complete("/p/x", 128).await, Err(CoreError::Unsupported(_))));
        client.shutdown().await;
    }

    #[tokio::test]
    async fn hanging_send_times_out() {
        let link = MockLink::new();
        link.set_send_hang(true).await;
        let client = LoraxClient::spawn_timed(link.clone(), Duration::from_millis(20), Duration::from_millis(20));
        let start = tokio::time::Instant::now();
        assert!(matches!(client.request(OP_READ_SHORT, vec![]).await, Err(CoreError::Timeout)));
        assert!(start.elapsed() < Duration::from_secs(1));
        client.shutdown().await;
    }
}
