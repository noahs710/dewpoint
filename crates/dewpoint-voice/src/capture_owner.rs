//! One process-wide microphone owner for Windows recognition or explicit local PCM.
//! An owned recording never feeds the command parser.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(crate) struct CaptureGate(AtomicBool);
impl CaptureGate {
    const fn new() -> Self { Self(AtomicBool::new(false)) }
    pub(crate) fn acquire(&self) -> Option<CaptureLease<'_>> {
        self.0.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok().map(|_| CaptureLease(self))
    }
}
pub(crate) struct CaptureLease<'a>(&'a CaptureGate);
impl Drop for CaptureLease<'_> {
    fn drop(&mut self) { self.0.0.store(false, Ordering::Release); }
}
pub(crate) static MIC_OWNER: CaptureGate = CaptureGate::new();

pub const PCM_RATE: u32 = 16_000;
pub const MAX_CAPTURE_MS: u64 = 8_000;

#[derive(Debug, PartialEq, Eq)]
pub struct OwnedPcm {
    pub samples: Vec<i16>,
    pub sample_rate: u32,
}

/// Explicit selected-endpoint bounded recording, to be called on a worker only.
/// Never call this on hover, startup, mute, or a background timer. No commands are
/// recognized here. The process-wide lease denies simultaneous Windows recognition.
pub fn record_owned_pcm(endpoint: &str, duration: Duration, cancel: &dyn Fn() -> bool) -> Result<OwnedPcm, String> {
    record_owned_pcm_until(endpoint, duration, &|| false, cancel)
}

/// Finish keeps captured PCM; cancel always discards it, even if Finish was
/// requested first. No capture begins if either control was already requested.
#[cfg(windows)]
pub fn record_owned_pcm_until(endpoint: &str, duration: Duration, finish: &dyn Fn() -> bool, cancel: &dyn Fn() -> bool) -> Result<OwnedPcm, String> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    if endpoint.is_empty() { return Err("Select an exact microphone endpoint first.".into()); }
    validate_duration(duration)?;
    if cancel() { return Err("Recording cancelled.".into()); }
    if finish() { return Err("Recording finished before any microphone samples arrived.".into()); }
    let _lease = MIC_OWNER.acquire().ok_or("Stop Windows voice recognition before recording locally.")?;
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: same thread and exactly one successful CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: dedicated worker initializes COM before creating a capture client.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()
        .map_err(|e| format!("Cannot initialize microphone capture: {e}"))?;
    let _com = Com;
    if cancel() { return Err("Recording cancelled.".into()); }
    if finish() { return Err("Recording finished before any microphone samples arrived.".into()); }
    let capture = crate::capture::Capture::open(endpoint).map_err(|e| format!("Cannot open selected microphone: {e}"))?;
    // Capture and COM are dropped before the process-wide owner lease, including cancellation.
    collect_until(duration, finish, cancel, |samples, remaining| capture.pump_raw(samples, remaining)
        .map_err(|e| format!("Microphone read failed: {e}")))
}

#[cfg(not(windows))]
pub fn record_owned_pcm_until(_endpoint: &str, _duration: Duration, _finish: &dyn Fn() -> bool, _cancel: &dyn Fn() -> bool) -> Result<OwnedPcm, String> {
    Err("Local microphone capture is available on Windows only.".into())
}
fn validate_duration(duration: Duration) -> Result<usize, String> {
    let ms = duration.as_millis();
    if !(100..=MAX_CAPTURE_MS as u128).contains(&ms) {
        return Err("Recording duration must be between 100 ms and 8 seconds.".into());
    }
    Ok((ms as usize) * PCM_RATE as usize / 1000)
}
#[cfg(test)]
fn collect_bounded(
    duration: Duration, cancel: &dyn Fn() -> bool,
    pump: impl FnMut(&mut Vec<i16>, usize) -> Result<bool, String>,
) -> Result<OwnedPcm, String> {
    collect_until(duration, &|| false, cancel, pump)
}
fn collect_until(
    duration: Duration, finish: &dyn Fn() -> bool, cancel: &dyn Fn() -> bool,
    mut pump: impl FnMut(&mut Vec<i16>, usize) -> Result<bool, String>,
) -> Result<OwnedPcm, String> {
    let limit = validate_duration(duration)?;
    let start = Instant::now();
    let mut samples = Vec::with_capacity(limit);
    while samples.len() < limit && start.elapsed() < duration {
        if cancel() { return Err("Recording cancelled.".into()); }
        if finish() { break; }
        let remaining = limit - samples.len();
        let received = pump(&mut samples, remaining)?;
        if samples.len() > limit { return Err("Microphone exceeded the bounded recording size.".into()); }
        if !received { std::thread::sleep(Duration::from_millis(5)); }
    }
    if cancel() { return Err("Recording cancelled.".into()); }
    if samples.is_empty() { return Err("No microphone samples received.".into()); }
    Ok(OwnedPcm { samples, sample_rate: PCM_RATE })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_one_owner_and_release_allows_next() {
        let gate = CaptureGate::new();
        let recognizer = gate.acquire().unwrap();
        assert!(gate.acquire().is_none());
        drop(recognizer);
        let ptt = gate.acquire().unwrap();
        assert!(gate.acquire().is_none());
        drop(ptt);
        assert!(gate.acquire().is_some());
    }
    #[test]
    fn fake_capture_bounded_to_duration_and_no_command_channel() {
        let pcm = collect_bounded(Duration::from_millis(100), &|| false, |samples, remaining| {
            samples.resize(samples.len() + remaining.min(320), 12);
            Ok(true)
        }).unwrap();
        assert_eq!(pcm.samples.len(), 1600);
        assert_eq!(pcm.sample_rate, PCM_RATE);
        assert!(collect_bounded(Duration::from_secs(9), &|| false, |_, _| panic!("duration validation")).is_err());
    }
    #[test]
    fn explicit_finish_keeps_partial_pcm_and_does_not_wait_for_maximum() {
        let done = std::cell::Cell::new(false);
        let start = Instant::now();
        let pcm = collect_until(Duration::from_secs(8), &|| done.get(), &|| false, |samples, _| {
            samples.extend([10, 20, 30]);
            done.set(true);
            Ok(true)
        }).unwrap();
        assert_eq!(pcm.samples, vec![10, 20, 30]);
        assert!(start.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn cancel_wins_over_finish_and_early_finish_never_reads() {
        let done = std::cell::Cell::new(false);
        assert!(collect_until(Duration::from_secs(8), &|| done.get(), &|| done.get(), |samples, _| {
            samples.push(42);
            done.set(true);
            Ok(true)
        }).is_err());
        assert!(collect_until(Duration::from_secs(8), &|| true, &|| false, |_, _| panic!("capture already finished")).is_err());
    }
    #[test]
    fn cancel_discards_fake_partial_capture() {
        let calls = std::cell::Cell::new(0);
        let result = collect_bounded(Duration::from_millis(100), &|| calls.get() > 0, |samples, _| {
            calls.set(1);
            samples.extend([1, 2, 3]);
            Ok(true)
        });
        assert!(result.is_err());
    }
}

