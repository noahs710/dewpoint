use dewpoint_ai::{
    catalog::{self, SpeechModel},
    speech, store,
};
use dewpoint_voice::types::{LocalTokenScores, LocalTranscript};
use std::{
    ffi::CString,
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, TryLockError, mpsc},
    time::{Duration, Instant},
};

unsafe extern "C" {
    fn prepare_vulkan_pcm(runtime: *const u16, directory: *const i8, model: *const i8, expected_key: *const i8, reserve: u64, model_tier: i32) -> i32;
    fn confirm_vulkan_prewarm() -> i32;
    fn decode_pcm(
        runtime: *const u16,
        directory: *const i8,
        model: *const i8,
        prompt: *const i8,
        threads: i32,
        beam_width: i32,
        samples: *const f32,
        count: i32,
        out: *mut u8,
        capacity: i32,
        score_mean: *mut f32,
        score_min: *mut f32,
        score_count: *mut i32,
    ) -> i32;
}

fn frame(input: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    if n > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; n];
    input.read_exact(&mut data)?;
    Ok(data)
}
fn send(out: &mut impl Write, data: &[u8]) -> io::Result<()> {
    let len = u32::try_from(data.len()).map_err(|_| io::ErrorKind::InvalidData)?;
    out.write_all(&len.to_le_bytes())?;
    out.write_all(data)?;
    out.flush()
}

/// Stable ABI selector for `native/decode.cpp`. The decoding beam is a distinct
/// quality option: Base and Small both use beam 5 but have different reserves.
const fn vulkan_model_tier(model: SpeechModel) -> i32 {
    match model {
        SpeechModel::TinyFast => 1,
        SpeechModel::BaseBalanced => 2,
        SpeechModel::SmallAccuracy => 3,
    }
}

/// An explicit qualification supplied by the owner-facing acceleration policy.
#[derive(Clone, Debug)]
pub struct VulkanSpeechSelection { model: SpeechModel, key: String, reserve: u64 }
impl VulkanSpeechSelection {
    pub fn new(model: SpeechModel, key: String, reserve: u64) -> Result<Self, &'static str> {
        let minimum = dewpoint_ai::speech_acceleration::minimum_vulkan_reserve(model);
        let lengths = [8, 8, 8, 32, 32];
        let parts: Vec<_> = key.split('-').collect();
        if parts.len() != lengths.len() || parts.iter().zip(lengths).any(|(part, len)| part.len() != len ||
            !part.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) ||
            reserve < minimum { return Err("Unqualified Vulkan speech device or reserve."); }
        Ok(Self { model, key, reserve })
    }
}

pub fn worker() -> Result<(), Box<dyn std::error::Error>> {
    let model = SpeechModel::from_id(&std::env::args().nth(2).ok_or("missing tier")?)
        .ok_or("unknown tier")?;
    let dir = std::path::absolute(store::ai_dir())?;
    let mut args = std::env::args().skip(3);
    let selection = match args.next().as_deref() {
        None => None,
        Some("vulkan-qualified") => {
            let key = args.next().ok_or("missing Vulkan identity")?;
            let reserve = args.next().ok_or("missing Vulkan reserve")?.parse::<u64>()?;
            if args.next().is_some() { return Err("unexpected speech worker parameters".into()); }
            Some(VulkanSpeechSelection::new(model, key, reserve)?)
        }
        _ => return Err("unsupported speech worker mode".into()),
    };
    let _pins = if selection.is_some() {
        store::verify_whisper_vulkan_runtime_and_model(&dir, model, &|| false)?
    } else { store::verify_whisper_runtime_and_model(&dir, model, &|| false)? };
    let runtime = if selection.is_some() { store::whisper_vulkan_runtime_dir(&dir) } else {
        catalog::whisper_cli(&dir).parent().ok_or("missing path")?.to_owned()
    };
    let wide: Vec<_> = runtime.as_os_str().encode_wide().chain([0]).collect();
    let base = CString::new(runtime.to_str().ok_or("runtime path")?)?;
    let model_path = CString::new(dir.join(model.model_dest()).to_str().ok_or("model path")?)?;
    let mut input = io::stdin().lock();
    let mut out = io::stdout().lock();
    let threads = speech::whisper_threads() as i32;
    let beam_width = speech::whisper_beam_width(model) as i32;
    if let Some(selection) = selection {
        let key = CString::new(selection.key)?;
        // SAFETY: All NUL-terminated paths/key are owned, exact files are locked,
        // and this process exclusively owns the native context.
        if unsafe { prepare_vulkan_pcm(wide.as_ptr(), base.as_ptr(), model_path.as_ptr(), key.as_ptr(), selection.reserve, vulkan_model_tier(selection.model)) } != 0 {
            return Err("Vulkan adapter, memory or model placement was not confirmed.".into());
        }
        let bytes = std::fs::read(runtime.join("prewarm.pcm16"))?;
        if bytes.len() != 62_240 { return Err("invalid neutral prewarm fixture".into()); }
        let pcm: Vec<f32> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0],b[1]]) as f32/32768.).collect();
        let prompt = CString::new("")?;
        let mut discarded = [0u8; 16384];
        let (mut mean, mut minimum, mut count) = (0.0f32,0.0f32,0i32);
        // SAFETY: Same owned native context; fixture is immutable pinned synthetic
        // audio, and the output buffer is intentionally never sent or interpreted.
        let n = unsafe { decode_pcm(wide.as_ptr(),base.as_ptr(),model_path.as_ptr(),prompt.as_ptr(),threads,beam_width,pcm.as_ptr(),pcm.len() as i32,discarded.as_mut_ptr(),discarded.len() as i32,&mut mean,&mut minimum,&mut count) };
        if n < 0 || unsafe { confirm_vulkan_prewarm() } != 0 { return Err("Vulkan prewarm or measured reserve check failed.".into()); }
        send(&mut out, b"vulkan-ready")?;
    }
    loop {
        let wake = String::from_utf8(frame(&mut input, 256)?)?;
        let vocabulary = String::from_utf8(frame(&mut input, 256)?)?;
        let prompt = CString::new(
            speech::prompt_for_wake_and_vocabulary(Some(&wake), &vocabulary).as_bytes(),
        )?;
        let bytes = frame(&mut input, 16000 * 60 * 2)?;
        if bytes.is_empty() || bytes.len() % 2 != 0 {
            return Err("invalid PCM".into());
        }
        let pcm: Vec<f32> = bytes
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.)
            .collect();
        let mut buf = [0u8; 16384];
        let (mut mean, mut minimum, mut count) = (0.0f32, 0.0f32, 0i32);
        let n = unsafe {
            decode_pcm(
                wide.as_ptr(),
                base.as_ptr(),
                model_path.as_ptr(),
                prompt.as_ptr(),
                threads,
                beam_width,
                pcm.as_ptr(),
                pcm.len() as i32,
                buf.as_mut_ptr(),
                buf.len() as i32,
                &mut mean, &mut minimum, &mut count,
            )
        };
        let n = usize::try_from(n).map_err(|_| "decode failed")?;
        if n > buf.len() { return Err("decoder output exceeded its bound".into()); }
        let mut reply = Vec::with_capacity(12 + n);
        reply.extend_from_slice(&mean.to_le_bytes());
        reply.extend_from_slice(&minimum.to_le_bytes());
        reply.extend_from_slice(&count.to_le_bytes());
        reply.extend_from_slice(&buf[..n]);
        send(&mut out, &reply)?;
    }
}

fn decode_reply(reply: &[u8]) -> io::Result<LocalTranscript> {
    if reply.len() < 12 || reply.len() > 16384 + 12 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mean = f32::from_le_bytes(reply[..4].try_into().expect("fixed width"));
    let minimum = f32::from_le_bytes(reply[4..8].try_into().expect("fixed width"));
    let count = i32::from_le_bytes(reply[8..12].try_into().expect("fixed width"));
    let text = std::str::from_utf8(&reply[12..]).map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(LocalTranscript {
        text: speech::clean_transcript(text),
        scores: LocalTokenScores::checked(mean, minimum, count.max(0) as u32),
    })
}

struct Process {
    child: Child,
    requests: mpsc::Sender<(String, String, Vec<u8>)>,
    replies: mpsc::Receiver<LocalTranscript>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Process {
    fn spawn(dir: &std::path::Path, model: SpeechModel, selection: Option<&VulkanSpeechSelection>) -> io::Result<Self> {
        if selection.is_some_and(|q| q.model != model) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Missing qualification for selected Vulkan speech model."));
        }
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["--speech-worker", model.id()]).env("DEWPOINT_AI_DIR", std::path::absolute(dir)?).env_remove("GGML_BACKEND_PATH");
        if let Some(selection) = selection {
            command.arg("vulkan-qualified").arg(&selection.key).arg(selection.reserve.to_string());
            for (name, _) in std::env::vars_os() {
                let upper = name.to_string_lossy().to_ascii_uppercase();
                if upper.starts_with("GGML_") || upper.starts_with("WHISPER_") || upper.starts_with("VK_") { command.env_remove(name); }
            }
        }
        let mut child = command.creation_flags(0x08000000).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let require_ready = selection.is_some();
        let mut input = child.stdin.take().unwrap();
        let mut output = child.stdout.take().unwrap();
        let (requests, rx) = mpsc::channel::<(String, String, Vec<u8>)>();
        let (tx, replies) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let process = Self {
            child,
            requests,
            replies,
        };
        std::thread::Builder::new()
            .name("speech-pipe".into())
            .spawn(move || {
                if require_ready {
                    let ok = frame(&mut output, 32).is_ok_and(|b| b == b"vulkan-ready");
                    if ready_tx.send(ok).is_err() || !ok { return; }
                }
                for (wake, vocabulary, bytes) in rx {
                    if send(&mut input, wake.as_bytes())
                        .and_then(|_| send(&mut input, vocabulary.as_bytes()))
                        .and_then(|_| send(&mut input, &bytes))
                        .is_err()
                    {
                        break;
                    }
                    let Ok(reply) = frame(&mut output, 16384 + 12) else {
                        break;
                    };
                    let Ok(transcript) = decode_reply(&reply) else {
                        break;
                    };
                    if tx.send(transcript).is_err() {
                        break;
                    }
                }
            })?;
        if require_ready && ready_rx.recv_timeout(Duration::from_secs(15)) != Ok(true) {
            return Err(io::Error::new(io::ErrorKind::Other, "Verified Vulkan worker failed initialization or prewarm."));
        }
        Ok(process)
    }
}

const SPEECH_TIMEOUT: Duration = Duration::from_secs(30);
const CANCELLED: &str = "Local speech request cancelled.";
const TIMED_OUT: &str = "Speech worker timed out.";

/// The response frame has already been consumed, so framing is synchronized
/// even if the owner invalidated the transcript just as decoding completed.
/// Keep the resident model, but never deliver stale/cancelled speech.
fn finish_consumed_reply<T, R>(
    cache: &mut Option<T>, process: T, text: R, cancelled: bool, timed_out: bool,
) -> Result<R, String> {
    *cache = Some(process);
    if cancelled { return Err(CANCELLED.into()); }
    if timed_out { return Err(TIMED_OUT.into()); }
    Ok(text)
}

/// Caption and final-decoder users share a resident worker. Waiting for its
/// slot must honor cancellation and the original deadline, not block on a
/// Mutex until another inference finishes or submit an already-stale request.
fn lock_cancellable<'a, T>(mutex: &'a Mutex<T>, start: Instant, timeout: Duration,
    cancel: &dyn Fn() -> bool) -> Result<MutexGuard<'a, T>, &'static str> {
    loop {
        if cancel() { return Err(CANCELLED); }
        if start.elapsed() >= timeout { return Err(TIMED_OUT); }
        match mutex.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => return Err("Speech worker unavailable."),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

#[derive(Clone, Default)]
pub struct Decoder {
    process: Arc<Mutex<Option<Process>>>,
    vocabulary: Arc<Mutex<String>>,
    selection: Option<VulkanSpeechSelection>,
}
impl Decoder {
    pub fn start(dir: &std::path::Path, model: SpeechModel) -> io::Result<Self> {
        Self::start_selected(dir, model, None)
    }
    /// Blocking startup for an explicitly qualified GPU. Call off the UI thread.
    pub fn start_vulkan_experimental(dir: &std::path::Path, model: SpeechModel, selection: VulkanSpeechSelection) -> io::Result<Self> {
        Self::start_selected(dir, model, Some(selection))
    }
    fn start_selected(dir: &std::path::Path, model: SpeechModel, selection: Option<VulkanSpeechSelection>) -> io::Result<Self> {
        Ok(Self {
            process: Arc::new(Mutex::new(Some(Process::spawn(dir, model, selection.as_ref())?))),
            vocabulary: Arc::new(Mutex::new(String::new())),
            selection,
        })
    }
    /// Update bounded profile/shortcut hint words without restarting the worker.
    pub fn set_vocabulary(&self, terms: &str) {
        if let Ok(mut current) = self.vocabulary.lock() {
            *current = speech::vocabulary_hint([terms]);
        }
    }
    pub fn decode(
        &self,
        dir: &std::path::Path,
        model: SpeechModel,
        pcm: &[i16],
        rate: u32,
        wake: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<LocalTranscript, String> {
        if self.selection.as_ref().is_some_and(|selection| selection.model != model) {
            return Err("Local speech model changed; restart the qualified Vulkan worker.".into());
        }
        if rate != 16000 {
            if self.selection.is_some() { return Err("Verified Vulkan speech requires 16 kHz PCM.".into()); }
            return speech::transcribe_pcm_for_model_with_wake_cancellable_in(
                dir,
                model,
                pcm,
                rate,
                Some(wake),
                cancel,
            ).map(LocalTranscript::from);
        }
        if pcm.is_empty() || pcm.len() > 960000 || wake.len() > 256 {
            return Err("Invalid speech request.".into());
        }
        if cancel() {
            return Err("Local speech request cancelled.".into());
        }
        if pcm.iter().all(|v| *v == pcm[0]) {
            return Ok(String::new().into());
        }
        let status = store::status_in(dir);
        if status.speech_model != model || !status.feature_available(store::Feature::Speech) {
            return Err("Local speech settings changed.".into());
        }
        let vocabulary = self
            .vocabulary
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default();
        let start = Instant::now();
        let mut cache = lock_cancellable(&self.process, start, SPEECH_TIMEOUT, cancel)?;
        if cancel() { return Err(CANCELLED.into()); }
        let process = match cache.take() {
            Some(p) => p,
            None => {
                Process::spawn(dir, model, self.selection.as_ref()).map_err(|_| "Could not start verified speech worker.")?
            }
        };
        if cancel() || start.elapsed() >= SPEECH_TIMEOUT {
            // No request was sent: safe to retain the resident model.
            *cache = Some(process);
            return Err(if cancel() { CANCELLED } else { TIMED_OUT }.into());
        }
        process
            .requests
            .send((
                wake.into(),
                vocabulary,
                pcm.iter().flat_map(|v| v.to_le_bytes()).collect(),
            ))
            .map_err(|_| "Speech worker stopped.")?;
        loop {
            let reply = process.replies.recv_timeout(Duration::from_millis(20));
            match reply {
                Ok(text) => {
                    // Exactly one complete reply was consumed. A cancelled
                    // or expired response is discarded, not retried; the
                    // owner may reuse this synchronized verified process.
                    return finish_consumed_reply(&mut cache, process, text,
                        cancel(), start.elapsed() >= SPEECH_TIMEOUT);
                }
                Err(error) => {
                    // No response frame: keep the established hard boundary,
                    // since a cancelled request cannot be reused safely yet.
                    if cancel() { return Err(CANCELLED.into()); }
                    if start.elapsed() >= SPEECH_TIMEOUT { return Err(TIMED_OUT.into()); }
                    if error == mpsc::RecvTimeoutError::Timeout { continue; }
                    return Err("Verified speech decoder stopped. Check local speech components.".into());
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consumed_frame_keeps_worker_but_discards_cancelled_or_expired_transcript() {
        let mut cache = None;
        assert_eq!(finish_consumed_reply(&mut cache, 7, "Puffco start".to_string(), true, false),
            Err(CANCELLED.into()));
        assert_eq!(cache.take(), Some(7));
        assert_eq!(finish_consumed_reply(&mut cache, 8, "Puffco start".to_string(), false, true),
            Err(TIMED_OUT.into()));
        assert_eq!(cache.take(), Some(8));
        assert_eq!(finish_consumed_reply(&mut cache, 9, "current".to_string(), false, false),
            Ok("current".into()));
        assert_eq!(cache.take(), Some(9));
    }
    #[test]
    fn resident_worker_lock_honors_cancel_and_original_timeout() {
        let mutex = Mutex::new(7);
        let held = mutex.lock().unwrap();
        assert_eq!(lock_cancellable(&mutex, Instant::now(), SPEECH_TIMEOUT, &|| true).unwrap_err(), CANCELLED);
        let start = Instant::now();
        assert_eq!(lock_cancellable(&mutex, start, Duration::ZERO, &|| false).unwrap_err(), TIMED_OUT);
        let attempts = std::cell::Cell::new(0);
        assert_eq!(lock_cancellable(&mutex, start, SPEECH_TIMEOUT, &|| {
            attempts.set(attempts.get() + 1);
            attempts.get() == 2
        }).unwrap_err(), CANCELLED);
        drop(held);
        assert_eq!(*lock_cancellable(&mutex, Instant::now(), SPEECH_TIMEOUT, &|| false).unwrap(), 7);
    }

    #[test]
    fn metadata_frame_does_not_change_text_or_invent_confidence() {
        fn reply(mean: f32, minimum: f32, count: i32) -> Vec<u8> {
            [mean.to_le_bytes().as_slice(), minimum.to_le_bytes().as_slice(),
             count.to_le_bytes().as_slice(), b"Puffco stir a dab."].concat()
        }
        let valid = decode_reply(&reply(0.9, 0.45, 5)).unwrap();
        assert_eq!(valid.text, speech::clean_transcript("Puffco stir a dab."));
        assert_eq!(valid.scores.unwrap().count, 5);
        for malformed in [reply(f32::NAN, 0.1, 5), reply(0.1, 0.9, 5), reply(0.9, 0.1, 0), reply(0.9, 0.1, -1)] {
            let decoded = decode_reply(&malformed).unwrap();
            assert_eq!(decoded.text, valid.text);
            assert_eq!(decoded.scores, None);
        }
        assert!(decode_reply(&[0; 11]).is_err());
    }

    #[test]
    fn framing_rejects_oversize_and_truncation() {
        let mut data = vec![];
        send(&mut data, b"hello").unwrap();
        assert_eq!(frame(&mut &data[..], 5).unwrap(), b"hello");
        assert!(frame(&mut &data[..], 4).is_err());
        assert!(frame(&mut &data[..8], 5).is_err());
    }
}

#[cfg(test)]
mod vulkan_selection_tests {
    use super::*;
    #[test]
    fn explicit_native_tier_is_not_a_beam_width_heuristic() {
        assert_eq!(vulkan_model_tier(SpeechModel::TinyFast), 1);
        assert_eq!(vulkan_model_tier(SpeechModel::BaseBalanced), 2);
        assert_eq!(vulkan_model_tier(SpeechModel::SmallAccuracy), 3);
        assert_eq!(speech::whisper_beam_width(SpeechModel::BaseBalanced), speech::whisper_beam_width(SpeechModel::SmallAccuracy));
        assert_ne!(vulkan_model_tier(SpeechModel::BaseBalanced), vulkan_model_tier(SpeechModel::SmallAccuracy));
    }

    #[test]
    fn mismatched_qualification_rejects_before_worker_spawn_or_decode() {
        let key = format!("00001002-00007590-00000001-{}-{}", "1".repeat(32), "2".repeat(32));
        let small = VulkanSpeechSelection::new(SpeechModel::SmallAccuracy, key, 1_237_357_568).unwrap();
        let path = std::path::Path::new("unused-synthetic-path");
        assert_eq!(Process::spawn(path, SpeechModel::BaseBalanced, Some(&small)).err().unwrap().kind(), io::ErrorKind::InvalidInput);
        let decoder = Decoder { selection: Some(small), ..Default::default() };
        assert_eq!(decoder.decode(path,SpeechModel::BaseBalanced,&[1,2],16000,"puffco",&||false).unwrap_err(),
            "Local speech model changed; restart the qualified Vulkan worker.");
    }

    #[test]
    fn qualification_rejects_unbound_or_low_reserve() {
        let key = format!("00001002-00007590-00000001-{}-{}", "1".repeat(32), "2".repeat(32));
        assert!(VulkanSpeechSelection::new(SpeechModel::TinyFast, key.clone(), 472_880_128).is_ok());
        assert!(VulkanSpeechSelection::new(SpeechModel::TinyFast, key.clone(), 472_880_127).is_err());
        assert!(VulkanSpeechSelection::new(SpeechModel::BaseBalanced, key.clone(), 610_178_048).is_ok());
        assert!(VulkanSpeechSelection::new(SpeechModel::BaseBalanced, key.clone(), 610_178_047).is_err());
        assert!(VulkanSpeechSelection::new(SpeechModel::SmallAccuracy, key.clone(), 1_237_357_568).is_ok());
        assert!(VulkanSpeechSelection::new(SpeechModel::SmallAccuracy, key.clone(), 1_237_357_567).is_err());
        assert!(VulkanSpeechSelection::new(SpeechModel::SmallAccuracy, key, 610_178_048).is_err());
        assert!(VulkanSpeechSelection::new(SpeechModel::TinyFast, "Vulkan0".into(), 512*1024*1024).is_err());
    }
}
