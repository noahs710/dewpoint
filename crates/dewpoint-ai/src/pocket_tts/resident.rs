//! Private stdio resident Pocket worker owner. One request at a time; no socket,
//! user-supplied model/path, speech playback, microphone or device control.
use super::*;
use std::{
    process::{Child, Stdio},
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

const HELPER_NAME: &str = "pocket-tts-resident.exe";
// Exact local candidate helper. Public packaging must reproduce this pin or
// regenerate it from the signed release's independently verified helper build.
const HELPER_PIN: Pin = Pin {
    name: HELPER_NAME,
    size: 19_615_232,
    sha: "f7dd9d23f5ad1fcb9151c701d8f47b765c813be8d0504e6d85db8f4957883ba2",
};
const READY: &[u8] = b"DP-PKT1:24000:mono:s16le";
const MAX_PCM: usize = 30 * 24_000 * 2;
const MAX_CHUNK: usize = 8192;
const MAX_REQUEST: usize = 720;
const START_DEADLINE: Duration = Duration::from_secs(20);
const REPLY_DEADLINE: Duration = Duration::from_secs(15);
// Streaming may spend time blocked by the bounded playback sink; still cap the whole input.
const STREAM_DEADLINE: Duration = Duration::from_secs(45);

#[derive(Debug, PartialEq, Eq)]
enum Frame {
    Ready,
    Pcm(Vec<u8>),
    Done(u32),
    Rejected,
    Bye,
}
fn read_frame(reader: &mut impl Read) -> Result<Option<Frame>, String> {
    let mut header = [0u8; 5];
    match reader
        .read(&mut header[..1])
        .map_err(|_| "Pocket voice pipe read failed.")?
    {
        0 => return Ok(None),
        1 => {}
        _ => unreachable!(),
    }
    reader
        .read_exact(&mut header[1..])
        .map_err(|_| "Truncated Pocket voice frame.")?;
    let size = u32::from_le_bytes(header[1..].try_into().unwrap()) as usize;
    match header[0] {
        1 if size == READY.len() => {
            let mut data = vec![0; size];
            reader
                .read_exact(&mut data)
                .map_err(|_| "Truncated Pocket voice handshake.")?;
            if data == READY {
                Ok(Some(Frame::Ready))
            } else {
                Err("Pocket voice protocol mismatch.".into())
            }
        }
        2 if size > 0 && size <= MAX_CHUNK && size % 2 == 0 => {
            let mut data = vec![0; size];
            reader
                .read_exact(&mut data)
                .map_err(|_| "Truncated Pocket PCM frame.")?;
            Ok(Some(Frame::Pcm(data)))
        }
        3 if size == 4 => {
            let mut data = [0; 4];
            reader
                .read_exact(&mut data)
                .map_err(|_| "Truncated Pocket voice sample count.")?;
            let n = u32::from_le_bytes(data);
            if n == 0 || n as usize > MAX_PCM / 2 {
                return Err("Invalid Pocket voice sample count.".into());
            }
            Ok(Some(Frame::Done(n)))
        }
        4 if size > 0 && size <= 128 => {
            let mut data = vec![0; size];
            reader
                .read_exact(&mut data)
                .map_err(|_| "Truncated Pocket voice error.")?;
            Ok(Some(Frame::Rejected))
        }
        5 if size == 3 => {
            let mut data = [0; 3];
            reader
                .read_exact(&mut data)
                .map_err(|_| "Truncated Pocket voice shutdown.")?;
            if data != *b"bye" {
                return Err("Pocket voice shutdown mismatch.".into());
            }
            Ok(Some(Frame::Bye))
        }
        _ => Err("Invalid Pocket voice frame tag or size.".into()),
    }
}
fn request_bytes(text: &str, index: u64) -> Result<Vec<u8>, String> {
    let text = text.trim();
    if voice_id(index).is_none() || !valid_text(text) || text.len() > MAX_REQUEST {
        return Err("Invalid Pocket TTS request.".into());
    }
    let mut b = (text.len() as u32).to_le_bytes().to_vec();
    b.extend_from_slice(text.as_bytes());
    Ok(b)
}
#[derive(Default)]
struct Accumulator {
    pcm: Vec<u8>,
    first: Option<Duration>,
}
impl Accumulator {
    fn add(&mut self, frame: Frame, elapsed: Duration) -> Result<bool, String> {
        match frame {
            Frame::Pcm(bytes) => {
                if bytes.is_empty()
                    || bytes.len() % 2 != 0
                    || bytes.len() > MAX_CHUNK
                    || self.pcm.len().saturating_add(bytes.len()) > MAX_PCM
                {
                    return Err("Pocket voice exceeded bounded PCM output.".into());
                }
                if self.first.is_none() {
                    self.first = Some(elapsed);
                }
                self.pcm.extend(bytes);
                Ok(false)
            }
            Frame::Done(n)
                if n > 0 && self.pcm.len() == (n as usize) * 2 && self.first.is_some() =>
            {
                Ok(true)
            }
            Frame::Rejected => Err("Pocket resident rejected speech generation.".into()),
            _ => Err("Unexpected Pocket voice frame or sample count.".into()),
        }
    }
    fn wav(&self) -> Result<Vec<u8>, String> {
        if self.pcm.is_empty()
            || self.pcm.len() > MAX_PCM
            || !self.pcm.chunks_exact(2).any(|v| v != [0, 0])
        {
            return Err("Pocket resident emitted invalid or silent speech.".into());
        }
        let n = self.pcm.len() as u32;
        let mut bytes = Vec::with_capacity(self.pcm.len() + 44);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + n).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&[1, 0, 1, 0]);
        bytes.extend_from_slice(&24000u32.to_le_bytes());
        bytes.extend_from_slice(&48000u32.to_le_bytes());
        bytes.extend_from_slice(&[2, 0, 16, 0]);
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&n.to_le_bytes());
        bytes.extend_from_slice(&self.pcm);
        Ok(bytes)
    }
}

/// Reader and writer threads own the blocking OS handles. A bounded channel plus
/// kill/reap closes blocked reads or writes during a cancelled generation.
struct Pipes {
    child: Child,
    send: Option<SyncSender<Vec<u8>>>,
    recv: Option<Receiver<Result<Frame, String>>>,
    reader: Option<JoinHandle<()>>,
    writer: Option<JoinHandle<()>>,
    healthy: bool,
}
impl Pipes {
    fn spawn(command: &mut Command) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Cannot start Pocket resident worker.")?;
        let (Some(mut input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Pocket resident stdio pipes unavailable.".into());
        };
        let (tx, send_rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let (frame_tx, recv) = mpsc::sync_channel(4);
        let tx_writer = frame_tx.clone();
        let writer = match thread::Builder::new()
            .name("dewpoint-pocket-input".into())
            .spawn(move || {
                while let Ok(bytes) = send_rx.recv() {
                    if input.write_all(&bytes).and_then(|_| input.flush()).is_err() {
                        let _ = tx_writer.send(Err("Pocket resident input failed.".into()));
                        break;
                    }
                }
            }) {
            Ok(h) => h,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Cannot start Pocket resident input owner.".into());
            }
        };
        let reader = match thread::Builder::new()
            .name("dewpoint-pocket-output".into())
            .spawn(move || {
                loop {
                    let f = match read_frame(&mut output) {
                        Ok(Some(f)) => Ok(f),
                        Ok(None) => Err("Pocket resident closed its output.".into()),
                        Err(e) => Err(e),
                    };
                    let failed = f.is_err();
                    if frame_tx.send(f).is_err() || failed {
                        break;
                    }
                }
            }) {
            Ok(h) => h,
            Err(_) => {
                drop(tx);
                drop(recv);
                let _ = child.kill();
                let _ = child.wait();
                let _ = writer.join();
                return Err("Cannot start Pocket resident output owner.".into());
            }
        };
        Ok(Self {
            child,
            send: Some(tx),
            recv: Some(recv),
            reader: Some(reader),
            writer: Some(writer),
            healthy: true,
        })
    }
    fn stop(&mut self) {
        if !self.healthy {
            return;
        }
        self.healthy = false;
        // Disconnect channels before joining so neither reader nor writer can
        // remain blocked on a full channel. Kill only this owned process.
        drop(self.send.take());
        drop(self.recv.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(t) = self.reader.take() {
            let _ = t.join();
        }
        if let Some(t) = self.writer.take() {
            let _ = t.join();
        }
    }
    fn receive(
        &mut self,
        start: Instant,
        deadline: Duration,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Frame, String> {
        loop {
            if cancel() {
                return Err("Pocket resident cancelled.".into());
            }
            if start.elapsed() >= deadline {
                return Err("Pocket resident timed out.".into());
            }
            let recv = self
                .recv
                .as_ref()
                .ok_or("Pocket resident is unavailable.")?;
            match recv.recv_timeout(Duration::from_millis(15)) {
                Ok(r) => return r,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("Pocket resident output stopped.".into()),
            }
        }
    }
    fn ready(&mut self, cancel: &dyn Fn() -> bool) -> Result<(), String> {
        let started = Instant::now();
        match self.receive(started, START_DEADLINE, cancel) {
            Ok(Frame::Ready) => Ok(()),
            Ok(_) => {
                self.stop();
                Err("Pocket resident handshake was invalid.".into())
            }
            Err(e) => {
                self.stop();
                Err(e)
            }
        }
    }
    fn generate(
        &mut self,
        text: &str,
        index: u64,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(Vec<u8>, Duration, Duration), String> {
        self.generate_with(text, index, cancel, REPLY_DEADLINE, &mut |_| Ok(()))
    }
    fn generate_with(
        &mut self,
        text: &str,
        index: u64,
        cancel: &dyn Fn() -> bool,
        deadline: Duration,
        push: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(Vec<u8>, Duration, Duration), String> {
        if !self.healthy {
            return Err("Pocket resident is unavailable.".into());
        }
        if cancel() {
            self.stop();
            return Err("Pocket resident cancelled.".into());
        }
        let bytes = request_bytes(text, index)?;
        let result = (|| {
            // A request may not consume unsolicited/previous buffered frames.
            match self
                .recv
                .as_ref()
                .ok_or("Pocket resident is unavailable.")?
                .try_recv()
            {
                Err(TryRecvError::Empty) => {}
                _ => return Err("Unexpected queued Pocket voice frame.".into()),
            }
            let start = Instant::now();
            self.send
                .as_ref()
                .ok_or("Pocket resident is unavailable.")?
                .try_send(bytes)
                .map_err(|_| "Pocket resident input is unavailable.")?;
            let mut audio = Accumulator::default();
            loop {
                let frame = self.receive(start, deadline, cancel)?;
                let previous = audio.pcm.len();
                if audio.add(frame, start.elapsed())? {
                    break;
                }
                // Accumulator already checked even PCM length, per-frame cap and
                // aggregate duration before this callback sees any bytes.
                if audio.pcm.len() > previous {
                    if cancel() {
                        return Err("Pocket resident cancelled.".into());
                    }
                    push(&audio.pcm[previous..])?;
                }
            }
            if cancel() {
                return Err("Pocket resident cancelled.".into());
            }
            let wav = audio.wav()?;
            let first = audio.first.ok_or("Pocket resident generated no PCM.")?;
            Ok((wav, first, start.elapsed()))
        })();
        if result.is_err() {
            self.stop();
        }
        result
    }
}
impl Drop for Pipes {
    fn drop(&mut self) {
        self.stop();
    }
}

fn locked_pin(path: &Path, pin: &Pin, cancel: &dyn Fn() -> bool) -> Result<File, String> {
    if !plain(path)?.is_file() {
        return Err("Pocket resident component is not a regular file.".into());
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1);
    }
    let mut f = opts
        .open(path)
        .map_err(|_| "Cannot open pinned Pocket resident helper.")?;
    checked_copy(&mut f, &mut io::sink(), pin, |_, _| {}, cancel)?;
    Ok(f)
}
#[derive(Clone, Copy, Debug)]
pub struct ResidentTiming {
    pub duration: Duration,
    pub first_pcm: Duration,
    pub generated: Duration,
}
/// Native helper is located beside the currently running app, never fetched or
/// taken from user input. It holds verified model/helper/config files for life.
pub struct Resident {
    pipes: Pipes,
    _bundle: Arc<VerifiedBundle>,
    _helper: File,
    _config: File,
    _scratch: Scratch,
}
impl Resident {
    pub fn start(bundle: Arc<VerifiedBundle>, cancel: &dyn Fn() -> bool) -> Result<Self, String> {
        if cancel() {
            return Err("Pocket resident cancelled.".into());
        }
        require_supported()?;
        let pin = &HELPER_PIN;
        let exe = std::env::current_exe().map_err(|_| "Cannot locate app resident helper.")?;
        let dir = exe
            .parent()
            .ok_or("Invalid Pocket resident application directory.")?;
        if pin.name != HELPER_NAME || !plain(dir)?.is_dir() {
            return Err("Invalid pinned Pocket resident path.".into());
        }
        let helper_path = dir.join(HELPER_NAME);
        let helper = locked_pin(&helper_path, pin, cancel)?;
        let base = std::path::absolute(&bundle.base)
            .map_err(|_| "Invalid Pocket resident bundle path.")?;
        let parent = base
            .parent()
            .ok_or("Invalid Pocket resident bundle path.")?;
        let scratch = Scratch::new(parent)?;
        let cfg_path = scratch.path.join("local.yaml");
        let mut cfg = create_new_file(&cfg_path)?;
        cfg.write_all(local_config(&base)?.as_bytes())
            .and_then(|_| cfg.sync_all())
            .map_err(|_| "Cannot stage Pocket resident configuration.")?;
        drop(cfg);
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(1);
        }
        let config = opts
            .open(&cfg_path)
            .map_err(|_| "Cannot hold Pocket resident configuration.")?;
        if cancel() {
            return Err("Pocket resident cancelled.".into());
        }
        let mut command = Command::new(helper_path);
        command
            .current_dir(&scratch.path)
            .arg(&cfg_path)
            .arg(base.join(VOICE.pin.name));
        command
            .env_clear()
            .env("RAYON_NUM_THREADS", "4")
            .env("HF_HOME", scratch.path.join("hf-offline"))
            .env("HF_HUB_OFFLINE", "1")
            .env("HF_ENDPOINT", "http://127.0.0.1:1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let sysroot = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
            command
                .creation_flags(0x0800_0000)
                .env("SystemRoot", &sysroot)
                .env("WINDIR", &sysroot)
                .env("PATH", sysroot.join("System32"))
                .env("TEMP", &scratch.path)
                .env("TMP", &scratch.path);
        }
        let mut pipes = Pipes::spawn(&mut command)?;
        pipes.ready(cancel)?;
        if cancel() {
            return Err("Pocket resident cancelled.".into());
        }
        Ok(Self {
            pipes,
            _bundle: bundle,
            _helper: helper,
            _config: config,
            _scratch: scratch,
        })
    }
    /// Check the owned process without claiming a stale loaded model after an
    /// unexpected idle worker exit. Reap the failed child and close its pipes.
    pub fn is_running(&mut self) -> bool {
        if !self.pipes.healthy {
            return false;
        }
        match self.pipes.child.try_wait() {
            Ok(None) => true,
            _ => {
                self.pipes.stop();
                false
            }
        }
    }
    pub fn is_healthy(&self) -> bool {
        self.pipes.healthy
    }
    /// Deliver validated 24k mono signed PCM16LE chunks as they arrive. A
    /// callback error or cancellation invalidates the worker and all remaining
    /// frames. A success receipt requires exact final sample count and nonzero PCM.
    /// `generated` includes consumer backpressure; it is time to all PCM received.
    pub fn generate_pcm(
        &mut self,
        text: &str,
        index: u64,
        cancel: &dyn Fn() -> bool,
        push: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<ResidentTiming, String> {
        let (wav, first_pcm, generated) =
            self.pipes
                .generate_with(text, index, cancel, STREAM_DEADLINE, push)?;
        let duration = match wave_duration(&wav) {
            Ok(v) => v,
            Err(e) => {
                self.pipes.stop();
                return Err(e);
            }
        };
        if cancel() {
            self.pipes.stop();
            return Err("Pocket resident cancelled.".into());
        }
        Ok(ResidentTiming {
            duration,
            first_pcm,
            generated,
        })
    }
    pub fn synthesize_wav(
        &mut self,
        text: &str,
        index: u64,
        out: &Path,
        cancel: &dyn Fn() -> bool,
    ) -> Result<ResidentTiming, String> {
        if out.try_exists().unwrap_or(true) {
            return Err("Pocket TTS WAV destination must be new.".into());
        }
        let (wav, first_pcm, generated) = self.pipes.generate(text, index, cancel)?;
        let duration = match wave_duration(&wav) {
            Ok(v) => v,
            Err(e) => {
                self.pipes.stop();
                return Err(e);
            }
        };
        if cancel() {
            self.pipes.stop();
            return Err("Pocket resident cancelled.".into());
        }
        let mut published = create_new_file(out)?;
        let result = published.write_all(&wav).and_then(|_| published.sync_all());
        drop(published);
        if result.is_err() || cancel() {
            let _ = fs::remove_file(out);
            if cancel() {
                self.pipes.stop();
            }
            return Err("Pocket resident WAV cancelled or could not be saved.".into());
        }
        Ok(ResidentTiming {
            duration,
            first_pcm,
            generated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(tag: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out
    }
    #[test]
    fn protocol_caps_and_utf8() {
        assert_eq!(
            read_frame(&mut &frame(1, READY)[..]).unwrap(),
            Some(Frame::Ready)
        );
        assert!(read_frame(&mut &frame(1, b"wrong")[..]).is_err());
        assert!(read_frame(&mut &[2, 0xff, 0xff, 0xff, 0xff][..]).is_err());
        assert!(read_frame(&mut &frame(2, &[0; 3])[..]).is_err());
        assert!(read_frame(&mut &[2, 2, 0, 0, 0, 0][..]).is_err());
        assert!(read_frame(&mut &frame(3, &0u32.to_le_bytes())[..]).is_err());
        assert!(request_bytes(&"x".repeat(181), 0).is_err());
        assert!(request_bytes("ready", 1).is_err());
        assert!(request_bytes("hello\nworld", 0).is_err());
        assert_eq!(request_bytes("ready", 0).unwrap(), b"\x05\0\0\0ready");
        assert!(request_bytes(&"😀".repeat(180), 0).is_ok());
    }
    #[test]
    fn checked_accumulation_rejects_reorder_silence_and_counts() {
        let mut a = Accumulator::default();
        assert!(a.add(Frame::Done(1), Duration::ZERO).is_err());
        a.add(Frame::Pcm(vec![1, 0, 0, 0]), Duration::from_millis(7))
            .unwrap();
        assert!(a.add(Frame::Done(1), Duration::ZERO).is_err());
        assert!(a.add(Frame::Ready, Duration::ZERO).is_err());
        assert!(a.add(Frame::Done(2), Duration::ZERO).unwrap());
        assert_eq!(
            wave_duration(&a.wav().unwrap()).unwrap(),
            Duration::from_secs_f64(2. / 24000.)
        );
        let mut b = Accumulator::default();
        b.add(Frame::Pcm(vec![0; 2]), Duration::ZERO).unwrap();
        assert!(b.wav().is_err());
        b.pcm = vec![1; MAX_PCM];
        assert!(b.add(Frame::Pcm(vec![1, 1]), Duration::ZERO).is_err());
    }
    #[test]
    #[ignore = "requires isolated synthetic stdio helper fixture; never playback"]
    fn fixture_repeated_cancelled_and_malformed() {
        let exe = std::env::var_os("DEWPOINT_POCKET_RESIDENT_FIXTURE").expect("fixture helper");
        let mut cmd = Command::new(&exe);
        cmd.arg("normal");
        let mut pipe = Pipes::spawn(&mut cmd).unwrap();
        pipe.ready(&|| false).unwrap();
        for _ in 0..3 {
            let (wav, _, _) = pipe.generate("Ready.", 0, &|| false).unwrap();
            assert_eq!(
                wave_duration(&wav).unwrap(),
                Duration::from_secs_f64(2. / 24000.)
            );
        }
        let start = Instant::now();
        assert!(
            pipe.generate("stall", 0, &|| start.elapsed() >= Duration::from_millis(80))
                .is_err()
        );
        assert!(!pipe.healthy);
        assert!(pipe.generate("Ready.", 0, &|| false).is_err());
        let mut cmd = Command::new(&exe);
        cmd.arg("normal");
        let mut stream = Pipes::spawn(&mut cmd).unwrap();
        stream.ready(&|| false).unwrap();
        let mut chunks = 0;
        let result = stream.generate_with("Ready.", 0, &|| false, STREAM_DEADLINE, &mut |bytes| {
            chunks += 1;
            assert_eq!(bytes, [1, 0, 2, 0]);
            Err("synthetic sink rejected".into())
        });
        assert!(result.is_err() && !stream.healthy && chunks == 1);
        let mut cmd = Command::new(&exe);
        cmd.arg("bad-count");
        let mut pipe = Pipes::spawn(&mut cmd).unwrap();
        pipe.ready(&|| false).unwrap();
        assert!(pipe.generate("Ready.", 0, &|| false).is_err());
        assert!(!pipe.healthy);
    }
    #[test]
    #[ignore = "requires exact pinned helper beside test executable and a staged model copy; WAV only"]
    fn actual_resident_wav_and_cancel() {
        let dir =
            PathBuf::from(std::env::var_os("DEWPOINT_POCKET_TEST_DIR").expect("staged model root"));
        let out = PathBuf::from(
            std::env::var_os("DEWPOINT_POCKET_RESIDENT_TEST_OUT")
                .expect("private output directory"),
        );
        let started = Instant::now();
        let bundle = Arc::new(verify_in(&dir, &|| false).unwrap());
        println!("model verification {:?}", started.elapsed());
        let started = Instant::now();
        let mut worker = Resident::start(bundle.clone(), &|| false).unwrap();
        println!("resident ready {:?}", started.elapsed());
        let lines = [
            "The device is ready.",
            "Dewpoint is connected. Battery is at seventy-five percent.",
        ];
        for (i, line) in lines.into_iter().enumerate() {
            let path = out.join(format!("verified-resident-{i}.wav"));
            let started = Instant::now();
            let receipt = worker.synthesize_wav(line, 0, &path, &|| false).unwrap();
            assert!(receipt.first_pcm <= receipt.generated);
            assert!(receipt.duration > Duration::ZERO);
            println!(
                "resident {i}: first {:?}, full {:?}, wall {:?}, audio {:?}",
                receipt.first_pcm,
                receipt.generated,
                started.elapsed(),
                receipt.duration
            );
        }
        let mut streamed = Vec::new();
        let mut first = None;
        let clock = Instant::now();
        let report = worker
            .generate_pcm("The connection is active.", 0, &|| false, &mut |pcm| {
                if first.is_none() {
                    first = Some(clock.elapsed());
                }
                assert!(pcm.len() > 0 && pcm.len() <= MAX_CHUNK && pcm.len() % 2 == 0);
                streamed.extend_from_slice(pcm);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            streamed.len() / 2,
            (report.duration.as_secs_f64() * 24000.).round() as usize
        );
        assert!(first.is_some());
        println!(
            "streaming first callback {:?}; all PCM {:?}",
            first.unwrap(),
            report.generated
        );
        let bad = out.join("cancelled-resident.wav");
        let start = Instant::now();
        let err = worker.synthesize_wav(lines[1], 0, &bad, &|| {
            start.elapsed() >= Duration::from_millis(40)
        });
        assert!(err.is_err() && !bad.exists());
        assert!(!worker.is_healthy());
        println!("cancel and reap {:?}", start.elapsed());
        let mut next = Resident::start(bundle, &|| false).unwrap();
        let fresh = out.join("fresh-resident.wav");
        assert!(
            next.synthesize_wav("The connection is active.", 0, &fresh, &|| false)
                .is_ok()
        );
    }
}
