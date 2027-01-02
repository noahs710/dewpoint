//! Voice engine: worker thread lifecycle, status snapshots, command fan-out and mute/stop control.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::broadcast;

use crate::parser::{parse_command, parse_wake_phrase, WakePhrase};
use crate::types::{command_label, VoiceCommand, VoiceEvent, VoicePrefs, VoiceReviewDecision, VoiceReviewDecisionEvent, VoiceReviewEvent, VoiceStartEvidence, VoiceStopEvidence, VoiceState, VoiceStatus};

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

#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
pub(crate) struct SpeechOnset {
    pub earliest_audio: Instant,
    pub detected_at: Instant,
}

#[cfg(any(windows, test))]
impl SpeechOnset {
    fn within(self, deadline: Instant, window: Duration, now: Instant) -> bool {
        const MAX_FOLLOWUP_AGE: Duration = Duration::from_secs(10);
        self.detected_at < deadline && deadline - self.detected_at <= window
            && self.detected_at <= now && now - self.detected_at <= MAX_FOLLOWUP_AGE
    }
}

/// State shared by the public engine handle, the worker thread and recognizer callbacks.
pub(crate) struct Inner {
    status: Mutex<VoiceStatus>,
    events: broadcast::Sender<VoiceEvent>,
    reviews: broadcast::Sender<VoiceReviewEvent>,
    review_decisions: broadcast::Sender<VoiceReviewDecisionEvent>,
    control: Mutex<Control>,
    signal: Condvar,
    muted: AtomicBool,
    stopped: AtomicBool,
    worker: Mutex<WorkerSlot>,
    prefs: Mutex<VoicePrefs>,
    wake_armed_until: Mutex<Option<Instant>>,
    local_stop_grace_until: Mutex<Option<Instant>>,
    #[cfg(any(windows, test))]
    followup: Mutex<Option<(crate::conversation::Followup, Instant)>>,
    // Local inference may complete after a fast mute/unmute or A→B→A
    // preference change. A monotonic epoch and a short publication gate
    // prevent its capture from being interpreted under the newer policy.
    local_transcription: bool,
    local_epoch: AtomicU64,
    local_publication: Mutex<()>,
}

impl Inner {
    fn new() -> Self {
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (reviews, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let (review_decisions, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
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
            reviews,
            review_decisions,
            control: Mutex::new(Control::default()),
            signal: Condvar::new(),
            muted: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            worker: Mutex::new(WorkerSlot::NeverStarted),
            prefs: Mutex::new(VoicePrefs::default()),
            wake_armed_until: Mutex::new(None),
            local_stop_grace_until: Mutex::new(None),
            #[cfg(any(windows, test))]
            followup: Mutex::new(None),
            local_transcription: false,
            local_epoch: AtomicU64::new(0),
            local_publication: Mutex::new(()),
        }
    }

    fn new_local(prefs: VoicePrefs) -> Self {
        let mut inner = Self::new();
        inner.local_transcription = true;
        inner.prefs = Mutex::new(prefs.sanitized());
        inner
    }

    #[cfg(any(windows, test))]
    pub(crate) fn local_epoch(&self) -> u64 {
        self.local_epoch.load(Ordering::SeqCst)
    }

    #[cfg(any(windows, test))]
    pub(crate) fn local_current(&self, epoch: u64) -> bool {
        self.local_transcription && self.local_epoch() == epoch
            && !self.is_stopped() && !self.is_muted()
    }

    fn invalidate_local(&self) {
        if self.local_transcription {
            self.local_epoch.fetch_add(1, Ordering::SeqCst);
            self.clear_stop_grace();
        }
    }

    fn clear_local_phrase(&self, status: &mut VoiceStatus) {
        if self.local_transcription {
            status.last_phrase = None;
            status.last_phrase_seq = status.last_phrase_seq.wrapping_add(1);
            status.last_command = None;
            status.last_command_at = None;
        }
    }

    #[cfg(any(windows, test))]
    pub(crate) fn local_notice(&self, epoch: u64, reason: &str) {
        let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        if !self.local_current(epoch) { return; }
        let mut st = self.lock_status();
        recognition_note(&mut st.detail, Some(reason));
    }

    /// Publish a display-only caption under the same epoch gate as finalized
    /// commands. A preference change must not surface an older partial.
    #[cfg(any(windows, test))]
    pub(crate) fn on_local_partial(&self, epoch: u64, text: &str) {
        let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        if !self.local_current(epoch) { return; }
        let text = text.trim();
        let mut status = self.lock_status();
        status.partial_phrase = if text.is_empty() { None } else {
            // Captions are never command evidence; bound oversized decoder output.
            Some(text.chars().take(1024).collect())
        };
    }

    /// Lost/truncated audio is not silence or command evidence. Revoke every
    /// armed follow-up and prior unconfirmed proposal; retain the last actual
    /// transcript but do not present its prior action as this phrase's status.
    #[cfg(any(windows, test))]
    pub(crate) fn local_discard(&self, epoch: u64, reason: &str) {
        let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        if !self.local_current(epoch) { return; }
        self.disarm();
        self.clear_stop_grace();
        let mut status = self.lock_status();
        status.partial_phrase = None;
        status.input_level = 0.0;
        status.last_command = None;
        status.last_command_at = None;
        recognition_note(&mut status.detail, Some(reason));
        drop(status);
        let now = Instant::now();
        let _ = self.review_decisions.send(VoiceReviewDecisionEvent {
            decision: VoiceReviewDecision::Invalidate,
            phrase: String::new(), utterance_started_at: now, emitted_at: now,
        });
    }

    #[cfg(test)]
    pub(crate) fn on_local_result(&self, epoch: u64, text: &str) {
        self.on_local_result_at(epoch, text, Instant::now());
    }

    #[cfg(test)]
    fn on_local_result_at(&self, epoch: u64, text: &str, now: Instant) {
        self.on_local_result_with_capture(epoch, text, now, now);
    }

    #[cfg(windows)]
    pub(crate) fn on_local_capture_result(&self, epoch: u64, result: &crate::types::LocalTranscript, onset: SpeechOnset) {
        self.on_local_scored_result(epoch, &result.text, result.scores, Instant::now(), onset);
    }

    #[cfg(test)]
    fn on_local_result_with_capture(&self, epoch: u64, text: &str, now: Instant, utterance_started_at: Instant) {
        let onset = SpeechOnset { earliest_audio: utterance_started_at, detected_at: utterance_started_at };
        self.on_local_scored_result(epoch, text, None, now, onset);
    }

    #[cfg(any(windows, test))]
    fn on_local_scored_result(
        &self, epoch: u64, text: &str, scores: Option<crate::types::LocalTokenScores>,
        now: Instant, onset: SpeechOnset,
    ) {
        use crate::whisper_live::{active_session_stop_phrase, is_stop_followup, local_followup_intent, local_intent, start_evidence, LocalIntent};
        let gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        if !self.local_current(epoch) { return; }
        let text = text.trim();
        if text.is_empty() {
            let mut status = self.lock_status();
            status.last_command = None;
            status.last_command_at = None;
            recognition_note(&mut status.detail, Some("No speech recognized."));
            return;
        }
        // Never parse a truncated command. Unusually large model output is
        // visible only as a bounded, explicitly rejected transcript.
        const LIMIT: usize = 1024;
        let oversized = text.chars().count() > LIMIT;
        let prefs = self.prefs();
        let addressed = if oversized { LocalIntent::Unsupported }
            else { local_intent(text, &prefs) };
        // A short stop-only grace is consumed by the first nonempty phrase.
        // A repeated exact Start preserves the original deadline, not renews it.
        let prior_grace = self.local_stop_grace_until.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|deadline| *deadline > now);
        let unaddressed_stop = !oversized && matches!(addressed, LocalIntent::NoWake | LocalIntent::Unsupported)
            && active_session_stop_phrase(text,&prefs);
        let followup_stop = prior_grace.is_some() && ((matches!(addressed, LocalIntent::NoWake) && is_stop_followup(text)) || unaddressed_stop);
        let active_session_stop = !followup_stop && unaddressed_stop;
        use crate::conversation::Followup;
        let utterance_started_at = onset.earliest_audio;
        let armed = self.lock_wake().is_some_and(|end| onset.within(end, prefs.phrase_window(), now));
        let followup = self.followup.lock().unwrap_or_else(|e| e.into_inner())
            .take().filter(|(scope, end)| onset.within(*end, scope.window(&prefs), now));
        let next = match &addressed {
            LocalIntent::Ui(command) => Followup::after(command),
            _ => None,
        };
        let intent = if followup_stop || active_session_stop {
            self.disarm();
            LocalIntent::PhysicalReview(VoiceCommand::StopSession)
        } else if matches!(addressed, LocalIntent::WakeOnly) {
            // A repeated wake while armed retains the original deadline. Empty
            // decoder output is ignored above; any other real phrase consumes
            // this window, regardless of recognition or route success.
            if !armed { *self.lock_wake() = Some(now + prefs.phrase_window()); }
            LocalIntent::WakeOnly
        } else {
            self.disarm();
            if armed && matches!(addressed, LocalIntent::NoWake) {
                local_followup_intent(text, &prefs)
            } else if let Some((scope, _)) = followup.filter(|_| !oversized && (
                matches!(addressed, LocalIntent::NoWake)
                || (!prefs.wake_enabled && matches!(addressed, LocalIntent::Unsupported))
            )) {
                scope.reply(text, &prefs)
            } else { addressed }
        };
        if let Some(scope) = next {
            *self.followup.lock().unwrap_or_else(|e| e.into_inner()) = Some((scope, now + scope.window(&prefs)));
        }
        let mut status = self.lock_status();
        status.last_phrase = Some(if oversized {
            let mut bounded = text.chars().take(LIMIT).collect::<String>();
            bounded.push_str(" ...");
            bounded
        } else { text.to_owned() });
        status.last_phrase_seq = status.last_phrase_seq.wrapping_add(1);
        status.partial_phrase = None;
        status.input_level = 0.0;
        status.last_command = None;
        status.last_command_at = None;
        let note = match &intent {
            LocalIntent::Ui(command) => {
                status.last_command = Some(command_label(command));
                status.last_command_at = Some(SystemTime::now());
                "Local UI command recognized; awaiting the current app route."
            }
            LocalIntent::PhysicalReview(command) => {
                status.last_command = Some(format!("Review: {}", command_label(command)));
                status.last_command_at = Some(SystemTime::now());
                if followup_stop { "Stop follow-up recognized; awaiting the same-session app admission." }
                else if active_session_stop { "Stop recognized without wake; awaiting verified active-session admission." }
                else { "Device command recognized for manual review; no device command was executed." }
            },
            LocalIntent::ReviewDecision(decision) => {
                status.last_command = Some(match decision {
                    VoiceReviewDecision::ConfirmStart => "Confirm reviewed start".into(),
                    VoiceReviewDecision::CancelStart => "Cancel reviewed start".into(),
                    VoiceReviewDecision::Invalidate => "Invalidate reviewed start".into(),
                });
                status.last_command_at = Some(SystemTime::now());
                "Start review decision recognized; awaiting scoped app admission. Nothing was executed by recognition."
            }
            LocalIntent::WakeOnly => "Wake heard. Say one app command now. Device commands still need the wake word in the same phrase.",
            LocalIntent::NoWake => "Exact wake word not heard. Say the wake first or with the complete command.",
            LocalIntent::Unsupported => if oversized { "Transcript exceeded the local limit; no command accepted." }
                else { "No supported complete command after wake word." },
        };
        // Diagnostic only; no confidence threshold, rewriting, extra decode or
        // route selection. Same utterance and same publication epoch.
        let scored_note = match scores.and_then(|s| crate::types::LocalTokenScores::checked(s.mean, s.minimum, s.count)) {
            Some(score) => format!("{note} {}", score.diagnostic()),
            None => format!("{note} Whisper token scores unavailable."),
        };
        recognition_note(&mut status.detail, Some(&scored_note));
        drop(status);
        if let LocalIntent::Ui(command) = intent {
            // Local speech is never logged as raw text. This gate serializes
            // publication against the local mute/stop/policy epoch changes.
            let mute = matches!(command, VoiceCommand::Mute);
            let _ = self.events.send(VoiceEvent { command, phrase: text.to_owned() });
            drop(gate);
            if mute { self.mute(); }
        } else if let LocalIntent::PhysicalReview(command) = intent {
            // Never give local physical proposals to ordinary command subscribers.
            let start_evidence = start_evidence(text, &prefs, &command);
            if start_evidence == VoiceStartEvidence::ExactLiteral {
                *self.local_stop_grace_until.lock().unwrap_or_else(|e| e.into_inner()) = Some(prior_grace.unwrap_or(now + Duration::from_secs(8)));
            }
            let stop_evidence = if command == VoiceCommand::StopSession {
                if followup_stop { VoiceStopEvidence::FollowupAfterStart } else if active_session_stop { VoiceStopEvidence::ActiveSessionStop } else { VoiceStopEvidence::Addressed }
            } else { VoiceStopEvidence::NotStop };
            let _ = self.reviews.send(VoiceReviewEvent { command, start_evidence, stop_evidence, start_mode: prefs.start_mode, phrase: text.to_owned(), utterance_started_at, emitted_at: Instant::now() });
        } else if let LocalIntent::ReviewDecision(decision) = intent {
            let _ = self.review_decisions.send(VoiceReviewDecisionEvent { decision, phrase: text.to_owned(), utterance_started_at, emitted_at: Instant::now() });
        } else {
            // A later nonempty unrecognized/wake-only utterance invalidates a
            // stale pending proposal. Raw speech stays in the heard status.
            let _ = self.review_decisions.send(VoiceReviewDecisionEvent {
                decision: VoiceReviewDecision::Invalidate,
                phrase: String::new(), utterance_started_at, emitted_at: Instant::now(),
            });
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
    /// Applies sanitized options live. Only a recognition-policy change drops a
    /// pending wake window, atomically with respect to recognizing a phrase.
    pub(crate) fn set_prefs(&self, prefs: VoicePrefs) -> VoicePrefs {
        let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        let prefs = prefs.sanitized();
        let mut current = self.lock_prefs();
        if *current != prefs {
            let wake_changed = current.wake_word != prefs.wake_word;
            let recognition_changed = !current.same_recognition_options(&prefs);
            *current = prefs.clone();
            // Keep the preference lock through disarm. An old-policy phrase may
            // finish first, or a new-policy phrase may begin after this update;
            // it cannot re-arm an obsolete wake after the update completes.
            if recognition_changed {
                self.invalidate_local();
                self.disarm();
                if self.local_transcription { self.lock_status().partial_phrase = None; }
            }
            drop(current);
            if wake_changed {
                // Native fixed-grammar backends compare their compiled wake word
                // and recycle themselves. A generic recognizer can apply the gate
                // in place; do not consume mute/stop generations for preference edits.
                self.wake();
            }
        }
        prefs
    }

    fn clear_stop_grace(&self) {
        *self.local_stop_grace_until.lock().unwrap_or_else(|e| e.into_inner()) = None;
        #[cfg(any(windows, test))]
        self.followup.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    pub(crate) fn disarm(&self) {
        *self.lock_wake() = None;
    }

    fn armed_remaining(&self, now: Instant) -> Option<Duration> {
        self.lock_wake().filter(|deadline| *deadline > now).map(|deadline| deadline - now)
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    pub(crate) fn is_muted(&self) -> bool {
        self.muted.load(Ordering::SeqCst)
    }

    fn status(&self) -> VoiceStatus {
        // Recognition publishes the wake window and its corresponding phrase
        // under the local publication gate (Whisper) or preference lock
        // (native recognizers). Observe them under the same ownership order.
        // Cloning status before acquiring prefs could otherwise return a newly
        // armed wake window combined with the previous/empty heard phrase.
        let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        let prefs = self.lock_prefs();
        let mut st = self.lock_status().clone();
        let remaining = self
            .armed_remaining(Instant::now())
            .filter(|_| st.state == VoiceState::Listening);
        st.wake_enabled = prefs.wake_enabled;
        st.wake_word = prefs.wake_word.clone();
        st.phrase_window_ms = prefs.phrase_window_ms;
        st.wake_armed = remaining.is_some();
        st.wake_armed_remaining_ms = remaining.map_or(0, |d| d.as_millis() as u64);
        st
    }

    pub(crate) fn set_state(&self, state: VoiceState, detail: impl Into<String>) {
        if state != VoiceState::Listening {
            self.disarm();
            self.clear_stop_grace();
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
        self.clear_stop_grace();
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
        // Hold the effective policy stable through wake consumption and command
        // publication; the live host retires its old receiver before changing
        // recognition options. Display-only prefs require no receiver reset.
        let prefs = self.lock_prefs();
        let now = Instant::now();
        let mut wake_only = false;
        let mut ignored_reason = "No supported command was recognized.";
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
                    if was_armed && !crate::parser::starts_with_builtin_wake(text) {
                        parse_command(text)
                    } else {
                        ignored_reason = if was_armed {
                            "A different wake word was heard; no command executed."
                        } else {
                            "Wake word was not heard. Say the wake word, then a command."
                        };
                        None
                    }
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
            recognition_note(&mut st.detail, if command.is_none() && !wake_only { Some(ignored_reason) } else { None });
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
            drop(prefs);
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
        let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_stopped() {
            return;
        }
        if self.muted.swap(true, Ordering::SeqCst) {
            return;
        }
        self.invalidate_local();
        self.disarm();
        self.bump_control(|c| c.muted = true);
        let mut st = self.lock_status();
        if !self.is_stopped() && st.state != VoiceState::Off {
            st.state = VoiceState::Muted;
            st.detail = "Mute requested; waiting for microphone release.".to_string();
            st.input_level = 0.0;
            st.partial_phrase = None;
            self.clear_local_phrase(&mut st);
        }
    }

    fn unmute(&self) {
        let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_stopped() {
            return;
        }
        if !self.muted.swap(false, Ordering::SeqCst) {
            return;
        }
        self.invalidate_local();
        self.bump_control(|c| c.muted = false);
        let mut st = self.lock_status();
        if !self.is_stopped() && st.state == VoiceState::Muted {
            st.state = VoiceState::Starting;
            st.detail = "Resuming voice control...".to_string();
        }
    }

    fn stop_checked(&self, timeout: Duration) -> VoiceStopReceipt {
        {
            let _gate = self.local_publication.lock().unwrap_or_else(|e| e.into_inner());
            self.invalidate_local();
            self.stopped.store(true, Ordering::SeqCst);
            self.muted.store(true, Ordering::SeqCst);
            self.bump_control(|c| {
                c.stop = true;
                c.muted = true;
            });
            self.clear_local_phrase(&mut self.lock_status());
        }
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

    /// Explicit opt-in experimental offline provider. The supplied decoder is
    /// owned by the caller (no auto-install, network or model selection here).
    /// The microphone must be an exact chosen endpoint. Only same-utterance
    /// wake-addressed UI commands can be published, never physical actions.
    #[cfg(windows)]
    pub fn start_local_transcriber(
        endpoint: String, prefs: VoicePrefs,
        decoder: impl Fn(&[i16], u32, &str, &dyn Fn() -> bool) -> Result<String, String> + Send + Sync + 'static,
    ) -> Result<VoiceEngine, String> {
        Self::start_local_transcriber_with_captions(endpoint, prefs, crate::LocalCaptionMode::LongPhrases, decoder)
    }

    #[cfg(windows)]
    pub fn start_local_transcriber_with_captions(
        endpoint: String, prefs: VoicePrefs, caption_mode: crate::LocalCaptionMode,
        decoder: impl Fn(&[i16], u32, &str, &dyn Fn() -> bool) -> Result<String, String> + Send + Sync + 'static,
    ) -> Result<VoiceEngine, String> {
        Self::start_local_scored_transcriber_with_captions(endpoint, prefs, caption_mode,
            move |pcm, rate, wake, cancel| decoder(pcm, rate, wake, cancel).map(crate::types::LocalTranscript::from))
    }

    #[cfg(windows)]
    pub fn start_local_scored_transcriber_with_captions(
        endpoint: String, prefs: VoicePrefs, caption_mode: crate::LocalCaptionMode,
        decoder: impl Fn(&[i16], u32, &str, &dyn Fn() -> bool) -> Result<crate::types::LocalTranscript, String> + Send + Sync + 'static,
    ) -> Result<VoiceEngine, String> {
        if endpoint.trim().is_empty() { return Err("Choose an exact microphone endpoint before starting local voice.".into()); }
        let inner = Arc::new(Inner::new_local(prefs));
        Ok(Self::spawn_worker(inner, move || Box::new(OwnedMicrophoneBackend {
            backend: Box::new(crate::whisper_live::WhisperLive { endpoint, decoder: Arc::new(decoder), caption_mode }),
            lease: None,
        })))
    }

    #[cfg(not(windows))]
    pub fn start_local_transcriber(
        _endpoint: String, _prefs: VoicePrefs,
        _decoder: impl Fn(&[i16], u32, &str, &dyn Fn() -> bool) -> Result<String, String> + Send + Sync + 'static,
    ) -> Result<VoiceEngine, String> {
        Err("Local voice capture is available on Windows only.".into())
    }

    #[cfg(not(windows))]
    pub fn start_local_transcriber_with_captions(
        _endpoint: String, _prefs: VoicePrefs, _caption_mode: crate::LocalCaptionMode,
        _decoder: impl Fn(&[i16], u32, &str, &dyn Fn() -> bool) -> Result<String, String> + Send + Sync + 'static,
    ) -> Result<VoiceEngine, String> {
        Err("Local voice capture is available on Windows only.".into())
    }

    pub(crate) fn start_with<F>(make_backend: F) -> VoiceEngine
    where
        F: FnOnce() -> Box<dyn Backend> + Send + 'static,
    {
        Self::spawn_worker(Arc::new(Inner::new()), make_backend)
    }

    fn spawn_worker<F>(inner: Arc<Inner>, make_backend: F) -> VoiceEngine
    where F: FnOnce() -> Box<dyn Backend> + Send + 'static,
    {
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
    /// Changing recognition options clears any armed wake-only phrase window.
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

    /// Review-only proposals from local speech, never executable voice commands.
    pub fn subscribe_reviews(&self) -> broadcast::Receiver<VoiceReviewEvent> {
        self.inner.reviews.subscribe()
    }

    /// Explicit decisions on reviewed start proposals. The receiver must check
    /// current proposal scope and safety; this stream does not execute commands.
    pub fn subscribe_review_decisions(&self) -> broadcast::Receiver<VoiceReviewDecisionEvent> {
        self.inner.review_decisions.subscribe()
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

    #[test]
    fn local_transcript_review_is_separate_and_rejects_stale_policy_cycles() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word = "puffco".into();
        let inner = Inner::new_local(prefs.clone());
        let mut rx = inner.events.subscribe();
        let mut reviews = inner.reviews.subscribe();
        let original = inner.local_epoch();
        inner.on_local_result(original, "Puffco, start a dab for two minutes.");
        assert!(rx.try_recv().is_err());
        let review = reviews.try_recv().unwrap();
        assert_eq!(review.command, VoiceCommand::StartDabTimed { duration_s: 120 });
        assert_eq!(review.phrase, "Puffco, start a dab for two minutes.");
        assert!(review.emitted_at <= Instant::now());
        assert!(inner.status().detail.contains("manual review"));
        for invalid in ["start session", "Puffco", "Carta start session", "Puffco start session or boost"] {
            inner.on_local_result(original, invalid);
            assert!(reviews.try_recv().is_err(), "{invalid}");
            assert!(rx.try_recv().is_err());
        }
        inner.on_local_result(original, "Puffco, open Appearance.");
        assert_eq!(rx.try_recv().unwrap().command, VoiceCommand::OpenTab("appearance".into()));
        inner.mute();
        assert!(inner.status().last_phrase.is_none());
        inner.unmute();
        assert!(!inner.local_current(original));
        inner.on_local_result(original, "Puffco, open Settings.");
        inner.on_local_result(original, "Puffco, start session.");
        assert!(rx.try_recv().is_err());
        assert!(reviews.try_recv().is_err());
        let before_change = inner.local_epoch();
        let mut other = prefs.clone();
        other.wake_word="carta".into();
        inner.set_prefs(other);
        inner.set_prefs(prefs);
        assert!(!inner.local_current(before_change));
        inner.on_local_result(before_change, "Puffco, open HUD.");
        inner.on_local_result(before_change, "Puffco, start session.");
        assert!(rx.try_recv().is_err());
        assert!(reviews.try_recv().is_err());
        inner.on_local_result(inner.local_epoch(), "Puffco");
        inner.on_local_result(inner.local_epoch(), "open HUD");
        assert_eq!(rx.try_recv().unwrap().command, VoiceCommand::OpenHud);
        inner.on_local_result(inner.local_epoch(), "start session");
        assert!(reviews.try_recv().is_err(), "wake-only follow-up never permits review");
        let epoch = inner.local_epoch();
        assert!(inner.stop_checked(Duration::ZERO).verified_released());
        inner.on_local_result(epoch, "Puffco, open HUD.");
        inner.on_local_result(epoch, "Puffco, start session.");
        assert!(rx.try_recv().is_err());
        assert!(reviews.try_recv().is_err());
        assert!(inner.status().last_phrase.is_none());
    }


    #[test]
    fn scored_transcript_diagnostics_do_not_change_admission_or_survive_stale_epoch() {
        use crate::types::LocalTokenScores;
        let mut prefs = VoicePrefs::default();
        prefs.wake_word = "puffco".into();
        let inner = Inner::new_local(prefs);
        let mut ui = inner.events.subscribe();
        let mut reviews = inner.reviews.subscribe();
        let epoch = inner.local_epoch();
        let high = LocalTokenScores::checked(0.99, 0.98, 5);
        let low = LocalTokenScores::checked(0.2, 0.1, 5);
        let now = Instant::now();
        let onset = SpeechOnset { earliest_audio: now, detected_at: now };
        for text in ["Puffco stir a dab", "Puffco started dab", "Puffco do not start dab"] {
            inner.on_local_scored_result(epoch, text, high, now, onset);
            assert!(reviews.try_recv().is_err(), "{text}");
            assert!(ui.try_recv().is_err());
            assert!(inner.status().detail.contains("min 0.98"));
        }
        inner.on_local_scored_result(epoch, "Puffco open settings", low, now, onset);
        assert_eq!(ui.try_recv().unwrap().command, VoiceCommand::OpenTab("settings".into()));
        assert!(inner.status().detail.contains("min 0.10"));
        inner.on_local_scored_result(epoch, "Puffco start dab", low, now, onset);
        assert_eq!(reviews.try_recv().unwrap().start_evidence, VoiceStartEvidence::ExactLiteral);
        inner.on_local_scored_result(epoch, "", high, now, onset);
        assert!(inner.status().detail.contains("No speech recognized."));
        assert!(!inner.status().detail.contains("mean"));
        inner.mute();
        inner.unmute();
        inner.on_local_scored_result(epoch, "Puffco open HUD", high, now, onset);
        assert!(!inner.status().detail.contains("min 0.98"));
        assert!(ui.try_recv().is_err());
    }

    #[test]
    fn local_exact_start_decision_is_independent_of_command_and_proposal_streams() {
        let mut prefs = VoicePrefs::default(); prefs.wake_word = "puffco".into();
        let inner = Inner::new_local(prefs.clone());
        let mut rx = inner.events.subscribe();
        let mut proposals = inner.reviews.subscribe();
        let mut decisions = inner.review_decisions.subscribe();
        let epoch = inner.local_epoch();
        inner.on_local_result(epoch, "Puffco start dev");
        let corrected = proposals.try_recv().unwrap();
        assert_eq!(corrected.command, VoiceCommand::StartSession);
        assert_eq!(corrected.start_evidence, crate::VoiceStartEvidence::ReviewOnly);
        inner.on_local_result(epoch, "Puffco start dab");
        assert_eq!(proposals.try_recv().unwrap().start_evidence, crate::VoiceStartEvidence::ExactLiteral);
        assert!(rx.try_recv().is_err() && decisions.try_recv().is_err());
        inner.on_local_result(epoch, "Puffco");
        inner.on_local_result(epoch, "confirm start");
        for _ in 0..2 {
            let invalidation = decisions.try_recv().unwrap();
            assert_eq!(invalidation.decision, VoiceReviewDecision::Invalidate);
            assert!(invalidation.phrase.is_empty());
        }
        assert!(decisions.try_recv().is_err());
        let utterance_start = Instant::now() - Duration::from_millis(700);
        inner.on_local_result_with_capture(epoch, "Puffco confirm start", Instant::now(), utterance_start);
        let decision = decisions.try_recv().unwrap();
        assert_eq!(decision.utterance_started_at, utterance_start);
        assert!(decision.emitted_at > decision.utterance_started_at);
        assert_eq!(decision.decision, VoiceReviewDecision::ConfirmStart);
        assert_eq!(decision.phrase, "Puffco confirm start");
        assert!(decision.emitted_at <= Instant::now());
        assert!(rx.try_recv().is_err() && proposals.try_recv().is_err());
        inner.on_local_result(epoch, "Puffco cancel start");
        assert_eq!(decisions.try_recv().unwrap().decision, VoiceReviewDecision::CancelStart);
        inner.mute(); inner.unmute();
        inner.on_local_result(epoch, "Puffco confirm start");
        assert!(decisions.try_recv().is_err());
        let before_policy = inner.local_epoch();
        prefs.wake_word = "carta".into(); inner.set_prefs(prefs);
        inner.on_local_result(before_policy, "Puffco confirm start");
        inner.on_local_result(inner.local_epoch(), "Puffco confirm start");
        assert_eq!(decisions.try_recv().unwrap().decision, VoiceReviewDecision::Invalidate);
        assert!(decisions.try_recv().is_err());
        assert!(rx.try_recv().is_err() && proposals.try_recv().is_err());
    }

    #[test]
    fn exact_local_start_arms_only_one_bounded_stop_followup() {
        let mut prefs = VoicePrefs::default(); prefs.wake_word = "puffco".into();
        let inner = Inner::new_local(prefs.clone());
        let mut reviews = inner.reviews.subscribe();
        let mut commands = inner.events.subscribe();
        let t = Instant::now();
        let epoch = inner.local_epoch();
        inner.on_local_result_at(epoch, "Puffco start a dab", t);
        assert_eq!(reviews.try_recv().unwrap().command, VoiceCommand::StartSession);
        inner.on_local_result_at(epoch, "Puffco start a dab", t + Duration::from_secs(3));
        assert_eq!(reviews.try_recv().unwrap().command, VoiceCommand::StartSession);
        assert_eq!(*inner.local_stop_grace_until.lock().unwrap(), Some(t + Duration::from_secs(8)), "duplicate exact start must not renew grace");
        inner.on_local_result_at(epoch, "wait stop", t + Duration::from_secs(4));
        let stop = reviews.try_recv().unwrap();
        assert_eq!(stop.command, VoiceCommand::StopSession);
        assert_eq!(stop.stop_evidence, VoiceStopEvidence::FollowupAfterStart);
        assert!(commands.try_recv().is_err());
        inner.on_local_result_at(epoch, "stop", t + Duration::from_secs(5));
        assert_eq!(reviews.try_recv().unwrap().stop_evidence, VoiceStopEvidence::ActiveSessionStop, "grace is one-shot; a later stop requires independent active-session admission");
        for invalid in ["stop the music", "don't stop", "Carta stop", "start session", "boost", "I heard stop"] {
            inner.on_local_result_at(epoch, "Puffco start dab", t);
            let _ = reviews.try_recv().unwrap();
            inner.on_local_result_at(epoch, invalid, t + Duration::from_secs(1));
            assert!(reviews.try_recv().is_err(), "{invalid}");
            inner.on_local_result_at(epoch, "stop", t + Duration::from_secs(2));
            assert_eq!(reviews.try_recv().unwrap().stop_evidence, VoiceStopEvidence::ActiveSessionStop, "invalid phrase consumes grace");
        }
        inner.on_local_result_at(epoch, "Puffco start dab", t);
        let _ = reviews.try_recv().unwrap();
        inner.on_local_result_at(epoch, "stop", t + Duration::from_secs(8));
        assert_eq!(reviews.try_recv().unwrap().stop_evidence, VoiceStopEvidence::ActiveSessionStop, "deadline exclusive; no grace exemption");
        inner.on_local_result_at(epoch, "Puffco start dab", t);
        let _ = reviews.try_recv().unwrap();
        inner.mute(); inner.unmute();
        inner.on_local_result_at(inner.local_epoch(), "stop", t + Duration::from_secs(1));
        assert_eq!(reviews.try_recv().unwrap().stop_evidence, VoiceStopEvidence::ActiveSessionStop);
        inner.on_local_result_at(inner.local_epoch(), "Puffco start dab", t);
        let _ = reviews.try_recv().unwrap();
        prefs.wake_word = "carta".into(); inner.set_prefs(prefs);
        inner.on_local_result_at(inner.local_epoch(), "stop", t + Duration::from_secs(1));
        assert_eq!(reviews.try_recv().unwrap().stop_evidence, VoiceStopEvidence::ActiveSessionStop);
    }

    #[test]
    fn active_stop_proposal_never_becomes_an_ordinary_or_start_command() {
        let inner=Inner::new_local(VoicePrefs{wake_word:"puffco".into(),..Default::default()});
        let mut reviews=inner.reviews.subscribe();
        let mut ui=inner.events.subscribe();
        let epoch=inner.local_epoch();
        for phrase in ["stop","hey wait stop", "puff go stop", "Puffcoo stop heating", "actually stop it"] {
            inner.on_local_result(epoch,phrase);
            let review=reviews.try_recv().unwrap();
            assert_eq!(review.command,VoiceCommand::StopSession,"{phrase}");
            assert_eq!(review.stop_evidence,VoiceStopEvidence::ActiveSessionStop,"{phrase}");
            assert_eq!(review.start_evidence,VoiceStartEvidence::ReviewOnly);
            assert!(ui.try_recv().is_err());
        }
        for invalid in ["puff go start dab", "stop the music", "don't stop", "I heard stop", "stop?", "Carta stop", "Session ended. The chamber is cooling."] {
            inner.on_local_result(epoch,invalid);
            assert!(reviews.try_recv().is_err() && ui.try_recv().is_err(),"{invalid}");
        }
        inner.mute();inner.unmute();
        inner.on_local_result(epoch,"stop");
        assert!(reviews.try_recv().is_err(),"stale epoch must not publish even Stop");
    }

    #[test]
    fn local_caption_and_discard_are_epoch_scoped_and_disarm_followups() {
        let inner = Inner::new_local(VoicePrefs::default());
        let epoch = inner.local_epoch();
        inner.set_listening("Local Whisper", "Listening");
        let mut decisions = inner.review_decisions.subscribe();
        let now = Instant::now();
        *inner.lock_wake() = Some(now + Duration::from_secs(3));
        *inner.local_stop_grace_until.lock().unwrap() = Some(now + Duration::from_secs(8));
        *inner.followup.lock().unwrap() = Some((crate::conversation::Followup::Status, now + Duration::from_secs(5)));
        inner.on_local_partial(epoch, "untrusted caption");
        assert_eq!(inner.status().partial_phrase.as_deref(), Some("untrusted caption"));
        inner.local_discard(epoch, "Microphone gap");
        assert!(inner.status().partial_phrase.is_none());
        assert!(!inner.status().wake_armed);
        assert!(inner.local_stop_grace_until.lock().unwrap().is_none());
        assert!(inner.followup.lock().unwrap().is_none());
        assert!(inner.status().detail.contains("Microphone gap"));
        assert_eq!(decisions.try_recv().unwrap().decision, VoiceReviewDecision::Invalidate);
        inner.on_local_partial(epoch, "before change");
        let mut prefs = inner.prefs();
        prefs.wake_word = "carta".into();
        inner.set_prefs(prefs);
        assert!(inner.status().partial_phrase.is_none());
        inner.on_local_partial(epoch, "stale worker");
        inner.local_discard(epoch, "stale reason");
        assert!(inner.status().partial_phrase.is_none());
        assert!(!inner.status().detail.contains("stale reason"));
        assert!(decisions.try_recv().is_err());
    }

    #[test]
    fn everyday_requests_publish_the_intended_action_and_preserve_the_transcript() {
        use crate::{HandsFree as H, VoiceStatusQuery as Q};
        let inner = Inner::new_local(VoicePrefs::default());
        inner.set_listening("Local test", "Listening");
        let mut rx = inner.events.subscribe();
        let mut reviews = inner.reviews.subscribe();
        for (phrase, command) in [
            ("home", VoiceCommand::OpenTab("dashboard".into())),
            ("mood lights", VoiceCommand::OpenTab("lantern".into())),
            ("history", VoiceCommand::OpenTab("sessions".into())),
            ("can we go to the settings page?", VoiceCommand::OpenTab("settings".into())),
            ("could you pull up my profiels?", VoiceCommand::OpenTab("profiles".into())),
            ("where are the voice controls?", VoiceCommand::HandsFree(H::FindSetting("microphone".into()))),
            ("what can you do?", VoiceCommand::HandsFree(H::Help)),
            ("open the GPU settings", VoiceCommand::HandsFree(H::FindSetting("local ai".into()))),
            ("what's my batery level?", VoiceCommand::ReadStatus(Q::Battery)),
            ("what screen am I on?", VoiceCommand::HandsFree(H::ReadPage)),
            ("take me back", VoiceCommand::HandsFree(H::Back)),
            ("scroll down a bit", VoiceCommand::HandsFree(H::Down)),
            ("what did you say?", VoiceCommand::HandsFree(H::Repeat)),
            ("never mind", VoiceCommand::HandsFree(H::Cancel)),
            ("go to page number three", VoiceCommand::HandsFree(H::Page(2))),
        ] {
            let text = format!("Puffco, {phrase}");
            inner.on_local_result(inner.local_epoch(), &text);
            let event = rx.try_recv().unwrap_or_else(|_| panic!("No command for {text}"));
            assert_eq!(event.command, command, "{text}");
            assert_eq!(event.phrase, text);
            assert!(rx.try_recv().is_err() && reviews.try_recv().is_err(), "{text}");
        }
        inner.on_local_result(inner.local_epoch(), "Puffco turn on the lights");
        assert_eq!(reviews.try_recv().unwrap().command, VoiceCommand::LanternOn);
        for phrase in [
            "Puffco open the setings or profiles", "Puffco never mind and start",
            "Puffco don't take me home", "Puffco I heard open setings", "Puffco bring up page nine",
            "Puffco turn captons on", "Puffco open setings then heat", "Carta go home",
            "Puffco where is my family", "Puffco open the garage", "Puffco next song",
            "Puffco don't open the mic settings", "Puffco take me back unless it's off",
            "Puffco open setings and start", "Puffco turn on the batery", "Puffco show setings and profiles",
        ] {
            inner.on_local_result(inner.local_epoch(), phrase);
            assert!(rx.try_recv().is_err() && reviews.try_recv().is_err(), "{phrase}");
        }
    }

    #[test]
    fn conversational_replies_are_scoped_one_shot_and_cannot_change_anything() {
        use crate::HandsFree as H;
        let inner = Inner::new_local(VoicePrefs::default());
        inner.set_listening("Local test", "Listening");
        let mut rx = inner.events.subscribe();
        let mut reviews = inner.reviews.subscribe();
        let t = Instant::now();
        let say = |text: &str, ms| inner.on_local_result_at(inner.local_epoch(), text, t + Duration::from_millis(ms));
        let mut ask = |text: &str, follow: &str, command| {
            say(text, 0);
            say(follow, 1_000);
            assert_eq!(rx.len(), 2, "{text} / {follow}");
            rx.try_recv().unwrap();
            assert_eq!(rx.try_recv().unwrap().command, command, "{follow}");
            say(follow, 1_500);
            assert!(rx.try_recv().is_err());
        };
        ask("Puffco show numbers", "three", VoiceCommand::HandsFree(H::Page(2)));
        ask("Puffco what can I say", "history", VoiceCommand::OpenTab("sessions".into()));
        ask("Puffco open settings", "spoken replies", VoiceCommand::HandsFree(H::FindSetting("spoken replies".into())));
        ask("Puffco open profiles", "scroll down", VoiceCommand::HandsFree(H::Down));
        ask("Puffco battery", "and the temperature?", VoiceCommand::ReadStatus(crate::VoiceStatusQuery::Temperature));
        for (prompt, reply, at) in [
            ("show numbers", "three", 4_000), ("show numbers", "start a dab", 1_000),
            ("show numbers", "turn on captions", 1_000), ("help", "mute", 1_000),
            ("help", "Carta settings", 1_000), ("help", "confirm start", 1_000),
            ("open settings", "turn on high contrast", 1_000), ("open profiles", "three", 1_000),
            ("battery", "go back", 1_000), ("open settings", "select profile two", 1_000),
        ] {
            say(&format!("Puffco {prompt}"), 0);
            rx.try_recv().unwrap();
            say(reply, at);
            say("three", at + 100);
            assert!(rx.try_recv().is_err() && reviews.try_recv().is_err(), "{prompt} / {reply}");
        }
        say("Puffco show numbers", 0);
        rx.try_recv().unwrap();
        inner.mute();
        inner.unmute();
        say("three", 1_000);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn status_window_is_short_read_only_and_single_use() {
        let inner = Inner::new_local(VoicePrefs { wake_word:"puffco".into(), ..Default::default() });
        inner.set_listening("Local test","Listening");
        let mut rx = inner.events.subscribe();
        let mut physical = inner.reviews.subscribe();
        let t = Instant::now();
        let say = |text,sec| inner.on_local_result_at(inner.local_epoch(),text,t+Duration::from_secs(sec));
        say("Puffco battery",0);
        say("How about my temperature?",1);
        assert!(matches!(rx.try_recv().unwrap().command, VoiceCommand::ReadStatus(_)));
        assert!(matches!(rx.try_recv().unwrap().command, VoiceCommand::ReadStatus(_)));
        say("battery",2);
        assert!(rx.try_recv().is_err());
        say("Puffco battery",3);
        say("start a dab",4);
        assert!(physical.try_recv().is_err());
        say("Puffco battery",5);
        say("battery",11);
        assert_eq!(rx.len(),2);
    }

    #[test]
    fn local_followup_uses_the_selected_window_and_speech_onset() {
        let inner = Inner::new_local(VoicePrefs { phrase_window_ms: 6_500, ..Default::default() });
        inner.set_listening("Local test", "Listening");
        let mut rx = inner.events.subscribe();
        let mut reviews = inner.reviews.subscribe();
        let t = Instant::now();
        let epoch = inner.local_epoch();
        let ms = |n| t + Duration::from_millis(n);
        inner.on_local_result_at(epoch, "Puffco", t);
        assert_eq!(inner.status().phrase_window_ms, 6_500);
        assert!(inner.armed_remaining(ms(6_500)).is_none());
        inner.on_local_result_with_capture(epoch, "open settings", ms(8_000), ms(6_400));
        assert_eq!(rx.try_recv().unwrap().command, VoiceCommand::OpenTab("settings".into()));
        inner.on_local_result_at(epoch, "open HUD", ms(8_100));
        assert!(rx.try_recv().is_err());

        inner.on_local_result_at(epoch, "Puffco", t);
        let late = SpeechOnset { earliest_audio: ms(6_100), detected_at: ms(6_600) };
        inner.on_local_scored_result(epoch, "open HUD", None, ms(7_000), late);
        assert!(rx.try_recv().is_err());

        for (text, onset, finish) in [
            ("open HUD", 6_500, 7_000), ("open HUD", 6_600, 7_000),
            ("open HUD", 1_000, 60_000), ("start a dab", 6_200, 7_000),
            ("turn captions on", 6_200, 7_000), ("confirm start", 6_200, 7_000),
        ] {
            inner.on_local_result_at(epoch, "Puffco", t);
            inner.on_local_result_with_capture(epoch, text, ms(finish), ms(onset));
            assert!(rx.try_recv().is_err() && reviews.try_recv().is_err(), "{text}");
        }
        inner.on_local_result_at(epoch, "Puffco battery", t);
        rx.try_recv().unwrap();
        inner.on_local_result_with_capture(epoch, "what is my current temp", ms(6_000), ms(4_800));
        assert!(matches!(rx.try_recv().unwrap().command, VoiceCommand::ReadStatus(_)));
        inner.on_local_result_at(epoch, "battery", ms(6_100));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn local_ui_recovery_publishes_commands_without_changing_device_admission() {
        use crate::{HandsFree, VoiceStatusQuery};
        let inner = Inner::new_local(VoicePrefs::default());
        inner.set_listening("Local test", "Listening");
        let mut rx = inner.events.subscribe();
        let mut reviews = inner.reviews.subscribe();
        let mut decisions = inner.review_decisions.subscribe();
        let epoch = inner.local_epoch();
        for (text, command) in [
            ("Hey Puff co, open settings", VoiceCommand::OpenTab("settings".into())),
            ("Puff-Co, open H U D", VoiceCommand::OpenHud),
            ("Puffgo, what is my battery level?", VoiceCommand::ReadStatus(VoiceStatusQuery::Battery)),
            ("Puffco, open set things", VoiceCommand::OpenTab("settings".into())),
            ("Puffco, go to session histories", VoiceCommand::OpenTab("sessions".into())),
            ("Puffco, close the H.U.D.", VoiceCommand::CloseHud),
            ("Puffco, fine sending GPU.", VoiceCommand::HandsFree(HandsFree::FindSetting("gpu".into()))),
            ("Puffco, find setting G P U", VoiceCommand::HandsFree(HandsFree::FindSetting("gpu".into()))),
            ("Puffco, could you show numbers?", VoiceCommand::HandsFree(HandsFree::Numbers)),
            ("Puffco, can you please read this page?", VoiceCommand::HandsFree(HandsFree::ReadPage)),
        ] {
            inner.on_local_result(epoch, text);
            let event = rx.try_recv().unwrap_or_else(|_| panic!("No event for {text}"));
            assert_eq!(event.command, command, "{text}");
            assert_eq!(event.phrase, text);
            assert!(rx.try_recv().is_err());
        }
        for text in [
            "Puff co", "open settings", "Puff co start a dab", "Puff go confirm start",
            "Puffcoo mute", "Puff co turn captions on", "Puffgo select profile one",
            "Puff co open HUD or settings", "Puffco do not open H U D", "Puffco \"open set things\"",
            "Puffco open H U D and stop", "car ta open settings", "Puff co Carta show settings",
            "Puffco open H U D unless it is off", "I heard puff co show settings",
        ] {
            inner.on_local_result(epoch, text);
            assert!(rx.try_recv().is_err(), "{text}");
            assert!(!inner.status().wake_armed);
        }
        assert!(reviews.try_recv().is_err());
        while !decisions.is_empty() {
            assert_eq!(decisions.try_recv().unwrap().decision, VoiceReviewDecision::Invalidate);
        }
        inner.set_prefs(VoicePrefs { wake_word: "carta".into(), ..Default::default() });
        inner.on_local_result(inner.local_epoch(), "Car ta, open H U D");
        assert_eq!(rx.try_recv().unwrap().command, VoiceCommand::OpenHud);
        inner.on_local_result(inner.local_epoch(), "Puff co, open HUD");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn local_ui_followup_is_one_shot_bounded_and_cannot_review_devices() {
        let mut prefs = VoicePrefs::default();
        prefs.wake_word = "puffco".into();
        prefs.phrase_window_ms = 3_000;
        let inner = Inner::new_local(prefs.clone());
        inner.set_listening("Local test", "Listening");
        let mut rx = inner.events.subscribe();
        let mut reviews = inner.reviews.subscribe();
        let t = Instant::now();
        let epoch = inner.local_epoch();
        inner.on_local_result_at(epoch, "Puffco", t);
        assert!(inner.status().wake_armed);
        assert_eq!(*inner.lock_wake(), Some(t + Duration::from_secs(3)));
        inner.on_local_result_at(epoch, "Puffco", t + Duration::from_secs(2));
        assert_eq!(*inner.lock_wake(), Some(t + Duration::from_secs(3)), "repeat does not renew");
        inner.on_local_result_at(epoch, "open HUD", t + Duration::from_secs(3));
        assert!(rx.try_recv().is_err(), "expired at deadline");
        assert!(!inner.status().wake_armed);
        inner.on_local_result_at(epoch, "Puffco", t);
        inner.on_local_result_at(epoch, "", t + Duration::from_millis(100));
        assert_eq!(*inner.lock_wake(), Some(t + Duration::from_secs(3)));
        inner.on_local_result_at(epoch, "open HUD", t + Duration::from_millis(200));
        assert_eq!(rx.try_recv().unwrap().command, VoiceCommand::OpenHud);
        assert!(!inner.status().wake_armed);
        inner.on_local_result_at(epoch, "close HUD", t + Duration::from_millis(300));
        assert!(rx.try_recv().is_err());
        assert!(inner.status().last_command.is_none(), "rejection clears stale command");
        for rejected in ["start sesh", "Carta open HUD", "car ta open HUD", "I heard the music", "don't open HUD", "open HUD or close HUD"] {
            inner.on_local_result_at(epoch, "Puffco", t);
            inner.on_local_result_at(epoch, rejected, t + Duration::from_millis(200));
            assert!(rx.try_recv().is_err(), "{rejected}");
            assert!(reviews.try_recv().is_err(), "{rejected}");
            assert!(!inner.status().wake_armed, "{rejected}");
            inner.on_local_result_at(epoch, "open HUD", t + Duration::from_millis(300));
            assert!(rx.try_recv().is_err(), "window consumed by {rejected}");
        }
        inner.on_local_result_at(epoch, "Puffco", t);
        inner.mute(); inner.unmute();
        inner.on_local_result_at(inner.local_epoch(), "open HUD", t + Duration::from_millis(200));
        assert!(rx.try_recv().is_err());
        inner.on_local_result_at(inner.local_epoch(), "Puffco", t);
        let mut changed = prefs; changed.wake_word = "carta".into();
        inner.set_prefs(changed);
        inner.on_local_result_at(inner.local_epoch(), "open HUD", t + Duration::from_millis(200));
        assert!(rx.try_recv().is_err());
        assert!(reviews.try_recv().is_err());
    }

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
    fn wake_status_snapshot_cannot_split_recognition_publication() {
        for local in [false, true] {
            let inner = Arc::new(if local { Inner::new_local(VoicePrefs::default()) } else { Inner::new() });
            inner.set_listening(MOCK_ENGINE, "fixture");
            // Stage the same locks used by each recognition backend. The
            // snapshot may begin before publication but may not expose a
            // half-written phrase/window after the write completes.
            let gate = local.then(|| inner.local_publication.lock().unwrap());
            let prefs = (!local).then(|| inner.lock_prefs());
            let (entered_tx, entered_rx) = mpsc::channel();
            let (status_tx, status_rx) = mpsc::channel();
            let reader = Arc::clone(&inner);
            let reader_thread = thread::spawn(move || {
                entered_tx.send(()).unwrap();
                status_tx.send(reader.status()).unwrap();
            });
            entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(matches!(status_rx.recv_timeout(Duration::from_millis(30)), Err(RecvTimeoutError::Timeout)),
                "snapshot escaped an in-progress recognition publication (local={local})");
            *inner.lock_wake() = Some(Instant::now() + Duration::from_secs(3));
            {
                let mut st = inner.lock_status();
                st.last_phrase = Some("Puffco".into());
                st.last_phrase_seq += 1;
            }
            drop(prefs);
            drop(gate);
            let st = status_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            reader_thread.join().unwrap();
            assert!(st.wake_armed);
            assert_eq!(st.last_phrase.as_deref(), Some("Puffco"));
            assert_eq!(st.last_phrase_seq, 1);
        }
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
    fn a_different_explicit_wake_cannot_spend_an_armed_window_on_a_command() {
        let inner = Inner::new();
        inner.set_listening("fixture", "Listening");
        let mut rx = inner.events.subscribe();
        inner.on_result("Puff co");
        assert!(inner.status().wake_armed);
        inner.on_result("Carta open settings");
        assert!(!inner.status().wake_armed);
        assert!(rx.try_recv().is_err());
        assert!(inner.status().detail.contains("different wake word"));
        inner.on_result("Puff co");
        inner.on_result("open settings");
        assert_eq!(rx.try_recv().unwrap().command, VoiceCommand::OpenTab("settings".into()));
    }

    #[test]
    fn hud_geometry_and_inactive_family_edits_do_not_consume_wake() {
        let inner = Inner::new();
        inner.set_listening("fixture", "Listening");
        let mut rx = inner.events.subscribe();
        inner.on_result("Puffco");
        assert!(inner.status().wake_armed);

        let mut next = inner.prefs();
        next.hud_anchor = "bottom_left".into();
        next.hud_offset = [12, -4];
        next.carta_wake_word = Some("opal assistant".into());
        // Current active resolved wake remains Puffco.
        assert!(inner.prefs().same_recognition_options(&next));
        inner.set_prefs(next);
        assert!(inner.status().wake_armed);
        inner.on_result("open appearance");
        assert_eq!(rx.try_recv().unwrap().command, VoiceCommand::OpenTab("appearance".into()));

        inner.on_result("Puffco");
        assert!(inner.status().wake_armed);
        let mut next = inner.prefs();
        next.phrase_window_ms = 6_000;
        assert!(!inner.prefs().same_recognition_options(&next));
        inner.set_prefs(next);
        assert!(!inner.status().wake_armed);
        inner.on_result("open settings");
        assert!(rx.try_recv().is_err());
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
