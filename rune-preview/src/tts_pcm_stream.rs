//! Bounded playback of already-validated Pocket PCM, not a TTS engine.
//! One reply owns one output handle on a private worker. No microphone,
//! system speech, fallback voice, output file, or cross-generation queue.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const BLOCK: usize = 4096; // 85.3ms at 24k mono PCM16LE
const MAX_CHUNK: usize = 8192; // resident protocol bound
const PIPE_BLOCKS: usize = 2;
const DEVICE_BLOCKS: usize = 2;
const POLL: Duration = Duration::from_millis(5);
const STALL: Duration = Duration::from_secs(3);
const CANCELLED: &str = "Local voice playback cancelled.";

type Cancel = Arc<dyn Fn() -> bool + Send + Sync>;
enum Item {
    Pcm(Vec<u8>),
    End,
}

/// The device owns at most DEVICE_BLOCKS stable buffers. A completion poll
/// returns how many remain outstanding, reclaiming completed buffers.
trait Sink {
    fn pending(&mut self) -> Result<usize, String>;
    fn write(&mut self, bytes: Vec<u8>, cancelled: &dyn Fn() -> bool) -> Result<(), String>;
}
/// Sink Drop must reset/discard all pending device buffers.
fn playback<S: Sink>(
    rx: Receiver<Item>,
    create: impl FnOnce() -> Result<S, String>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let mut create = Some(create);
    let mut sink: Option<S> = None;
    loop {
        if cancelled() {
            return Err(CANCELLED.into());
        }
        if let Some(active) = sink.as_mut() {
            let begin = Instant::now();
            while active.pending()? >= DEVICE_BLOCKS {
                if cancelled() {
                    return Err(CANCELLED.into());
                }
                if begin.elapsed() >= STALL {
                    return Err("Local audio output stalled.".into());
                }
                thread::sleep(POLL);
            }
        }
        match rx.recv_timeout(POLL) {
            Ok(Item::Pcm(bytes)) => {
                if cancelled() {
                    return Err(CANCELLED.into());
                }
                if sink.is_none() {
                    sink = Some(create.take().expect("created once")()?);
                }
                if cancelled() {
                    return Err(CANCELLED.into());
                }
                sink.as_mut()
                    .expect("opened above")
                    .write(bytes, cancelled)?;
            }
            Ok(Item::End) => {
                let Some(active) = sink.as_mut() else {
                    return Err("Local voice produced no PCM.".into());
                };
                let begin = Instant::now();
                while active.pending()? != 0 {
                    if cancelled() {
                        return Err(CANCELLED.into());
                    }
                    if begin.elapsed() >= STALL {
                        return Err("Local audio output did not drain.".into());
                    }
                    thread::sleep(POLL);
                }
                if cancelled() {
                    return Err(CANCELLED.into());
                }
                return Ok(());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(CANCELLED.into()),
        }
    }
}

pub struct PcmStream {
    tx: SyncSender<Item>,
    pending: Vec<u8>,
    active: Arc<AtomicBool>,
    cancel: Cancel,
    worker: Option<JoinHandle<Result<(), String>>>,
}

impl PcmStream {
    #[cfg(windows)]
    pub fn open(cancel: impl Fn() -> bool + Send + Sync + 'static) -> Result<Self, String> {
        Self::with_sink(cancel, native::WaveOut::open)
    }

    /// The concrete device sink never crosses a thread boundary; only its
    /// factory does. A separate bounded playback worker checks cancellation
    /// even while synthesis is blocked waiting for its next PCM frame.
    fn with_sink<S: Sink + 'static>(
        cancel: impl Fn() -> bool + Send + Sync + 'static,
        create: impl FnOnce() -> Result<S, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel(PIPE_BLOCKS);
        let active = Arc::new(AtomicBool::new(true));
        let cancel: Cancel = Arc::new(cancel);
        let (a, c) = (active.clone(), cancel.clone());
        let worker = thread::Builder::new()
            .name("dewpoint-pcm-playback".into())
            .spawn(move || playback(rx, create, &|| !a.load(Ordering::Acquire) || c()))
            .map_err(|_| "Cannot start local audio playback worker.")?;
        Ok(Self {
            tx,
            pending: Vec::with_capacity(BLOCK),
            active,
            cancel,
            worker: Some(worker),
        })
    }

    fn send(&self, mut item: Item) -> Result<(), String> {
        let begin = Instant::now();
        loop {
            if (self.cancel)() || !self.active.load(Ordering::Acquire) {
                return Err(CANCELLED.into());
            }
            match self.tx.try_send(item) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Full(retry)) => item = retry,
                Err(TrySendError::Disconnected(_)) => {
                    return Err("Local voice playback worker stopped.".into());
                }
            }
            if begin.elapsed() >= STALL {
                return Err("Local voice playback queue stalled.".into());
            }
            thread::sleep(POLL);
        }
    }

    pub fn push(&mut self, mut bytes: &[u8]) -> Result<(), String> {
        if (self.cancel)() || !self.active.load(Ordering::Acquire) {
            self.active.store(false, Ordering::Release);
            self.pending.clear();
            return Err(CANCELLED.into());
        }
        // Invalid input aborts the entire reply, not just this block.
        if bytes.is_empty() || bytes.len() > MAX_CHUNK || bytes.len() % 2 != 0 {
            self.active.store(false, Ordering::Release);
            self.pending.clear();
            return Err("Invalid local voice PCM chunk.".into());
        }
        while !bytes.is_empty() {
            let n = bytes.len().min(BLOCK - self.pending.len());
            self.pending.extend_from_slice(&bytes[..n]);
            bytes = &bytes[n..];
            if self.pending.len() == BLOCK {
                let full = std::mem::replace(&mut self.pending, Vec::with_capacity(BLOCK));
                if let Err(error) = self.send(Item::Pcm(full)) {
                    self.active.store(false, Ordering::Release);
                    self.pending.clear();
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Only a fully validated synthesis completion should call finish. A
    /// dropped/cancelled/error reply aborts instead of playing residual PCM.
    pub fn finish(mut self) -> Result<(), String> {
        if !self.pending.is_empty() {
            let tail = std::mem::take(&mut self.pending);
            self.send(Item::Pcm(tail))?;
        }
        self.send(Item::End)?;
        self.worker
            .take()
            .expect("owned worker")
            .join()
            .map_err(|_| "Local audio playback worker failed.")?
    }
}
impl Drop for PcmStream {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        self.pending.clear();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join(); // no new reply enters while old sink is alive
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::{cell::UnsafeCell, ffi::c_void, mem::size_of, ptr::null_mut};
    // Windows SDK WAVEFORMATEX is packed (18 bytes), WAVEHDR has native pointer
    // alignment. No callback or window; MMSystem updates the prepared header.
    #[repr(C, packed)]
    struct Format {
        tag: u16,
        channels: u16,
        rate: u32,
        bytes_per_second: u32,
        align: u16,
        bits: u16,
        extra: u16,
    }
    #[repr(C)]
    struct Header {
        data: *mut u8,
        length: u32,
        recorded: u32,
        user: usize,
        flags: u32,
        loops: u32,
        next: *mut Header,
        reserved: usize,
    }
    type Handle = *mut c_void;
    #[link(name = "winmm")]
    unsafe extern "system" {
        fn waveOutOpen(
            out: *mut Handle,
            id: u32,
            format: *const Format,
            callback: usize,
            instance: usize,
            flags: u32,
        ) -> u32;
        fn waveOutPrepareHeader(out: Handle, header: *mut Header, size: u32) -> u32;
        fn waveOutWrite(out: Handle, header: *mut Header, size: u32) -> u32;
        fn waveOutUnprepareHeader(out: Handle, header: *mut Header, size: u32) -> u32;
        fn waveOutReset(out: Handle) -> u32;
        fn waveOutClose(out: Handle) -> u32;
    }
    const HEADER_SIZE: u32 = size_of::<Header>() as u32;
    const WAVERR_STILLPLAYING: u32 = 33;
    const WAVE_MAPPER: u32 = u32::MAX;
    // Exceptional driver refusal to stop/release this reply quarantines
    // output until app restart; never start another stream over an old one.
    static OUTPUT_QUARANTINED: AtomicBool = AtomicBool::new(false);
    struct Buffer {
        // Heap allocations stay at stable addresses through prepare/write/reset.
        header: Box<UnsafeCell<Header>>,
        _bytes: Box<[u8]>,
    }
    impl Buffer {
        fn new(bytes: Vec<u8>) -> Self {
            let mut bytes = bytes.into_boxed_slice();
            let header = Box::new(UnsafeCell::new(Header {
                data: bytes.as_mut_ptr(),
                length: bytes.len() as u32,
                recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: null_mut(),
                reserved: 0,
            }));
            Self {
                header,
                _bytes: bytes,
            }
        }
        fn ptr(&self) -> *mut Header {
            self.header.get()
        }
    }
    pub(super) struct WaveOut {
        handle: Handle,
        buffers: Vec<Buffer>,
    }
    impl WaveOut {
        pub(super) fn open() -> Result<Self, String> {
            if OUTPUT_QUARANTINED.load(Ordering::Acquire) {
                return Err("Local audio output could not be released earlier; restart Dewpoint before speaking again.".into());
            }
            let mut handle = null_mut();
            let format = Format {
                tag: 1,
                channels: 1,
                rate: 24_000,
                bytes_per_second: 48_000,
                align: 2,
                bits: 16,
                extra: 0,
            };
            // SAFETY: valid output pointer and packed PCM format live through
            // the documented call; WAVE_MAPPER chooses the default audio endpoint,
            // CALLBACK_NULL installs no process callback.
            let result = unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &format, 0, 0, 0) };
            if result != 0 || handle.is_null() {
                return Err(format!(
                    "Cannot open local PCM output (Windows audio error {result})."
                ));
            }
            Ok(Self {
                handle,
                buffers: Vec::with_capacity(DEVICE_BLOCKS),
            })
        }
    }
    impl Sink for WaveOut {
        fn pending(&mut self) -> Result<usize, String> {
            let mut i = 0;
            while i < self.buffers.len() {
                // SAFETY: caller-owned prepared header remains at stable address.
                // The API returns STILLPLAYING if it is not yet safe to release.
                // Poll the API, not concurrently mutated Rust header fields.
                let result = unsafe {
                    waveOutUnprepareHeader(self.handle, self.buffers[i].ptr(), HEADER_SIZE)
                };
                match result {
                    0 => {
                        self.buffers.remove(i);
                    }
                    WAVERR_STILLPLAYING => {
                        i += 1;
                    }
                    code => {
                        return Err(format!(
                            "Cannot reclaim local audio buffer (Windows audio error {code})."
                        ));
                    }
                }
            }
            Ok(self.buffers.len())
        }
        fn write(&mut self, bytes: Vec<u8>, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
            if cancelled() {
                return Err(CANCELLED.into());
            }
            if self.buffers.len() >= DEVICE_BLOCKS
                || bytes.is_empty()
                || bytes.len() > BLOCK
                || bytes.len() % 2 != 0
            {
                return Err("Invalid local PCM device buffer.".into());
            }
            let buffer = Buffer::new(bytes);
            // SAFETY: sole owner of handle and stable writable header+PCM. Both
            // remain alive until unprepared, including write failure paths.
            let result = unsafe { waveOutPrepareHeader(self.handle, buffer.ptr(), HEADER_SIZE) };
            if result != 0 {
                return Err(format!(
                    "Cannot prepare local PCM (Windows audio error {result})."
                ));
            }
            self.buffers.push(buffer);
            if cancelled() {
                return Err(CANCELLED.into());
            }
            // SAFETY: prepared buffer in owned list, not mutated/freed while
            // the driver owns it. The device may start playback immediately.
            let result = unsafe {
                waveOutWrite(self.handle, self.buffers.last().unwrap().ptr(), HEADER_SIZE)
            };
            if result != 0 {
                return Err(format!(
                    "Cannot queue local PCM (Windows audio error {result})."
                ));
            }
            Ok(())
        }
    }
    impl Drop for WaveOut {
        fn drop(&mut self) {
            // SAFETY: independent reply-owned handle. Reset stops this device
            // stream and releases queued buffers before unprepare. If the OS
            // refuses release, never free memory a driver may still reference.
            if unsafe { waveOutReset(self.handle) } != 0 {
                OUTPUT_QUARANTINED.store(true, Ordering::Release);
            }
            for buffer in self.buffers.drain(..) {
                let result =
                    unsafe { waveOutUnprepareHeader(self.handle, buffer.ptr(), HEADER_SIZE) };
                if result != 0 {
                    OUTPUT_QUARANTINED.store(true, Ordering::Release);
                    std::mem::forget(buffer);
                }
            }
            if unsafe { waveOutClose(self.handle) } != 0 {
                OUTPUT_QUARANTINED.store(true, Ordering::Release);
            }
        }
    }

    #[test]
    fn abi_matches_windows_pcm_struct_sizes() {
        assert_eq!(size_of::<Format>(), 18);
        assert_eq!(
            size_of::<Header>(),
            if size_of::<usize>() == 8 { 48 } else { 32 }
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct Log {
        written: Vec<Vec<u8>>,
        dropped: bool,
    }
    struct Fake(Arc<Mutex<Log>>);
    impl Sink for Fake {
        fn pending(&mut self) -> Result<usize, String> {
            Ok(0)
        }
        fn write(&mut self, bytes: Vec<u8>, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
            if cancelled() {
                return Err(CANCELLED.into());
            }
            self.0.lock().unwrap().written.push(bytes);
            Ok(())
        }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            self.0.lock().unwrap().dropped = true;
        }
    }
    fn await_condition(mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(2));
            thread::sleep(POLL);
        }
    }
    #[test]
    fn first_full_block_plays_before_synthesis_completes_and_tail_is_exact() {
        let log = Arc::new(Mutex::new(Log::default()));
        let copy = log.clone();
        let mut out = PcmStream::with_sink(|| false, move || Ok(Fake(copy))).unwrap();
        out.push(&vec![1; BLOCK / 2]).unwrap();
        assert!(log.lock().unwrap().written.is_empty());
        out.push(&vec![2; BLOCK / 2]).unwrap();
        await_condition(|| log.lock().unwrap().written.len() == 1);
        out.push(&[3, 4]).unwrap();
        out.finish().unwrap();
        let l = log.lock().unwrap();
        assert_eq!(
            l.written,
            [
                [vec![1; BLOCK / 2], vec![2; BLOCK / 2]].concat(),
                vec![3, 4]
            ]
        );
        assert!(l.dropped);
    }
    #[test]
    fn cancellation_resets_even_when_synthesis_stops_sending() {
        let log = Arc::new(Mutex::new(Log::default()));
        let (cancel, copy) = (Arc::new(AtomicBool::new(false)), log.clone());
        let c = cancel.clone();
        let mut out =
            PcmStream::with_sink(move || c.load(Ordering::Acquire), move || Ok(Fake(copy)))
                .unwrap();
        out.push(&vec![0; BLOCK]).unwrap();
        await_condition(|| log.lock().unwrap().written.len() == 1);
        cancel.store(true, Ordering::Release);
        await_condition(|| log.lock().unwrap().dropped);
        assert!(out.push(&vec![1; BLOCK]).is_err());
        drop(out);
        assert_eq!(log.lock().unwrap().written.len(), 1);
    }
    #[test]
    fn blocked_device_never_accumulates_more_than_two_blocks_and_cancel_unblocks_producer() {
        struct Blocked {
            log: Arc<Mutex<Log>>,
            pending: usize,
        }
        impl Sink for Blocked {
            fn pending(&mut self) -> Result<usize, String> {
                Ok(self.pending)
            }
            fn write(
                &mut self,
                bytes: Vec<u8>,
                cancelled: &dyn Fn() -> bool,
            ) -> Result<(), String> {
                assert!(self.pending < DEVICE_BLOCKS);
                if cancelled() {
                    return Err(CANCELLED.into());
                }
                self.pending += 1;
                self.log.lock().unwrap().written.push(bytes);
                Ok(())
            }
        }
        impl Drop for Blocked {
            fn drop(&mut self) {
                self.log.lock().unwrap().dropped = true;
            }
        }
        let log = Arc::new(Mutex::new(Log::default()));
        let (l, cancel) = (log.clone(), Arc::new(AtomicBool::new(false)));
        let c = cancel.clone();
        let mut out = PcmStream::with_sink(
            move || c.load(Ordering::Acquire),
            move || Ok(Blocked { log: l, pending: 0 }),
        )
        .unwrap();
        let feeder = thread::spawn(move || {
            for _ in 0..(DEVICE_BLOCKS + PIPE_BLOCKS + 1) {
                out.push(&vec![1; BLOCK])?;
            }
            Ok::<(), String>(())
        });
        await_condition(|| log.lock().unwrap().written.len() == DEVICE_BLOCKS);
        assert!(!feeder.is_finished());
        cancel.store(true, Ordering::Release);
        assert!(feeder.join().unwrap().is_err());
        assert!(log.lock().unwrap().dropped);
        assert_eq!(log.lock().unwrap().written.len(), DEVICE_BLOCKS);
    }

    #[test]
    fn no_output_for_malformed_or_unfinished_short_clip() {
        for invalid in [vec![1], vec![], vec![1; MAX_CHUNK + 2]] {
            let log = Arc::new(Mutex::new(Log::default()));
            let copy = log.clone();
            let mut out = PcmStream::with_sink(|| false, move || Ok(Fake(copy))).unwrap();
            out.push(&[1, 2]).unwrap();
            assert!(out.push(&invalid).is_err());
            drop(out);
            assert!(log.lock().unwrap().written.is_empty());
        }
        let log = Arc::new(Mutex::new(Log::default()));
        let copy = log.clone();
        let mut out = PcmStream::with_sink(|| false, move || Ok(Fake(copy))).unwrap();
        out.push(&[1, 2]).unwrap();
        drop(out);
        assert!(log.lock().unwrap().written.is_empty());
    }
}
