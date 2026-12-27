//! Local microphone capture: WASAPI shared-mode 16 kHz mono i16 stream (Windows auto-converts
//! the mix format) feeding a pure energy-based utterance detector (20 ms frames, pre-roll,
//! silence timeout, max length). The detector and WAV path are platform independent.

pub const SAMPLE_RATE: u32 = 16_000;
pub const FRAME_SAMPLES: usize = 320;
pub const FRAME_MS: u32 = 20;

#[derive(Clone, Debug, PartialEq)]
pub struct VadConfig {
    /// Frame RMS threshold on a normalized -1..1 scale.
    pub speech_rms: f32,
    pub min_speech_ms: u32,
    pub silence_ms: u32,
    pub max_ms: u32,
    pub preroll_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self { speech_rms: 0.02, min_speech_ms: 160, silence_ms: 700, max_ms: 8000, preroll_ms: 300 }
    }
}

pub fn frame_rms(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum: f64 = frame.iter().map(|s| {
        let v = *s as f64 / 32768.0;
        v * v
    }).sum();
    (sum / frame.len() as f64).sqrt() as f32
}

#[derive(Clone, Debug)]
pub struct UtteranceDetector {
    cfg: VadConfig,
    preroll: std::collections::VecDeque<Vec<i16>>,
    preroll_cap: usize,
    speech: Vec<i16>,
    trigger_run: usize,
    silence_run: usize,
    triggered: bool,
}

impl UtteranceDetector {
    pub fn new(cfg: VadConfig) -> Self {
        let preroll_cap = (cfg.preroll_ms / FRAME_MS) as usize;
        Self {
            cfg,
            preroll: std::collections::VecDeque::with_capacity(preroll_cap + 1),
            preroll_cap,
            speech: Vec::new(),
            trigger_run: 0,
            silence_run: 0,
            triggered: false,
        }
    }

    pub fn active(&self) -> bool {
        self.triggered
    }

    fn reset(&mut self) {
        self.preroll.clear();
        self.speech.clear();
        self.trigger_run = 0;
        self.silence_run = 0;
        self.triggered = false;
    }

    /// Feeds one 20 ms frame. Returns the complete utterance once silence or max length ends it.
    pub fn push(&mut self, frame: &[i16]) -> Option<Vec<i16>> {
        let speech = frame_rms(frame) >= self.cfg.speech_rms;
        if !self.triggered {
            if self.preroll_cap > 0 {
                if self.preroll.len() == self.preroll_cap {
                    self.preroll.pop_front();
                }
                self.preroll.push_back(frame.to_vec());
            }
            if speech {
                self.trigger_run += 1;
                let needed = ((self.cfg.min_speech_ms + FRAME_MS - 1) / FRAME_MS).max(1) as usize;
                if self.trigger_run >= needed {
                    self.triggered = true;
                    self.silence_run = 0;
                    self.speech = self.preroll.iter().flatten().copied().collect();
                    if self.preroll_cap == 0 {
                        self.speech.extend_from_slice(frame);
                    }
                    self.preroll.clear();
                    let speech_ms = (self.speech.len() as u64 * 1000 / SAMPLE_RATE as u64) as u32;
                    if speech_ms >= self.cfg.max_ms {
                        let out = std::mem::take(&mut self.speech);
                        self.reset();
                        return Some(out);
                    }
                }
            } else {
                self.trigger_run = 0;
            }
            return None;
        }
        self.speech.extend_from_slice(frame);
        if speech {
            self.silence_run = 0;
        } else {
            self.silence_run += 1;
        }
        let speech_ms = (self.speech.len() as u64 * 1000 / SAMPLE_RATE as u64) as u32;
        let silent_ms = self.silence_run as u32 * FRAME_MS;
        if silent_ms >= self.cfg.silence_ms || speech_ms >= self.cfg.max_ms {
            let out = std::mem::take(&mut self.speech);
            self.reset();
            return Some(out);
        }
        None
    }

    /// Ends capture: returns the in-progress utterance when it has enough speech.
    pub fn flush(&mut self) -> Option<Vec<i16>> {
        let out = if self.triggered {
            let speech_ms = (self.speech.len() as u64 * 1000 / SAMPLE_RATE as u64) as u32;
            (speech_ms >= self.cfg.min_speech_ms).then(|| std::mem::take(&mut self.speech))
        } else {
            None
        };
        self.reset();
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Utterance {
    pub samples: Vec<i16>,
    pub sample_rate: u32,
}

impl Utterance {
    pub fn duration_ms(&self) -> u32 {
        (self.samples.len() as u64 * 1000 / self.sample_rate.max(1) as u64) as u32
    }
}

/// Records one spoken utterance from the default capture device.
pub fn listen_utterance(cfg: &VadConfig, timeout: std::time::Duration) -> Result<Utterance, String> {
    let mut capture = wasapi::WasapiCapture::open()?;
    capture.start()?;
    let mut detector = UtteranceDetector::new(cfg.clone());
    let mut pending: Vec<i16> = Vec::new();
    let mut scratch: Vec<i16> = Vec::new();
    let start = std::time::Instant::now();
    loop {
        scratch.clear();
        capture.read(&mut scratch)?;
        if scratch.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        } else {
            pending.extend_from_slice(&scratch);
            while pending.len() >= FRAME_SAMPLES {
                let frame: Vec<i16> = pending.drain(..FRAME_SAMPLES).collect();
                if let Some(samples) = detector.push(&frame) {
                    capture.stop();
                    return Ok(Utterance { samples, sample_rate: SAMPLE_RATE });
                }
            }
        }
        if start.elapsed() >= timeout {
            capture.stop();
            break;
        }
    }
    if let Some(samples) = detector.flush() {
        return Ok(Utterance { samples, sample_rate: SAMPLE_RATE });
    }
    Err("no speech detected".to_owned())
}

#[cfg(windows)]
mod wasapi {
    use super::SAMPLE_RATE;
    use std::ffi::c_void;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_MMDEVICE_ENUMERATOR: Guid = Guid { data1: 0xBCDE0395, data2: 0xE52F, data3: 0x467C, data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E] };
    const IID_IMMDEVICE_ENUMERATOR: Guid = Guid { data1: 0xA95664D2, data2: 0x9614, data3: 0x4F35, data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6] };
    const IID_IAUDIO_CLIENT: Guid = Guid { data1: 0x1CB9AD4C, data2: 0xDBFA, data3: 0x4C32, data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2] };
    const IID_IAUDIO_CAPTURE_CLIENT: Guid = Guid { data1: 0xC8ADBD64, data2: 0xE71E, data3: 0x48A0, data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17] };

    const COINIT_MULTITHREADED: u32 = 0x0;
    const CLSCTX_ALL: u32 = 23;
    const E_CAPTURE: i32 = 1;
    const E_CONSOLE: i32 = 0;
    const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
    const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
    const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
    const BUFFER_DURATION_100NS: i64 = 10_000_000;
    const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
    const RPC_E_CHANGED_MODE: i32 = -2147417850;

    #[repr(C)]
    struct WaveFormatEx {
        format_tag: u16,
        channels: u16,
        samples_per_sec: u32,
        avg_bytes_per_sec: u32,
        block_align: u16,
        bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    struct IUnknownVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct EnumeratorVtbl {
        base: IUnknownVtbl,
        enum_audio_endpoints: unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32,
        get_default_audio_endpoint: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32,
        get_device: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> i32,
        register_endpoint_notification_callback: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
        unregister_endpoint_notification_callback: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    }

    #[repr(C)]
    struct DeviceVtbl {
        base: IUnknownVtbl,
        activate: unsafe extern "system" fn(*mut c_void, *const Guid, u32, *mut c_void, *mut *mut c_void) -> i32,
        open_property_store: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
        get_id: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32,
        get_state: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    }

    #[repr(C)]
    struct AudioClientVtbl {
        base: IUnknownVtbl,
        initialize: unsafe extern "system" fn(*mut c_void, i32, u32, i64, i64, *const c_void, *const Guid) -> i32,
        get_buffer_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
        get_stream_latency: unsafe extern "system" fn(*mut c_void, *mut i64) -> i32,
        get_current_padding: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
        is_format_supported: unsafe extern "system" fn(*mut c_void, i32, *const c_void, *mut *mut c_void) -> i32,
        get_mix_format: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
        get_device_period: unsafe extern "system" fn(*mut c_void, *mut i64, *mut i64) -> i32,
        start: unsafe extern "system" fn(*mut c_void) -> i32,
        stop: unsafe extern "system" fn(*mut c_void) -> i32,
        reset: unsafe extern "system" fn(*mut c_void) -> i32,
        set_event_handle: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
        get_service: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    }

    #[repr(C)]
    struct CaptureClientVtbl {
        base: IUnknownVtbl,
        get_buffer: unsafe extern "system" fn(*mut c_void, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> i32,
        release_buffer: unsafe extern "system" fn(*mut c_void, u32) -> i32,
        get_next_packet_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, clsctx: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
    }

    fn check(hr: i32, what: &str) -> Result<(), String> {
        if hr >= 0 { Ok(()) } else { Err(format!("{what} failed (HRESULT 0x{:08x})", hr as u32)) }
    }

    unsafe fn release(ptr: *mut c_void) {
        if ptr.is_null() {
            return;
        }
        // SAFETY: ptr is a live COM interface pointer whose vtable starts with IUnknown.
        let vtbl = unsafe { *(ptr as *const *const IUnknownVtbl) };
        unsafe { ((*vtbl).release)(ptr) };
    }

    pub struct WasapiCapture {
        com_initialized: bool,
        enumerator: *mut c_void,
        device: *mut c_void,
        client: *mut c_void,
        capture: *mut c_void,
        started: bool,
    }

    impl WasapiCapture {
        pub fn open() -> Result<Self, String> {
            // SAFETY: COM is initialized on this thread for the lifetime of the returned struct,
            // all interface pointers come from successful CoCreateInstance/Activate/GetService calls,
            // and each is released in Drop.
            unsafe {
                let hr = CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);
                let com_initialized = hr == 0 || hr == 1;
                if hr < 0 && hr != RPC_E_CHANGED_MODE {
                    return Err(format!("CoInitializeEx failed (HRESULT 0x{:08x})", hr as u32));
                }
                let mut enumerator: *mut c_void = std::ptr::null_mut();
                let hr = CoCreateInstance(&CLSID_MMDEVICE_ENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMMDEVICE_ENUMERATOR, &mut enumerator);
                if let Err(e) = check(hr, "opening the audio device enumerator") {
                    if com_initialized { CoUninitialize(); }
                    return Err(e);
                }
                let mut capture = Self { com_initialized, enumerator, device: std::ptr::null_mut(), client: std::ptr::null_mut(), capture: std::ptr::null_mut(), started: false };
                let vtbl = *(enumerator as *const *const EnumeratorVtbl);
                let hr = ((*vtbl).get_default_audio_endpoint)(enumerator, E_CAPTURE, E_CONSOLE, &mut capture.device);
                check(hr, "finding the default microphone")?;
                let vtbl = *(capture.device as *const *const DeviceVtbl);
                let hr = ((*vtbl).activate)(capture.device, &IID_IAUDIO_CLIENT, CLSCTX_ALL, std::ptr::null_mut(), &mut capture.client);
                check(hr, "activating the microphone")?;
                let vtbl = *(capture.client as *const *const AudioClientVtbl);
                let format = WaveFormatEx {
                    format_tag: 1,
                    channels: 1,
                    samples_per_sec: SAMPLE_RATE,
                    avg_bytes_per_sec: SAMPLE_RATE * 2,
                    block_align: 2,
                    bits_per_sample: 16,
                    cb_size: 0,
                };
                let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                let hr = ((*vtbl).initialize)(capture.client, AUDCLNT_SHAREMODE_SHARED, flags, BUFFER_DURATION_100NS, 0, &format as *const WaveFormatEx as *const c_void, std::ptr::null());
                check(hr, "configuring 16 kHz mono microphone capture")?;
                let hr = ((*vtbl).get_service)(capture.client, &IID_IAUDIO_CAPTURE_CLIENT, &mut capture.capture);
                check(hr, "opening the microphone capture stream")?;
                Ok(capture)
            }
        }

        pub fn start(&mut self) -> Result<(), String> {
            if self.started {
                return Ok(());
            }
            // SAFETY: client is a live IAudioClient pointer for the lifetime of self.
            unsafe {
                let vtbl = *(self.client as *const *const AudioClientVtbl);
                let hr = ((*vtbl).start)(self.client);
                check(hr, "starting microphone capture")?;
            }
            self.started = true;
            Ok(())
        }

        pub fn stop(&mut self) {
            if !self.started {
                return;
            }
            // SAFETY: client is a live IAudioClient pointer that was started above.
            unsafe {
                let vtbl = *(self.client as *const *const AudioClientVtbl);
                let _ = ((*vtbl).stop)(self.client);
            }
            self.started = false;
        }

        pub fn read(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
            // SAFETY: capture is a live IAudioCaptureClient pointer; GetBuffer/ReleaseBuffer are paired.
            unsafe {
                let vtbl = *(self.capture as *const *const CaptureClientVtbl);
                loop {
                    let mut packet_frames = 0u32;
                    let hr = ((*vtbl).get_next_packet_size)(self.capture, &mut packet_frames);
                    check(hr, "polling microphone audio")?;
                    if packet_frames == 0 {
                        break;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    let hr = ((*vtbl).get_buffer)(self.capture, &mut data, &mut frames, &mut flags, std::ptr::null_mut(), std::ptr::null_mut());
                    if hr < 0 {
                        return Err(format!("reading microphone audio failed (HRESULT 0x{:08x})", hr as u32));
                    }
                    if frames > 0 {
                        let count = frames as usize;
                        if flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || data.is_null() {
                            out.extend(std::iter::repeat(0i16).take(count));
                        } else {
                            let samples = std::slice::from_raw_parts(data as *const i16, count);
                            out.extend_from_slice(samples);
                        }
                    }
                    let hr = ((*vtbl).release_buffer)(self.capture, frames);
                    check(hr, "releasing microphone audio")?;
                }
            }
            Ok(())
        }
    }

    impl Drop for WasapiCapture {
        fn drop(&mut self) {
            self.stop();
            // SAFETY: each pointer was obtained from a successful COM call and is released once.
            unsafe {
                release(self.capture);
                release(self.client);
                release(self.device);
                release(self.enumerator);
                if self.com_initialized {
                    CoUninitialize();
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod wasapi {
    pub struct WasapiCapture;
    impl WasapiCapture {
        pub fn open() -> Result<Self, String> {
            Err("microphone capture is only supported on Windows".to_owned())
        }
        pub fn start(&mut self) -> Result<(), String> { Ok(()) }
        pub fn stop(&mut self) {}
        pub fn read(&mut self, _out: &mut Vec<i16>) -> Result<(), String> { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(level: i16, count: usize) -> Vec<Vec<i16>> {
        (0..count)
            .map(|f| (0..FRAME_SAMPLES).map(|i| {
                let phase = ((f * FRAME_SAMPLES + i) as f32) * 0.1;
                (phase.sin() * level as f32) as i16
            }).collect())
            .collect()
    }

    #[test]
    fn rms_matches_signal_level() {
        let silent = vec![0i16; FRAME_SAMPLES];
        assert_eq!(frame_rms(&silent), 0.0);
        let loud = vec![16384i16; FRAME_SAMPLES];
        assert!((frame_rms(&loud) - 0.5).abs() < 0.001);
        assert_eq!(frame_rms(&[]), 0.0);
    }

    #[test]
    fn detects_one_utterance_with_preroll_and_trailing_silence() {
        let mut detector = UtteranceDetector::new(VadConfig::default());
        let mut utterance = None;
        // 600 ms silence, 400 ms speech, 900 ms silence.
        for frame in frames(0, 30).into_iter().chain(frames(6000, 20)).chain(frames(0, 45)) {
            if let Some(done) = detector.push(&frame) {
                assert!(utterance.is_none(), "only one utterance expected");
                utterance = Some(done);
            }
        }
        let samples = utterance.expect("speech burst must trigger an utterance");
        let ms = samples.len() as u32 * 1000 / SAMPLE_RATE;
        assert!((600..=1600).contains(&ms), "unexpected utterance length {ms} ms");
        let peak = samples.iter().map(|s| s.abs()).max().unwrap_or(0);
        assert!(peak > 3000, "speech samples must be preserved");
        assert!(detector.flush().is_none());
    }

    #[test]
    fn ignores_silence_short_clicks_and_flushes_in_progress_speech() {
        let mut detector = UtteranceDetector::new(VadConfig::default());
        for frame in frames(0, 100) {
            assert!(detector.push(&frame).is_none());
        }
        // A single 20 ms click is shorter than min_speech_ms.
        assert!(detector.push(&frames(8000, 1)[0]).is_none());
        for frame in frames(0, 20) {
            assert!(detector.push(&frame).is_none());
        }
        assert!(detector.flush().is_none());

        // Speech that never reaches the silence timeout is returned on flush.
        for frame in frames(0, 10).into_iter().chain(frames(7000, 15)) {
            assert!(detector.push(&frame).is_none());
        }
        assert!(detector.active());
        let flushed = detector.flush().expect("in-progress speech is returned");
        assert!(flushed.len() >= 15 * FRAME_SAMPLES);
        assert!(!detector.active());
    }

    #[test]
    fn max_length_cuts_continuous_speech() {
        let mut cfg = VadConfig::default();
        cfg.max_ms = 1000;
        let mut detector = UtteranceDetector::new(cfg);
        let mut done = None;
        for (i, frame) in frames(7000, 120).into_iter().enumerate() {
            if let Some(out) = detector.push(&frame) {
                assert!(done.is_none());
                done = Some((i, out));
                break;
            }
        }
        let (index, samples) = done.expect("continuous speech must stop at max_ms");
        assert!(index < 100);
        let ms = samples.len() as u32 * 1000 / SAMPLE_RATE;
        assert!((980..=1200).contains(&ms), "unexpected cut length {ms} ms");
    }

    #[test]
    fn noise_below_threshold_is_ignored() {
        let mut detector = UtteranceDetector::new(VadConfig::default());
        for frame in frames(300, 150) {
            assert!(detector.push(&frame).is_none());
        }
        assert!(detector.flush().is_none());
    }
}
