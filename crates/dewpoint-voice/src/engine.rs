//! Voice engine: worker thread lifecycle, status snapshots, command fan-out and mute/stop control.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::broadcast;

use crate::parser::{parse_command, parse_wake_phrase, WakePhrase};
use crate::types::{command_label, VoiceCommand, VoiceEvent, VoicePrefs, VoiceState, VoiceStatus};

/// Keep recognition feedback separate from the microphone input warning suffix.
fn recognition_note(detail: &mut String, reason: Option<&str>) {
    const MARK: &str = "\nRecognition check: ";
    if let Some(start) = detail.find(MARK) {
        let tail = start + MARK.len();
        let end = detail[tail..].find('\n').map_or(detail.len(), |offset| tail + offset);
        detail.replace_range(start..end, "");
    }
    if let Some(reason) = reason {
        let position = detail.find("\nInput check: ").unwrap_or(detail.len());
        detail.insert_str(position, &format!("{MARK}{reason}"));
    }
}

/// How long a checked stop waits before returning unconfirmed; the handle is retained.
const STOP_JOIN_TIMEOUT: Duration = Duration::from_secs(3);
/// Broadcast buffer; slow subscribers lag instead of blocking the recognizer.
const EVENT_CHANNEL_CAPACITY: usize = 64;
/// Back-off before retrying after the recognizer could not start.
const ERROR_BACKOFF: Duration = Duration::from_secs(3);
/// Pause before restarting a session the recognizer ended on its own.
const RESTART_DELAY: Duration = Duration::from_millis(250);
/// How often a running backend re-checks stop/mute when nothing wakes it.
pub(crate) const CONTROL_POLL: Duration = Duration::from_millis(100);

/// Control word shared between the engine API and the worker/backend.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Control {
    /// Bumped on every mute/stop change so waiters notice changes without polling flags.
    pub seq: u64,
    pub muted: bool,
    pub stop: bool,
}

/// Worker ownership evidence. A timeout is not a successful stop. A joined
/// panic means the worker exited, but normal backend cleanup was not proved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceStopReceipt {
    NotSpawned,
    Joined,
    TimedOut,
    InProgress,
    WorkerPanicked,
}
impl VoiceStopReceipt {
    /// Confirms normal worker completion and backend destruction (or no spawn).
    /// This does not independently query the OS microphone privacy indicator.
    pub fn verified_released(self) -> bool {
        matches!(self, Self::NotSpawned | Self::Joined)
    }
}
enum WorkerSlot {
    NeverStarted,
    Running(JoinHandle<()>),
    Joined,
    Panicked,
}

/// State shared by the public engine handle, the worker thread and recognizer callbacks.
pub(crate) struct Inner {
    status: Mutex<VoiceStatus>,
    events: broadcast::Sender<VoiceEvent>,
    control: Mutex<Control>,
    signal: Condvar,
    muted: AtomicBool,
    stopped: AtomicBool,
    worker: Mutex<WorkerSlot>,
    prefs: Mutex<VoicePrefs>,
    wake_armed_until: Mutex<Option<Instant>>,
}

impl Inner {
    fn new() -> Self {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            status: Mutex::new(VoiceStatus {
                state: VoiceState::Starting,
                detail: "Starting voice control...".to_string(),
                last_phrase: None,
                last_phrase_seq: 0,
                last_command: None,
                last_command_at: None,
                input_level: 0.0,
                engine: crate::ENGINE_NAME.to_string(),
                partial_phrase: None,
                wake_enabled: true,
                wake_word: crate::parser::DEFAULT_WAKE_WORD.to_string(),
                phrase_window_ms: crate::types::DEFAULT_PHRASE_WINDOW_MS,
                wake_armed: false,
                wake_armed_remaining_ms: 0,
            }),
            events,
            control: Mutex::new(Control::default()),
            signal: Condvar::new(),
            muted: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            worker: Mutex::new(WorkerSlot::NeverStarted),
            prefs: Mutex::new(VoicePrefs::default()),
            wake_armed_until: Mutex::new(None),
        }
    }

    fn lock_status(&self) -> MutexGuard<'_, VoiceStatus> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_prefs(&self) -> MutexGuard<'_, VoicePrefs> {
        self.prefs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn lock_wake(&self) -> MutexGuard<'_, Option<Instant>> {
        self.wake_armed_until.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn prefs(&self) -> VoicePrefs {
        self.lock_prefs().clone()
    }

    pub(crate) fn wake_word_matches(&self, compiled: &str) -> bool {
        self.lock_prefs().wake_word == compiled
    }

    /// Applies sanitized options live. Changing any option drops a pending armed phrase window.
    pub(crate) fn set_prefs(&self, prefs: VoicePrefs) -> VoicePrefs {
        let prefs = prefs.sanitized();
        let mut current = self.lock_prefs();
        if *current != prefs {
            let wake_changed = current.wake_word != prefs.wake_word;
            *current = prefs.clone();
            drop(current);
            self.disarm();
            if wake_changed {
                // Native fixed-grammar backends compare their compiled wake word
                // and recycle themselves. A generic recognizer can apply the gate
                // in place; do not consume mute/stop generations for preference edits.
                self.wake();
            }
        }
        prefs
    }

    pub(crate) fn disarm(&self) {
        *self.lock_wake() = None;
    }

    fn armed_remaining(&self, now: Instant) -> Option<Duration> {
        let mut armed = self.lock_wake();
        match *armed {
            Some(deadline) if deadline > now => Some(deadline - now),
            Some(_) => {
                *armed = None;
                None
            }
            None => None,
        }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub(crate) fn is_muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }

    fn status(&self) -> VoiceStatus {
        let mut st = self.lock_status().clone();
        let prefs = self.prefs();
        let remaining = self
            .armed_remaining(Instant::now())
            .filter(|_| st.state == VoiceState::Listening);
        st.wake_enabled = prefs.wake_enabled;
        st.wake_word = prefs.wake_word;
        st.phrase_window_ms = prefs.phrase_window_ms;
        st.wake_armed = remaining.is_some();
        st.wake_armed_remaining_ms = remaining.map_or(0, |d| d.as_millis() as u64);
        st
    }

    pub(crate) fn set_state(&self, state: VoiceState, detail: impl Into<String>) {
        if state != VoiceState::Listening {
            self.disarm();
        }
        let mut st = self.lock_status();
        // A worker returning late may not overwrite pending-stop status.
        if self.is_stopped() {
            return;
        }
        st.state = state;
        st.detail = detail.into();
        if state != VoiceState::Listening {
            st.input_level = 0.0;
            st.partial_phrase = None;
        }
    }

    /// Marks the engine as actively listening with the given engine identifier and detail line.
    pub(crate) fn set_listening(&self, engine: &str, detail: impl Into<String>) {
        self.disarm();
        let mut st = self.lock_status();
        if self.is_stopped() || self.is_muted() {
            return;
        }
        st.state = VoiceState::Listening;
        st.detail = detail.into();
        st.engine = engine.to_string();
        st.input_level = 0.0;
        st.partial_phrase = None;
    }

    pub(crate) fn input_warning(&self, warning: &str) {
        let mut st = self.lock_status();
        if !self.is_stopped() && !self.is_muted() && st.state == VoiceState::Listening {
            if let Some(index) = st.detail.find("\nInput check: ") {
                st.detail.truncate(index);
            }
            if !warning.is_empty() {
                st.detail.push_str("\nInput check: ");
                st.detail.push_str(warning);
            }
        }
    }

    /// Wakes every waiter on the control condvar (used by recognizer Completed handlers).
    pub(crate) fn wake(&self) {
        drop(self.lock_control());
        self.signal.notify_all();
    }

    pub(crate) fn control(&self) -> Control {
        *self.lock_control()
    }

    /// Blocks until the control sequence moves past `seen_seq` or `timeout` elapses.
    pub(crate) fn wait_control(&self, seen_seq: u64, timeout: Duration) -> Control {
        let guard = self.lock_control();
        if guard.seq != seen_seq {
            return *guard;
        }
        let (guard, _) = self.signal.wait_timeout(guard, timeout).unwrap_or_else(|e| e.into_inner());
        *guard
    }

    fn bump_control(&self, update: impl FnOnce(&mut Control)) {
        let mut ctl = self.lock_control();
        update(&mut ctl);
        ctl.seq = ctl.seq.wrapping_add(1);
        drop(ctl);
        self.signal.notify_all();
    }

    /// Live (not yet finalized) recognition hypothesis.
    pub(crate) fn on_partial(&self, text: &str) {
        if self.is_muted() || self.is_stopped() {
            return;
        }
        let text = text.trim();
        let mut st = self.lock_status();
        if self.is_stopped() || self.is_muted() {
            return;
        }
        if text.is_empty() {
            st.partial_phrase = None;
        } else {
            st.partial_phrase = Some(text.to_string());
        }
    }

    /// Normalized input level, estimated from speech state for WinRT dictation.
    pub(crate) fn on_level(&self, level: f32) {
        if self.is_muted() || self.is_stopped() {
            return;
        }
        let level = level.clamp(0.0, 1.0);
        let mut st = self.lock_status();
        if self.is_stopped() || self.is_muted() {
            return;
        }
        st.input_level = level;
    }

    /// A recognizer's credible alternate disagrees with the primary phrase only if
    /// our existing parser would interpret their intents differently. Do not replace
    /// the primary text or use an alternate as a command.
    pub(crate) fn alternative_conflicts(&self, primary: &str, alternate: &str) -> bool {
        let prefs = self.prefs();
        if !prefs.wake_enabled {
            return parse_command(primary) != parse_command(alternate);
        }
        let a = parse_wake_phrase(primary, &prefs.wake_word);
        let b = parse_wake_phrase(alternate, &prefs.wake_word);
        match (&a, &b) {
            (WakePhrase::NoWake, WakePhrase::NoWake) =>
                parse_command(primary) != parse_command(alternate),
            _ => a != b,
        }
    }

    /// The backend finalized an uncertain phrase. Keep the verbatim primary result
    /// for feedback, never invoke the parser or dispatch a command, and consume any
    /// existing wake window so the next unrelated phrase cannot accidentally run.
    pub(crate) fn on_untrusted_result(&self, text: &str, reason: &'static str) {
        if self.is_stopped() || self.is_muted() { return; }
        self.disarm();
        let mut st = self.lock_status();
        if self.is_stopped() || self.is_muted() { return; }
        st.partial_phrase = None;
        st.input_level = 0.0;
        let text = text.trim();
        if !text.is_empty() {
            st.last_phrase = Some(text.to_owned());
            st.last_phrase_seq = st.last_phrase_seq.wrapping_add(1);
        }
        recognition_note(&mut st.detail, Some(reason));
    }

    /// Handles a finalized phrase: applies the wake gate, updates status and emits a command event
    /// only for an accepted command.
    pub(crate) fn on_result(&self, text: &str) {
        if self.is_muted() || self.is_stopped() {
            return;
        }
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let prefs = self.prefs();
        let now = Instant::now();
        let mut wake_only = false;
        let command = if !prefs.wake_enabled {
            self.disarm();
            parse_command(text)
        } else {
            match parse_wake_phrase(text, &prefs.wake_word) {
                WakePhrase::Command(command) => {
                    self.disarm();
                    Some(command)
                }
                WakePhrase::WakeOnly => {
                    *self.lock_wake() = Some(now + prefs.phrase_window());
                    wake_only = true;
                    None
                }
                WakePhrase::Unparsed => {
                    self.disarm();
                    None
                }
                WakePhrase::NoWake => {
                    let was_armed = self.armed_remaining(now).is_some();
                    // A follow-up phrase spends the wake whether or not it names a command.
                    self.disarm();
                    if was_armed { parse_command(text) } else { None }
                }
            }
        };
        let label = command.as_ref().map(command_label);
        {
            let mut st = self.lock_status();
            if self.is_stopped() || self.is_muted() {
                return;
            }
            st.last_phrase = Some(text.to_string());
            st.last_phrase_seq = st.last_phrase_seq.wrapping_add(1);
            st.partial_phrase = None;
            st.input_level = 0.0;
            recognition_note(&mut st.detail, None);
            if let Some(label) = &label {
                st.last_command = Some(label.clone());
                st.last_command_at = Some(SystemTime::now());
            }
        }
        if let Some(command) = command {
            if self.is_stopped() || self.is_muted() {
                return;
            }
            tracing::info!(phrase = text, command = %command_label(&command), "voice command recognized");
            let _ = self.events.send(VoiceEvent {
                command: command.clone(),
                phrase: text.to_string(),
            });
            if matches!(command, VoiceCommand::Mute) {
                self.mute();
            }
        } else if wake_only {
            tracing::debug!(phrase = text, "voice wake word heard; waiting for a command");
        } else {
            tracing::debug!(phrase = text, "voice phrase ignored (no command after wake word)");
        }
    }

    fn mute(&self) {
        if self.is_stopped() {
            return;
        }
        if self.muted.swap(true, Ordering::SeqCst) {
            return;
        }
        self.disarm();
        self.bump_control(|c| c.muted = true);
        let mut st = self.lock_status();
        if !self.is_stopped() && st.state != VoiceState::Off {
            st.state = VoiceState::Muted;
            st.detail = "Mute requested; waiting for microphone release.".to_string();
            st.input_level = 0.0;
            st.partial_phrase = None;
        }
    }

    fn unmute(&self) {
        if self.is_stopped() {
            return;
        }
        if !self.muted.swap(false, Ordering::SeqCst) {
            return;
        }
        self.bump_control(|c| c.muted = false);
        let mut st = self.lock_status();
        if !self.is_stopped() && st.state == VoiceState::Muted {
            st.state = VoiceState::Starting;
            st.detail = "Resuming voice control...".to_string();
        }
    }

    fn stop_checked(&self, timeout: Duration) -> VoiceStopReceipt {
        self.stopped.store(true, Ordering::SeqCst);
        self.muted.store(true, Ordering::SeqCst);
        self.bump_control(|c| {
            c.stop = true;
            c.muted = true;
        });
        // Preserve the handle across timeouts and serialize ownership of join.
        // A concurrent caller must not publish Off just because another is waiting.
        let mut worker = match self.worker.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return VoiceStopReceipt::InProgress,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
        };
        match &*worker {
            WorkerSlot::NeverStarted => {
                self.finish_stop();
                return VoiceStopReceipt::NotSpawned;
            }
            WorkerSlot::Joined => {
                self.finish_stop();
                return VoiceStopReceipt::Joined;
            }
            WorkerSlot::Panicked => {
                self.stop_unconfirmed(
                    "Voice worker panicked; microphone cleanup was not confirmed.",
                );
                return VoiceStopReceipt::WorkerPanicked;
            }
            WorkerSlot::Running(_) => {}
        }
        self.stop_unconfirmed("Voice stop requested; waiting for worker and microphone release.");
        let start = Instant::now();
        loop {
            let WorkerSlot::Running(handle) = &*worker else {
                unreachable!()
            };
            if handle.is_finished() {
                break;
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                self.stop_unconfirmed("Voice stop timed out; microphone release is unconfirmed. Retry Stop before reopening.");
                return VoiceStopReceipt::TimedOut;
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
        let WorkerSlot::Running(handle) = std::mem::replace(&mut *worker, WorkerSlot::Panicked)
        else {
            unreachable!()
        };
        match handle.join() {
            Ok(()) => {
                *worker = WorkerSlot::Joined;
                self.finish_stop();
                VoiceStopReceipt::Joined
            }
            Err(_) => {
                self.stop_unconfirmed(
                    "Voice worker panicked; microphone cleanup was not confirmed.",
                );
                VoiceStopReceipt::WorkerPanicked
            }
        }
    }

    fn stop_unconfirmed(&self, detail: &str) {
        let mut st = self.lock_status();
        st.state = VoiceState::Error;
        st.detail = detail.into();
        st.input_level = 0.0;
        st.partial_phrase = None;
    }

    fn finish_stop(&self) {
        let mut st = self.lock_status();
        st.state = VoiceState::Off;
        st.detail = "Voice control is off.".to_string();
        st.input_level = 0.0;
        st.partial_phrase = None;
    }
}

/// Outcome of one recognizer session, as seen by the worker loop.
pub(crate) enum SessionOutcome {
    /// Engine stop was requested; the backend released the recognizer and microphone.
    Stopped,
    /// Mute was requested; the backend released the recognizer and microphone.
    Muted,
    /// The recognizer ended the session on its own (for example a silence timeout).
    Ended,
    /// The session could not run; `state`/`detail` explain why and it is retried after a back-off.
    Failed { state: VoiceState, detail: String },
}

/// A recognizer backend driven by the voice worker thread.
pub(crate) trait Backend: Send {
    /// Runs one continuous listening session until stop/mute is requested or the session ends.
    /// Must return promptly once `inner.is_stopped()` or `inner.is_muted()` becomes true.
    fn run(&mut self, inner: &Arc<Inner>) -> SessionOutcome;
}

fn wait_interruptible(inner: &Inner, duration: Duration) {
    let mut ctl = inner.control();
    let deadline = Instant::now() + duration;
    while !ctl.stop && !ctl.muted {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        ctl = inner.wait_control(ctl.seq, (deadline - now).min(CONTROL_POLL));
    }
}

fn worker_loop(inner: Arc<Inner>, mut backend: Box<dyn Backend>) {
    let mut quiet_retry = false;
    while !inner.is_stopped() {
        if inner.is_muted() {
            inner.set_state(VoiceState::Muted, "Muted. Microphone released.");
            let mut ctl = inner.control();
            while ctl.muted && !ctl.stop {
                ctl = inner.wait_control(ctl.seq, Duration::from_millis(250));
            }
            quiet_retry = false;
            continue;
        }
        if !quiet_retry {
            inner.set_state(VoiceState::Starting, "Starting voice recognition...");
        }
        match backend.run(&inner) {
            SessionOutcome::Stopped => break,
            SessionOutcome::Muted => quiet_retry = false,
            SessionOutcome::Ended => {
                quiet_retry = false;
                if inner.is_stopped() {
                    break;
                }
                if inner.is_muted() {
                    continue;
                }
                inner.set_state(VoiceState::Starting, "Restarting listening...");
                wait_interruptible(&inner, RESTART_DELAY);
            }
            SessionOutcome::Failed { state, detail } => {
                if inner.is_stopped() {
                    break;
                }
                if inner.is_muted() {
                    quiet_retry = false;
                    continue;
                }
                inner.set_state(state, detail);
                let seen = inner.control().seq;
                let ctl = inner.wait_control(seen, ERROR_BACKOFF);
                if ctl.stop {
                    break;
                }
                // Keep showing the failure while silently retrying; a user toggle shows progress again.
                quiet_retry = ctl.seq == seen && !ctl.muted;
            }
        }
    }
    // Backend destruction is part of worker cleanup. Only the owner, after a
    // successful JoinHandle::join, may publish the confirmed Off state.
    drop(backend);
    if !inner.is_stopped() {
        inner.set_state(
            VoiceState::Error,
            "Voice worker exited; stop or restart explicitly to confirm release.",
        );
    }
}

/// Hands-free voice control engine.
///
/// `start()` spawns one worker thread that owns the recognizer; every method is non-blocking
/// except `stop`/`Drop`, which wait at most a few seconds for the worker to release the microphone.
pub struct VoiceEngine {
    inner: Arc<Inner>,
}

impl VoiceEngine {
    /// Starts voice control on a dedicated worker thread and returns immediately.
    pub fn start() -> VoiceEngine {
        Self::start_with_dictation(false)
    }

    pub fn start_with_dictation(online: bool) -> VoiceEngine {
        Self::start_with_device(online, None)
    }

    /// Starts voice control using a specific SAPI audio input token id, or the Windows default
    /// microphone when `device_id` is `None`.
    pub fn start_with_device(online: bool, device_id: Option<String>) -> VoiceEngine {
        VoiceEngine::start_with(move || platform_backend(online, device_id))
    }

    pub(crate) fn start_with<F>(make_backend: F) -> VoiceEngine
    where
        F: FnOnce() -> Box<dyn Backend> + Send + 'static,
    {
        let inner = Arc::new(Inner::new());
        let worker_inner = Arc::clone(&inner);
        let spawned = thread::Builder::new()
            .name("Puffco-voice".to_string())
            .spawn(move || worker_loop(worker_inner, make_backend()));
        match spawned {
            Ok(handle) => {
                *inner.worker.lock().unwrap_or_else(|e| e.into_inner()) =
                    WorkerSlot::Running(handle)
            }
            Err(error) => inner.set_state(
                VoiceState::Error,
                format!("Could not start the voice worker thread: {error}"),
            ),
        }
        VoiceEngine { inner }
    }

    /// Stop request with an explicit worker-join receipt. On timeout retain this
    /// engine and retry; do not create a replacement recognizer yet.
    pub fn stop_checked(&self) -> VoiceStopReceipt {
        self.inner.stop_checked(STOP_JOIN_TIMEOUT)
    }

    /// Compatibility wrapper. Check `stop_checked()` before opening a replacement
    /// recognizer: `stop()` alone cannot promise capture resources were released.
    pub fn stop(&self) {
        let receipt = self.stop_checked();
        if !receipt.verified_released() {
            tracing::warn!(?receipt, "voice stop remains unconfirmed");
        }
    }

    /// Mutes (`true`) or unmutes (`false`).
    ///
    /// Muting requests the worker release the microphone asynchronously; only
    /// the worker's completed-session state confirms it. Unmuting restarts it.
    /// Saying "mute" does the same as `set_muted(true)` after the [`VoiceCommand::Mute`] event is sent.
    pub fn set_muted(&self, muted: bool) {
        if muted {
            self.inner.mute();
        } else {
            self.inner.unmute();
        }
    }

    /// Whether the engine is currently muted.
    pub fn is_muted(&self) -> bool {
        self.inner.is_muted() || self.inner.is_stopped()
    }

    /// Current voice options.
    pub fn prefs(&self) -> VoicePrefs {
        self.inner.prefs()
    }

    /// Applies voice options live (no recognizer restart). Returns the sanitized applied options.
    /// Changing an option clears any armed wake-only phrase window.
    pub fn set_prefs(&self, prefs: VoicePrefs) -> VoicePrefs {
        self.inner.set_prefs(prefs)
    }
    /// Subscribes to accepted voice commands.
    ///
    /// Uses a tokio broadcast channel: multiple subscribers each get every command, and a slow
    /// subscriber sees `RecvError::Lagged` instead of blocking the recognizer. Commands are dropped
    /// when nobody is subscribed, but [`VoiceEngine::status`] still records the last command.
    pub fn subscribe_commands(&self) -> broadcast::Receiver<VoiceEvent> {
        self.inner.events.subscribe()
    }

    /// Cheap snapshot for UI polling.
    pub fn status(&self) -> VoiceStatus {
        self.inner.status()
    }
}

impl Drop for VoiceEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
struct OwnedMicrophoneBackend {
    // Drop the native backend before releasing exclusive process ownership.
    backend: Box<dyn Backend>,
    lease: Option<crate::capture_owner::CaptureLease<'static>>,
}
#[cfg(windows)]
impl Backend for OwnedMicrophoneBackend {
    fn run(&mut self, inner: &Arc<Inner>) -> SessionOutcome {
        if self.lease.is_none() {
            self.lease = crate::capture_owner::MIC_OWNER.acquire();
        }
        if self.lease.is_none() {
            return SessionOutcome::Failed {
                state: VoiceState::Error,
                detail: "Local recording owns the microphone. Stop recording before using Windows recognition.".into(),
            };
        }
        self.backend.run(inner)
    }
}
#[cfg(windows)]
fn platform_backend(online: bool, device_id: Option<String>) -> Box<dyn Backend> {
    let backend: Box<dyn Backend> = if online && device_id.is_none() {
        // WinRT follows the Windows default microphone.
        Box::new(crate::winrt::WindowsBackend::new(true))
    } else {
        Box::new(crate::sapi::SapiBackend::new(online, device_id))
    };
    // The lease stays alive even during mute and is released only once the
    // recognition worker drops its backend, not when UI requests a stop.
    Box::new(OwnedMicrophoneBackend { backend, lease: None })
}

#[cfg(not(windows))]
fn platform_backend(_: bool, _: Option<String>) -> Box<dyn Backend> {
    Box::new(UnsupportedBackend)
}

#[cfg(not(windows))]
struct UnsupportedBackend;

#[cfg(not(windows))]
impl Backend for UnsupportedBackend {
    fn run(&mut self, _inner: &Arc<Inner>) -> SessionOutcome {
        SessionOutcome::Failed {
            state: VoiceState::Unsupported,
            detail: "Voice control uses Windows speech recognition and is only available on Windows.".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};

    const MOCK_ENGINE: &str = "Mock recognizer";

    enum MockMsg {
        Phrase(String),
        Partial(String),
        Level(f32),
        EndSession,
    }

    struct MockBackend {
        rx: Receiver<MockMsg>,
        runs: Arc<AtomicUsize>,
        fail_first: bool,
    }

    impl Backend for MockBackend {
        fn run(&mut self, inner: &Arc<Inner>) -> SessionOutcome {
            let run_index = self.runs.fetch_add(1, Ordering::SeqCst);
            if inner.is_stopped() {
                return SessionOutcome::Stopped;
            }
            if inner.is_muted() {
                return SessionOutcome::Muted;
            }
            if self.fail_first && run_index == 0 {
                return SessionOutcome::Failed { state: VoiceState::Unsupported, detail: "mock backend unavailable".to_string() };
            }
            inner.set_listening(MOCK_ENGINE, "Mock recognizer listening");
            let session_seq = inner.control().seq;
            loop {
                if inner.is_stopped() {
                    return SessionOutcome::Stopped;
                }
                if inner.is_muted() {
                    return SessionOutcome::Muted;
                }
                // A mute that was already undone still recycles the session, so unmute always restarts it.
                if inner.control().seq != session_seq {
                    return SessionOutcome::Muted;
                }
                match self.rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(MockMsg::Phrase(text)) => inner.on_result(&text),
                    Ok(MockMsg::Partial(text)) => inner.on_partial(&text),
                    Ok(MockMsg::Level(level)) => inner.on_level(level),
                    Ok(MockMsg::EndSession) => return SessionOutcome::Ended,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return SessionOutcome::Stopped,
                }
            }
        }
    }

    struct Mock {
        engine: VoiceEngine,
        tx: Sender<MockMsg>,
        runs: Arc<AtomicUsize>,
    }

    impl Mock {
        fn start(fail_first: bool) -> Self {
            let (tx, rx) = mpsc::channel();
            let runs = Arc::new(AtomicUsize::new(0));
            let runs_for_backend = Arc::clone(&runs);
            let engine = VoiceEngine::start_with(move || Box::new(MockBackend { rx, runs: runs_for_backend, fail_first }));
            Mock { engine, tx, runs }
        }

        fn send(&self, msg: MockMsg) {
            let _ = self.tx.send(msg);
        }

        fn phrase(&self, text: &str) {
            self.send(MockMsg::Phrase(text.to_string()));
        }

        fn wait_state(&self, want: VoiceState) -> VoiceStatus {
            wait_for(Duration::from_secs(2), || {
                let st = self.engine.status();
                (st.state == want).then_some(st)
            })
            .unwrap_or_else(|| panic!("state {:?} not reached; current: {:?}", want, self.engine.status()))
        }
    }

    fn wait_for<T>(timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(value) = probe() {
                return Some(value);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn next_event(rx: &mut broadcast::Receiver<VoiceEvent>, timeout: Duration) -> Option<VoiceEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            match rx.try_recv() {
                Ok(event) => return Some(event),
                Err(broadcast::error::TryRecvError::Empty) => {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(broadcast::error::TryRecvError::Closed) => return None,
            }
        }
    }

    #[test]
    fn engine_is_send_sync_and_starts_listening() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<VoiceEngine>();
        assert_send_sync::<VoiceStatus>();
        assert_send_sync::<VoiceEvent>();

        let mock = Mock::start(false);
        let st = mock.wait_state(VoiceState::Listening);
        assert_eq!(st.detail, "Mock recognizer listening");
        assert_eq!(st.engine, MOCK_ENGINE);
        assert_eq!(st.input_level, 0.0);
        assert_eq!(mock.runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dispatches_commands_and_updates_status() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        mock.phrase("Puffco, add ten degrees!");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("command event");
        assert_eq!(
            event,
            VoiceEvent { command: VoiceCommand::AddTemp(10.0), phrase: "Puffco, add ten degrees!".to_string() }
        );
        let st = mock.engine.status();
        assert_eq!(st.state, VoiceState::Listening);
        assert_eq!(st.last_phrase.as_deref(), Some("Puffco, add ten degrees!"));
        assert_eq!(st.last_command.as_deref(), Some("Add 10 F"));
        assert!(st.last_command_at.is_some());
        assert_eq!(st.partial_phrase, None);
    }

    #[test]
    fn ignored_phrases_do_not_emit_events() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        mock.phrase("stop the music");
        wait_for(Duration::from_secs(2), || {
            (mock.engine.status().last_phrase.as_deref() == Some("stop the music")).then_some(())
        })
        .expect("phrase recorded");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());
        let st = mock.engine.status();
        assert_eq!(st.last_command, None);
        assert!(st.last_command_at.is_none());
        assert_eq!(st.state, VoiceState::Listening);
    }

    #[test]
    fn partial_hypothesis_and_level_are_reported() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);

        mock.send(MockMsg::Partial("add ten".to_string()));
        wait_for(Duration::from_secs(2), || (mock.engine.status().partial_phrase.as_deref() == Some("add ten")).then_some(())).expect("partial");
        assert_eq!(mock.engine.status().input_level, 0.0);

        mock.send(MockMsg::Level(0.2));
        wait_for(Duration::from_secs(2), || (mock.engine.status().input_level == 0.2).then_some(())).expect("measured level");
        mock.phrase("Puffco boost");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("Puffco boost")).then_some(())).expect("result");
        let st = mock.engine.status();
        assert_eq!(st.partial_phrase, None);
        assert_eq!(st.input_level, 0.0);
        assert_eq!(st.last_command.as_deref(), Some("Boost"));
    }

    #[test]
    fn spoken_mute_mutes_and_unmute_restarts() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        mock.phrase("Puffco mute");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("mute event");
        assert_eq!(event.command, VoiceCommand::Mute);
        let st = mock.wait_state(VoiceState::Muted);
        assert!(mock.engine.is_muted());
        assert!(st.detail.to_lowercase().contains("muted"));
        assert_eq!(st.input_level, 0.0);
        assert_eq!(mock.runs.load(Ordering::SeqCst), 1);

        // While muted the worker does not start new sessions and late phrases are ignored.
        mock.phrase("boost");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());
        assert_eq!(mock.runs.load(Ordering::SeqCst), 1);

        mock.engine.set_muted(false);
        mock.wait_state(VoiceState::Listening);
        assert!(!mock.engine.is_muted());
        assert_eq!(mock.runs.load(Ordering::SeqCst), 2);

        mock.phrase("boost");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none(), "wake word is still required after unmute");
        mock.phrase("Puffco boost");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("boost after unmute");
        assert_eq!(event.command, VoiceCommand::Boost);
    }

    #[test]
    fn set_muted_releases_and_restores() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);

        mock.engine.set_muted(true);
        let st = mock.wait_state(VoiceState::Muted);
        assert!(mock.engine.is_muted());
        assert_eq!(st.input_level, 0.0);

        // Idempotent: a second mute does not disturb status.
        mock.engine.set_muted(true);
        assert_eq!(mock.engine.status().state, VoiceState::Muted);

        mock.engine.set_muted(false);
        mock.wait_state(VoiceState::Listening);
        assert!(!mock.engine.is_muted());
        assert_eq!(mock.runs.load(Ordering::SeqCst), 2);

        // Unmuting while already listening is a no-op.
        mock.engine.set_muted(false);
        thread::sleep(Duration::from_millis(30));
        assert_eq!(mock.engine.status().state, VoiceState::Listening);
        assert_eq!(mock.runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn stop_turns_engine_off_and_is_idempotent() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        mock.engine.stop();
        let st = mock.engine.status();
        assert_eq!(st.state, VoiceState::Off);
        assert!(!st.detail.is_empty());
        assert_eq!(st.input_level, 0.0);
        assert_eq!(st.partial_phrase, None);
        assert!(mock.engine.inner.is_stopped());
        assert!(mock.runs.load(Ordering::SeqCst) == 1);

        mock.engine.stop();
        assert_eq!(mock.engine.status().state, VoiceState::Off);

        mock.phrase("boost");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());
    }

    #[test]
    fn drop_stops_worker_and_turns_engine_off() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let inner = Arc::clone(&mock.engine.inner);
        let Mock { engine, tx: _keep_alive, runs: _runs } = mock;
        drop(engine);
        assert!(inner.is_stopped());
        assert_eq!(inner.status().state, VoiceState::Off);
    }

    #[test]
    fn checked_stop_retains_slow_worker_and_never_reports_off_before_join() {
        struct GatedBackend {
            release: std::sync::mpsc::Receiver<()>,
            entered: std::sync::mpsc::Sender<()>,
        }
        impl Backend for GatedBackend {
            fn run(&mut self, inner: &Arc<Inner>) -> SessionOutcome {
                inner.set_listening("fake gated", "fixture");
                self.entered.send(()).unwrap();
                self.release.recv().unwrap();
                // Deliberate late backend callback must not resurrect listening.
                inner.set_listening("late", "must not overwrite stop");
                SessionOutcome::Stopped
            }
        }
        let (release_tx, release) = std::sync::mpsc::channel();
        let (entered, entered_rx) = std::sync::mpsc::channel();
        let engine = VoiceEngine::start_with(move || Box::new(GatedBackend { release, entered }));
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(
            engine.inner.stop_checked(Duration::from_millis(5)),
            VoiceStopReceipt::TimedOut
        );
        assert_eq!(engine.status().state, VoiceState::Error);
        assert!(engine.status().detail.contains("unconfirmed"));
        assert!(matches!(
            &*engine.inner.worker.lock().unwrap(),
            WorkerSlot::Running(_)
        ));
        engine.set_muted(false);
        assert!(engine.is_muted());
        release_tx.send(()).unwrap();
        assert_eq!(
            engine.inner.stop_checked(Duration::from_secs(1)),
            VoiceStopReceipt::Joined
        );
        assert_eq!(engine.status().state, VoiceState::Off);
        assert_eq!(engine.stop_checked(), VoiceStopReceipt::Joined);
    }
    #[test]
    fn concurrent_stop_is_unconfirmed_and_panicked_worker_does_not_claim_release() {
        struct GatedPanic {
            release: std::sync::mpsc::Receiver<()>,
            entered: std::sync::mpsc::Sender<()>,
        }
        impl Backend for GatedPanic {
            fn run(&mut self, inner: &Arc<Inner>) -> SessionOutcome {
                inner.set_listening("fake panic", "fixture");
                self.entered.send(()).unwrap();
                self.release.recv().unwrap();
                panic!("mock panic");
            }
        }
        let (release_tx, release) = std::sync::mpsc::channel();
        let (entered, entered_rx) = std::sync::mpsc::channel();
        let engine = VoiceEngine::start_with(move || Box::new(GatedPanic { release, entered }));
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let guard = engine.inner.worker.lock().unwrap();
        assert_eq!(
            engine.inner.stop_checked(Duration::from_millis(1)),
            VoiceStopReceipt::InProgress
        );
        assert_ne!(engine.status().state, VoiceState::Off);
        drop(guard);
        release_tx.send(()).unwrap();
        assert_eq!(
            engine.inner.stop_checked(Duration::from_secs(1)),
            VoiceStopReceipt::WorkerPanicked
        );
        assert_eq!(engine.status().state, VoiceState::Error);
        assert!(!engine.stop_checked().verified_released());
    }
    #[test]
    fn backend_destructor_must_finish_before_off_or_released_receipt() {
        struct DropGate {
            entered: std::sync::mpsc::Sender<()>,
            dropping: std::sync::mpsc::Sender<()>,
            release: std::sync::mpsc::Receiver<()>,
        }
        impl Backend for DropGate {
            fn run(&mut self,inner:&Arc<Inner>)->SessionOutcome {
                inner.set_listening("fake drop gate","fixture");
                self.entered.send(()).unwrap();
                while !inner.is_stopped(){thread::sleep(Duration::from_millis(1));}
                SessionOutcome::Stopped
            }
        }
        impl Drop for DropGate {
            fn drop(&mut self){self.dropping.send(()).unwrap();self.release.recv().unwrap();}
        }
        let(entered,entered_rx)=std::sync::mpsc::channel();
        let(dropping,dropping_rx)=std::sync::mpsc::channel();
        let(release_tx,release)=std::sync::mpsc::channel();
        let engine=VoiceEngine::start_with(move||Box::new(DropGate{entered,dropping,release}));
        entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(engine.inner.stop_checked(Duration::from_millis(30)),VoiceStopReceipt::TimedOut);
        dropping_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_ne!(engine.status().state,VoiceState::Off);
        release_tx.send(()).unwrap();
        assert_eq!(engine.inner.stop_checked(Duration::from_secs(1)),VoiceStopReceipt::Joined);
        assert_eq!(engine.status().state,VoiceState::Off);
    }

    #[test]
    fn not_spawned_stop_is_verified() {
        let engine = VoiceEngine {
            inner: Arc::new(Inner::new()),
        };
        assert_eq!(engine.stop_checked(), VoiceStopReceipt::NotSpawned);
        assert_eq!(engine.status().state, VoiceState::Off);
    }

    #[test]
    fn multiple_subscribers_get_every_command() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut first = mock.engine.subscribe_commands();
        let mut second = mock.engine.subscribe_commands();

        mock.phrase("Puffco boost");
        mock.phrase("Puffco lantern rainbow");

        for rx in [&mut first, &mut second] {
            let one = next_event(rx, Duration::from_secs(2)).expect("first event");
            let two = next_event(rx, Duration::from_secs(2)).expect("second event");
            assert_eq!(one.command, VoiceCommand::Boost);
            assert_eq!(two, VoiceEvent { command: VoiceCommand::LanternSelect("rainbow".to_string()), phrase: "Puffco lantern rainbow".to_string() });
        }
        let st = mock.engine.status();
        assert_eq!(st.last_command.as_deref(), Some("Lantern: rainbow"));
        assert_eq!(st.last_phrase.as_deref(), Some("Puffco lantern rainbow"));
    }

    #[test]
    fn ended_session_restarts_automatically() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        mock.send(MockMsg::EndSession);
        wait_for(Duration::from_secs(3), || {
            (mock.runs.load(Ordering::SeqCst) == 2 && mock.engine.status().state == VoiceState::Listening).then_some(())
        })
        .expect("session restarted");
        assert_eq!(mock.engine.status().detail, "Mock recognizer listening");

        mock.phrase("Puffco scan");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("event after restart");
        assert_eq!(event.command, VoiceCommand::Scan);
    }

    #[test]
    fn failed_backend_reports_state_then_retries() {
        let mock = Mock::start(true);
        let st = mock.wait_state(VoiceState::Unsupported);
        assert_eq!(st.detail, "mock backend unavailable");
        assert_eq!(mock.runs.load(Ordering::SeqCst), 1);

        let st = wait_for(Duration::from_secs(5), || {
            let st = mock.engine.status();
            (st.state == VoiceState::Listening).then_some(st)
        })
        .expect("retry reached listening");
        assert_eq!(st.engine, MOCK_ENGINE);
        assert_eq!(mock.runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn speech_without_wake_word_never_emits_commands() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        for phrase in ["boost", "stop", "start session", "mute", "lantern rainbow", "open dashboard"] {
            mock.phrase(phrase);
            wait_for(Duration::from_secs(2), || {
                (mock.engine.status().last_phrase.as_deref() == Some(phrase)).then_some(())
            })
            .unwrap_or_else(|| panic!("phrase recorded: {phrase}"));
        }
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());
        let st = mock.engine.status();
        assert_eq!(st.last_command, None);
        assert!(!st.wake_armed);
        assert!(st.wake_enabled);
        assert_eq!(st.wake_word, "puffco");
        assert_eq!(st.phrase_window_ms, 4_000);
        assert_eq!(st.state, VoiceState::Listening);

        mock.phrase("Puffco, boost");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("addressed command");
        assert_eq!(event, VoiceEvent { command: VoiceCommand::Boost, phrase: "Puffco, boost".into() });
        assert_eq!(mock.engine.status().last_command.as_deref(), Some("Boost"));
    }

    #[test]
    fn wake_only_arms_the_next_phrase_within_the_window() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();
        assert_eq!(mock.engine.status().wake_armed_remaining_ms, 0);

        mock.phrase("Puffco");
        let st = wait_for(Duration::from_secs(2), || {
            let st = mock.engine.status();
            st.wake_armed.then_some(st)
        })
        .expect("wake word armed");
        assert_eq!(st.last_phrase.as_deref(), Some("Puffco"));
        assert_eq!(st.last_command, None);
        assert!(st.wake_armed_remaining_ms > 0 && st.wake_armed_remaining_ms <= 4_000);
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());

        // The follow-up phrase needs no second wake word and spends the armed window.
        mock.phrase("boost");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("armed follow-up command");
        assert_eq!(event, VoiceEvent { command: VoiceCommand::Boost, phrase: "boost".into() });
        let st = mock.engine.status();
        assert!(!st.wake_armed);
        assert_eq!(st.last_command.as_deref(), Some("Boost"));

        // A second unaddressed phrase is ignored until the wake word is spoken again.
        mock.phrase("stop");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("stop")).then_some(())).expect("recorded");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());
    }

    #[test]
    fn armed_window_rearms_on_wake_only_and_disarms_on_chatter() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        mock.phrase("Hey Puffco");
        wait_for(Duration::from_secs(2), || mock.engine.status().wake_armed.then_some(())).expect("armed");
        mock.phrase("carta");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("carta")).then_some(())).expect("recorded");
        assert!(!mock.engine.status().wake_armed, "another wake word is not a command");
        mock.phrase("boost");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("boost")).then_some(())).expect("recorded");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());

        mock.phrase("Puffco");
        wait_for(Duration::from_secs(2), || mock.engine.status().wake_armed.then_some(())).expect("armed");
        mock.phrase("Puffco");
        wait_for(Duration::from_secs(2), || {
            let st = mock.engine.status();
            (st.last_phrase.as_deref() == Some("Puffco") && st.wake_armed).then_some(())
        }).expect("still armed after repeat");
        mock.phrase("stop the music");
        wait_for(Duration::from_secs(2), || {
            let st = mock.engine.status();
            (st.last_phrase.as_deref() == Some("stop the music") && !st.wake_armed).then_some(())
        }).expect("non-command follow-up spends the wake");
        mock.phrase("boost");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("boost")).then_some(())).expect("recorded");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());

        mock.phrase("Puffco stop the music");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("Puffco stop the music")).then_some(())).expect("recorded");
        assert!(!mock.engine.status().wake_armed, "wake plus unparsed speech does not arm");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());
    }

    #[test]
    fn phrase_window_expires_and_is_configurable_live() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        let applied = mock.engine.set_prefs(VoicePrefs { phrase_window_ms: 100, ..VoicePrefs::default() });
        assert_eq!(applied.phrase_window_ms, 1_500, "clamped to the minimum window");
        mock.phrase("Puffco");
        let st = wait_for(Duration::from_secs(2), || mock.engine.status().wake_armed.then_some(mock.engine.status())).expect("armed");
        assert!(st.wake_armed_remaining_ms <= 1_500);
        assert_eq!(st.phrase_window_ms, 1_500);

        thread::sleep(Duration::from_millis(1_650));
        let st = mock.engine.status();
        assert!(!st.wake_armed);
        assert_eq!(st.wake_armed_remaining_ms, 0);
        mock.phrase("boost");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("boost")).then_some(())).expect("recorded");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none(), "expired window must not accept commands");
        assert_eq!(mock.runs.load(Ordering::SeqCst), 1, "option changes apply without restarting the recognizer");
    }

    #[test]
    fn wake_word_choice_and_disable_apply_live() {
        let mock = Mock::start(false);
        mock.wait_state(VoiceState::Listening);
        let mut rx = mock.engine.subscribe_commands();

        let applied = mock.engine.set_prefs(VoicePrefs { wake_word: "carta".into(), phrase_window_ms: 5_500, ..VoicePrefs::default() });
        assert_eq!(applied.wake_word, "carta");
        assert_eq!(mock.engine.status().wake_word, "carta");
        assert_eq!(mock.engine.status().phrase_window_ms, 5_500);

        mock.phrase("Puffco, boost");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("Puffco, boost")).then_some(())).expect("recorded");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none(), "other wake words are not addressed under the selected one");
        mock.phrase("Carta, boost");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("dab command");
        assert_eq!(event.command, VoiceCommand::Boost);

        // Turning the wake gate off restores plain command parsing immediately.
        mock.engine.set_prefs(VoicePrefs { wake_enabled: false, wake_word: "carta".into(), phrase_window_ms: 5_500, ..VoicePrefs::default() });
        assert!(!mock.engine.status().wake_enabled);
        mock.phrase("stop");
        let event = next_event(&mut rx, Duration::from_secs(2)).expect("ungated command");
        assert_eq!(event.command, VoiceCommand::StopSession);

        // Re-enabling clears any armed window and requires the wake word again.
        mock.engine.set_prefs(VoicePrefs::default());
        mock.phrase("Puffco");
        wait_for(Duration::from_secs(2), || mock.engine.status().wake_armed.then_some(())).expect("armed");
        mock.engine.set_prefs(VoicePrefs { phrase_window_ms: 6_000, ..VoicePrefs::default() });
        assert!(!mock.engine.status().wake_armed, "changing options drops an armed window");
        mock.phrase("boost");
        wait_for(Duration::from_secs(2), || (mock.engine.status().last_phrase.as_deref() == Some("boost")).then_some(())).expect("recorded");
        assert!(next_event(&mut rx, Duration::from_millis(80)).is_none());
        assert_eq!(mock.runs.load(Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
mod recognition_quality_tests {
    use super::*;

    #[test]
    fn grammar_revision_does_not_consume_mute_generation() {
        let inner = Inner::new();
        let original = inner.control().seq;
        assert!(inner.wake_word_matches("puffco"));
        inner.set_prefs(VoicePrefs { wake_word: "carta".into(), ..VoicePrefs::default() });
        assert_eq!(inner.control().seq, original);
        assert!(!inner.wake_word_matches("puffco"));
        assert!(inner.wake_word_matches("carta"));
    }

    #[test]
    fn uncertainty_keeps_primary_text_but_never_dispatches_or_arms() {
        let inner = Inner::new();
        inner.set_prefs(VoicePrefs { wake_enabled: false, ..VoicePrefs::default() });
        inner.set_listening("fixture", "Listening");
        let mut rx = inner.events.subscribe();
        inner.on_partial("start");
        inner.on_level(0.65);
        inner.on_untrusted_result("start session", "Uncertain; no command executed.");
        let st = inner.status();
        assert_eq!(st.last_phrase.as_deref(), Some("start session"));
        assert_eq!(st.last_phrase_seq, 1);
        assert_eq!(st.partial_phrase, None);
        assert_eq!(st.input_level, 0.0);
        assert!(st.detail.contains("Uncertain; no command executed."));
        assert!(st.last_command.is_none());
        assert!(rx.try_recv().is_err());
        // High/accepted result still uses the existing pipeline and clears warning.
        inner.on_result("stop session");
        assert!(rx.try_recv().is_ok());
        assert!(!inner.status().detail.contains("Recognition check:"));
    }

    #[test]
    fn uncertain_follow_up_consumes_wake_window_and_ambiguous_commands_differ() {
        let inner = Inner::new();
        inner.set_prefs(VoicePrefs { wake_enabled: true, wake_word: "dewpoint".into(), ..VoicePrefs::default() });
        inner.set_listening("fixture", "Listening");
        let mut rx = inner.events.subscribe();
        inner.on_result("Dewpoint");
        assert!(inner.status().wake_armed);
        assert!(inner.alternative_conflicts("Dewpoint boost", "Dewpoint stop session"));
        assert!(!inner.alternative_conflicts("Dewpoint stop", "Dewpoint stop session"));
        assert!(inner.alternative_conflicts("Dewpoint", "Dewpoint stop"));
        assert!(inner.alternative_conflicts("boost", "stop"));
        inner.on_untrusted_result("boost", "Competing words; no command executed.");
        assert!(!inner.status().wake_armed);
        inner.on_result("stop session");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn uncertainty_and_input_warning_keep_separate_feedback() {
        let mut detail = "Listening\nInput check: noisy".to_owned();
        recognition_note(&mut detail, Some("Uncertain"));
        assert_eq!(detail, "Listening\nRecognition check: Uncertain\nInput check: noisy");
        recognition_note(&mut detail, Some("Ambiguous"));
        assert_eq!(detail, "Listening\nRecognition check: Ambiguous\nInput check: noisy");
        recognition_note(&mut detail, None);
        assert_eq!(detail, "Listening\nInput check: noisy");
    }
}
