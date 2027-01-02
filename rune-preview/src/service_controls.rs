//! Explicit native service controls. Runtime observations are separate from persisted preferences.
pub(crate) mod hands_free;
use crate::hud_native::{HudPlacement, HudPlacementAnchor};
use crate::live_service_host_candidate::{HostReply, HostRequest, HostStatus};
use crate::physical_control_render::{RenderControl, now_ms};
use crate::service_lifecycle::{ApiConfig, LocalPage, LocalVoiceReview, Phase, Ticket, TimedVoiceScope, VoiceStartScope, VoiceConfig, VoiceProvider, VoiceRoute};
use crate::{
    DIM, MUTED, State, TEXT, ca, interactive_feedback, label as base_label, palette::Palette,
    pill,
};
use dewpoint_core::engine::PhysicalDeviceScope;
use dewpoint_voice::{
    clamp_dab_duration, wake_word, VoicePrefs, VoiceReviewDecision, VoiceStartMode, VoiceState, VoiceStatusQuery,
    MAX_PHRASE_WINDOW_MS, MIN_PHRASE_WINDOW_MS, PHRASE_WINDOW_STEP_MS,
};
use rune::{El, Tx, TextEdit, TextStyle, col, el, row};
use std::time::{Duration, Instant};

/// A live recognizer needs prompt event/status draining; other services retain
/// the slower cadence. Never schedule background service polls while quiescent.
fn service_poll_interval(
    api_running: bool, voice_running: bool, voice_state: Option<VoiceState>, closing: bool,
) -> Option<Duration> {
    if closing || !(api_running || voice_running) { return None; }
    if voice_running && voice_state == Some(VoiceState::Listening) {
        Some(Duration::from_millis(100))
    } else {
        Some(Duration::from_millis(350))
    }
}

/// A live microphone's continuously changing meter is rendered only in
/// Settings. Keep the newest raw status for subsequent views and voice logic,
/// but do not repaint the entire idle Control Deck for hidden meter activity.
fn host_status_paint_changed(old: Option<&HostStatus>, new: &HostStatus, show_meter: bool) -> bool {
    let Some(old) = old else { return true; };
    if show_meter { return old != new; }
    let mut comparable=old.clone();
    if let (Some(prior),Some(next))=(comparable.voice_status.as_mut(),new.voice_status.as_ref()) {
        prior.input_level=next.input_level;
    }
    comparable != *new
}

/// A resident voice-output model belongs only to an accepted live listening
/// state and an enabled spoken-reply preference. An in-flight mute/stop wins
/// over the previous listening snapshot, so stale status cannot rewarm it.
fn tts_can_reside(live: bool, replies_enabled: bool, host: Option<&HostStatus>, pending: Option<&HostRequest>) -> bool {
    live && replies_enabled
        && !matches!(pending, Some(HostRequest::Mute(true)|HostRequest::Voice(None)|HostRequest::RetryVoiceRelease))
        && host.is_some_and(|h| !h.closing
            && matches!(&h.voice, Phase::Running { config,.. } if config.provider.is_local())
            && h.voice_status.as_ref().is_some_and(|v|v.state==VoiceState::Listening))
}

fn current_voice_prefs(s: &State) -> VoicePrefs {
    s.service_ui
        .status
        .as_ref()
        .map(|h| h.voice_prefs.clone())
        .unwrap_or_default()
}
fn carta_family(s: &State) -> bool { s.bridge.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta }
struct WakeEditor { carta: bool, edit: TextEdit, pending: Option<VoicePrefs> }
impl std::fmt::Debug for WakeEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_struct("WakeEditor").field("carta", &self.carta).finish_non_exhaustive() }
}
fn label(value: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    base_label(value, size, weight, color)
        .wrap_anywhere()
        .min_w(0.0)
}
#[path = "preference_model.rs"]
mod preference_model;
#[path = "preference_ui.rs"]
mod preference_ui;
pub use preference_ui::{api_port_editor, mic_picker};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceLane {
    Api,
    Voice,
}
#[derive(Debug)]
struct ServiceFeedback {
    label: String,
    state: FeedbackState,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeedbackState {
    Pending,
    Confirmed,
    Denied,
    Unconfirmed,
}
fn action_lane(action: &HostRequest) -> Option<ServiceLane> {
    match action {
        HostRequest::Api(_) => Some(ServiceLane::Api),
        HostRequest::Voice(_)
        | HostRequest::Mute(_)
        | HostRequest::VoicePrefs(_)
        | HostRequest::RetryVoiceRelease => Some(ServiceLane::Voice),
        HostRequest::EnumerateInputs | HostRequest::Poll => None,
    }
}
fn pending_label(action: &HostRequest) -> &'static str {
    match action {
        HostRequest::Api(Some(config)) if config.writes_enabled => "Starting local API with writes...",
        HostRequest::Api(Some(_)) => "Starting read-only local API...",
        HostRequest::Api(None) => "Stopping local API...",
        HostRequest::Voice(Some(_)) => "Starting microphone...",
        HostRequest::Voice(None) => "Stopping microphone...",
        HostRequest::Mute(true) => "Muting microphone...",
        HostRequest::Mute(false) => "Unmuting microphone...",
        HostRequest::VoicePrefs(_) => "Applying voice options...",
        HostRequest::RetryVoiceRelease => "Verifying microphone release...",
        HostRequest::EnumerateInputs | HostRequest::Poll => "Checking service...",
    }
}
fn service_receipt(action: &HostRequest, reply: &HostReply) -> ServiceFeedback {
    if let Err(error) = &reply.result {
        return ServiceFeedback {
            label: format!("Request denied: {error:?}"),
            state: FeedbackState::Denied,
        };
    }
    let status = &reply.status;
    let exact = !status.closing
        && match action {
            HostRequest::Api(Some(wanted)) => {
                matches!(&status.api, Phase::Running { config, .. } if config == wanted)
                    && reply.api_publication_errors.is_empty()
            }
            HostRequest::Api(None) => {
                matches!(status.api, Phase::Off) && reply.api_publication_errors.is_empty()
            }
            HostRequest::Voice(Some(wanted)) => {
                matches!(&status.voice, Phase::Running { config, .. } if config == wanted)
                    && status
                        .voice_status
                        .as_ref()
                        .is_some_and(|v| v.state == dewpoint_voice::VoiceState::Listening)
            }
            HostRequest::Voice(None) | HostRequest::RetryVoiceRelease => {
                matches!(status.voice, Phase::Off)
            }
            HostRequest::Mute(muted) => {
                matches!(status.voice, Phase::Running { .. })
                    && status.voice_status.as_ref().is_some_and(|v| {
                        if *muted {
                            v.state == dewpoint_voice::VoiceState::Muted
                        } else {
                            v.state == dewpoint_voice::VoiceState::Listening
                        }
                    })
            }
            HostRequest::VoicePrefs(wanted) => status.voice_prefs == *wanted,
            HostRequest::Poll | HostRequest::EnumerateInputs => false,
        };
    if exact {
        ServiceFeedback {
            label: "Last change confirmed by service".into(),
            state: FeedbackState::Confirmed,
        }
    } else {
        ServiceFeedback {
            label: "Request not confirmed; check reported service state".into(),
            state: FeedbackState::Unconfirmed,
        }
    }
}
fn feedback_view(p: Palette, key: &'static str, feedback: &ServiceFeedback) -> El {
    let color = match feedback.state {
        FeedbackState::Confirmed => p.primary,
        FeedbackState::Pending | FeedbackState::Unconfirmed => 0xfbbf24,
        FeedbackState::Denied => 0xf87171,
    };
    label(feedback.label.as_str(), 11.5, 550., color)
        .role("status")
        .key(key)
}
/// Keep the newest owner-requested HUD placement while a serialized host
/// request is in flight. Compose its save against the latest observed prefs,
/// not a stale copy that could undo a new wake setting.
#[derive(Debug, Default)]
struct HudPreferenceQueue(Option<HudPlacement>);
impl HudPreferenceQueue {
    fn remember(&mut self, placement: HudPlacement) {
        self.0 = Some(placement);
    }
    fn follows_receipt(&self) -> bool {
        self.0.is_none()
    }
    fn take_for_save(&mut self, current: &VoicePrefs) -> Option<VoicePrefs> {
        let placement = self.0.take()?;
        let mut next = current.clone();
        placement.write_prefs(&mut next);
        (next != *current).then_some(next)
    }
}

/// A single explicitly authorized setup continuation. Equality to the
/// original saved selection ensures an asynchronous install cannot start a
/// different microphone after a preference change. No setup is persisted.
#[derive(Debug, PartialEq, Eq)]
struct VoiceAutoSetup {
    ticket: u64,
    saved_endpoint: Option<String>,
}
impl VoiceAutoSetup {
    fn matches_endpoint(&self, current: Option<&str>) -> bool {
        self.saved_endpoint.as_deref() == current
    }
}
/// UI-only one-use lease. Original scope is never replaced by fresh
/// recognition or a new profile. The only commit is the manual scoped start.
#[derive(Debug)]
struct PendingVoiceStart {
    scope:VoiceStartScope,
    armed_at:Instant,
    action_revision:u64,
    wake_word:String,
    wake_required:bool,
    mode:VoiceStartMode,
    last_seconds:u64,
}
impl PendingVoiceStart {
    fn seconds(&self,now:Instant)->u64 {
        self.scope.deadline.saturating_duration_since(now).as_millis().div_ceil(1000).min(8) as u64
    }
    fn valid_decision(&self,generation:Ticket,emitted_at:Instant,utterance_started_at:Instant,now:Instant)->bool {
        generation==self.scope.generation && utterance_started_at>self.armed_at
            && emitted_at>=utterance_started_at && emitted_at>self.scope.emitted_at
            && emitted_at<self.scope.deadline && now>=emitted_at && now<self.scope.deadline
            && now.saturating_duration_since(emitted_at)<=Duration::from_secs(2)
    }
    fn message(&self,now:Instant)->String {
        if self.wake_required {
            format!("Confirm active-profile start: {}. Say \"{}, confirm start\" within {} s, or say \"{}, cancel start\". Nothing has started.",self.scope.summary(),self.wake_word,self.seconds(now),self.wake_word)
        } else {
            format!("Confirm active-profile start: {}. Say \"confirm start\" within {} s, or say \"cancel start\". Nothing has started.",self.scope.summary(),self.seconds(now))
        }
    }
}
/// A stop-only lease exists only after the app queued the exact scoped
/// Start; it never grants heat, profile, or adjustment permission.
#[derive(Debug)]
struct VoiceStopGrace {
    scope:VoiceStartScope,
    start_action:crate::core_bridge::ActionId,
    action_revision:u64,
    accepted_by_core:bool,
    observed_session:Option<String>,
}
impl VoiceStopGrace {
    fn matches(&mut self,s:&dewpoint_core::snapshot::Snapshot,now:Instant,revision:Option<u64>,start_pending:bool)->bool {
        if revision!=Some(self.action_revision)||(!start_pending&&!self.accepted_by_core)
            || !self.scope.stop_grace_scope_matches(s,now){return false;}
        let current=s.session.started_at.as_deref();
        if let Some(bound)=self.observed_session.as_deref(){
            if current.is_some_and(|id|id!=bound)||(!s.live.stale&&current.is_none()){return false;}
            if !s.live.stale&&!s.session.active&&!s.live.heating&&!s.live.state.is_heating()&&!start_pending{return false;}
        } else if let Some(current)=current.filter(|id|Some(*id)!=self.scope.prior_session_start()) {
            self.observed_session=Some(current.to_owned());
        }
        true
    }
}
#[derive(Debug, Default)]
pub struct ServiceUi {
    pub(crate) navigator: hands_free::Navigator,
    pub status: Option<HostStatus>,
    pub(crate) toggle_feedback: crate::settings_view_model::ToggleFeedback,
    pending_control: Option<HostRequest>,
    api_feedback: Option<ServiceFeedback>,
    voice_feedback: Option<ServiceFeedback>,
    pub preferences: preference_ui::PreferencesUi,
    pub note: Option<String>,
    // Independent from routine Poll receipts; the last spoken command disposition
    // remains visible until another voice command or an explicit service change.
    voice_route_note: Option<String>,
    hud_preference_queue: HudPreferenceQueue,
    alias:Option<TextEdit>, alias_target:usize, vocab:Option<TextEdit>,
    wake_editor: Option<WakeEditor>,
    practice: Option<TextEdit>,
    // Recognizer generations own their phrase sequence; remember whether
    // capture was active so muted text cannot replay after unmute.
    last_heard: Option<(u64, u64, bool)>,
    last_poll: Option<Instant>,
    status_bootstrap_attempted: bool,
    // Set as soon as explicit start is admitted, and held through unknown
    // release. A model mutation must not race the local decoder process.
    local_voice_held: bool,
    voice_auto_setup: Option<VoiceAutoSetup>,
    voice_start_pending: Option<PendingVoiceStart>,
    voice_stop_grace:Option<VoiceStopGrace>,
    last_voice_start_proposal:Option<(Ticket,Instant)>,
    last_voice_lighting_review:Option<(Ticket,Instant)>,
    voice_physical_actions: std::collections::BTreeMap<crate::core_bridge::ActionId,(Ticket,&'static str)>,
    routes: Vec<VoiceRoute>,
}
impl ServiceUi {
    /// The quiescent cadence deliberately stops after observing Off. It
    /// must not also prevent the first read-only status request that restores
    /// persisted wake settings and HUD placement into this UI.
    fn needs_initial_status(&self, owned_live: bool, request_pending: bool) -> bool {
        owned_live && !request_pending && self.status.is_none() && !self.status_bootstrap_attempted
    }

    fn observe_voice_provider(&mut self, phase: &Phase<VoiceConfig>, status_present: bool) {
        match phase {
            Phase::Starting { config, .. } | Phase::Running { config, .. } | Phase::Stopping { config, .. } =>
                self.local_voice_held = config.provider.is_local(),
            Phase::Off | Phase::Failed { .. } if !status_present => self.local_voice_held = false,
            // Unconfirmed does not provide release proof.
            _ => {}
        }
    }

    pub(crate) fn control_pending(&self) -> bool {
        self.pending_control.is_some()
    }
    fn put_feedback(&mut self, lane: ServiceLane, feedback: ServiceFeedback) {
        match lane {
            ServiceLane::Api => self.api_feedback = Some(feedback),
            ServiceLane::Voice => self.voice_feedback = Some(feedback),
        }
    }
}
/// Voice is always opt-in. An unset preference follows the verified Windows
/// default; a saved endpoint must remain exact and never falls back.
fn local_voice_can_begin(s: &State) -> bool {
    s.can_live_services() && !s.bridge.service_pending() && !s.service_ui.local_voice_held
        && s.service_ui.voice_auto_setup.is_none() && !s.service_ui.preferences.pending()
        && s.service_ui.status.as_ref().is_some_and(|h|
            !h.closing && matches!(h.voice, Phase::Off) && h.voice_status.is_none())
}
fn local_whisper_start_config(s: &State) -> Option<VoiceConfig> {
    if !local_voice_can_begin(s) { return None; }
    let model = s.ai.as_ref()?.local_whisper_model()?;
    let snap = s.bridge.snapshot();
    let endpoint = snap.settings.voice_input.as_ref().map(|v| v.id.clone());
    if endpoint.as_ref().is_some_and(|v| v.trim().is_empty()) { return None; }
    Some(VoiceConfig {input_id: endpoint, online_dictation: false,
        provider: VoiceProvider::LocalWhisper(model)})
}
impl State {
    pub(crate) fn local_whisper_voice_owned(&self) -> bool {
        self.service_ui.local_voice_held || self.service_ui.voice_auto_setup.is_some()
    }
    #[cfg(test)]
    pub(crate) fn install_voice_setup_fixture_for_header_test(&mut self) {
        let (ai,ticket)=crate::ai_controls::AiService::voice_setup_fixture();
        self.ai=Some(ai);
        self.service_ui.voice_auto_setup=Some(VoiceAutoSetup{ticket,saved_endpoint:None});
    }
    pub(crate) fn voice_auto_setup_pending(&self) -> bool {
        self.service_ui.voice_auto_setup.is_some()
    }
    fn voice_setup_feedback(&mut self, label: String, state: FeedbackState) {
        self.service_ui.put_feedback(ServiceLane::Voice, ServiceFeedback {label:label.clone(),state});
        self.service_ui.note = Some(label);
    }
    fn start_default_voice_setup(&mut self) {
        if !local_voice_can_begin(self) { return; }
        let Some(ai) = self.ai.as_mut() else {
            self.voice_setup_feedback("Local Whisper setup is unavailable. Restart Dewpoint and retry Enable Hands-Free.".into(), FeedbackState::Denied);
            return;
        };
        let endpoint = self.bridge.snapshot().settings.voice_input.as_ref().map(|v| v.id.clone());
        // Even a preinstalled tier is checked by the same setup job. A missing
        // model is installed only after this explicit click.
        match ai.request_voice_auto_setup() {
            Ok(ticket) => {
                self.service_ui.voice_auto_setup = Some(VoiceAutoSetup {ticket,saved_endpoint:endpoint});
                self.voice_setup_feedback("Preparing local Whisper. Microphone is still off.".into(), FeedbackState::Pending);
            }
            Err(error) => self.voice_setup_feedback(format!("Whisper setup could not start: {error}"),FeedbackState::Denied),
        }
    }
    pub(crate) fn cancel_default_voice_setup(&mut self) {
        if let Some(setup) = self.service_ui.voice_auto_setup.take() {
            if let Some(ai)=&mut self.ai { ai.cancel_voice_auto_setup(setup.ticket); }
            self.voice_setup_feedback("Whisper setup cancelled. Microphone remains off.".into(),FeedbackState::Denied);
        }
    }
    fn poll_default_voice_setup(&mut self) -> bool {
        let Some(setup) = self.service_ui.voice_auto_setup.as_ref() else { return false; };
        let snapshot = self.bridge.snapshot();
        if !self.can_live_services() || self.service_ui.preferences.pending()
            || !self.service_ui.status.as_ref().is_some_and(|h| !h.closing && matches!(h.voice,Phase::Off) && h.voice_status.is_none())
            || !setup.matches_endpoint(snapshot.settings.voice_input.as_ref().map(|v|v.id.as_str())) {
            self.cancel_default_voice_setup();
            self.voice_setup_feedback("Voice setup stopped because the microphone selection or service changed. Enable Hands-Free again to retry.".into(),FeedbackState::Denied);
            return true;
        }
        if self.bridge.service_pending() { return false; }
        let Some(result) = self.ai.as_mut().and_then(|ai| ai.take_voice_auto_setup_result(setup.ticket)) else { return false; };
        // Take the authorization before dispatch, never retry or auto-resume.
        self.service_ui.voice_auto_setup = None;
        match result {
            Ok(model) => {
                if let Some(config) = local_whisper_start_config(self).filter(|c| c.provider==VoiceProvider::LocalWhisper(model)) {
                    self.request_live_service(HostRequest::Voice(Some(config)));
                } else {
                    self.voice_setup_feedback("Whisper setup changed before capture; microphone stayed off. Enable Hands-Free again.".into(),FeedbackState::Denied);
                }
            }
            Err(error) => self.voice_setup_feedback(format!("Whisper setup failed: {error}. Microphone stayed off."),FeedbackState::Denied),
        }
        true
    }
    pub(crate) fn can_live_services(&self) -> bool {
        self.live_launch && self.bridge.has_live_services() && !self.bridge.is_closed()
    }
    pub(crate) fn request_live_service(&mut self, action: HostRequest) {
        if !matches!(&action,HostRequest::Poll) {self.cancel_pending_voice_start("A service control changed.");}
        if self.voice_auto_setup_pending() && matches!(&action, HostRequest::Voice(_)|HostRequest::Mute(_)|HostRequest::RetryVoiceRelease) {
            self.service_ui.note = Some("Cancel Whisper setup before changing the microphone service.".into());
            return;
        }
        if matches!(&action, HostRequest::Voice(Some(_))) && self.ai.as_ref().is_some_and(|ai| ai.capture_pending()) {
            self.service_ui.note = Some("Local recording is still running. Cancel or finish it before enabling hands-free voice recognition.".into());
            return;
        }
        if !self.can_live_services() {
            return;
        }
        let lane = action_lane(&action);
        if self.bridge.service_pending() {
            // A background Poll may win between rendering an enabled control
            // and the click. Report the dropped request, rather than making
            // the control appear broken or queueing a stale physical action.
            if let Some(lane) = lane {
                let label = "Service busy checking status. Try again when the control is available.".to_string();
                self.service_ui.put_feedback(lane, ServiceFeedback { label: label.clone(), state: FeedbackState::Denied });
                self.service_ui.note = Some(label);
            }
            return;
        }
        if matches!(&action, HostRequest::VoicePrefs(_)) && self.service_ui.status.is_none() {
            // This full-document write must be composed against the observed
            // saved prefs, never the provisional UI defaults at startup.
            let label = "Saved voice options are not loaded yet. Check service status before editing.".to_string();
            self.service_ui.put_feedback(ServiceLane::Voice, ServiceFeedback { label: label.clone(), state: FeedbackState::Denied });
            self.service_ui.note = Some(label);
            return;
        }
        if let HostRequest::Voice(Some(config)) = &action {
            let denied = if config.provider.is_local() {
                if local_whisper_start_config(self).as_ref() != Some(config) {
                    Some("Local Whisper needs stopped voice and a ready enabled speech model.")
                } else { None }
            } else if self.local_whisper_voice_owned() {
                Some("Stop Local Whisper and verify microphone release before switching providers.")
            } else { None };
            if let Some(message) = denied {
                self.service_ui.put_feedback(ServiceLane::Voice, ServiceFeedback {
                    label: message.into(), state: FeedbackState::Denied,
                });
                self.service_ui.note = Some(message.into());
                return;
            }
        }
        let clear_disposition = match &action {
            HostRequest::VoicePrefs(wanted) => {
                let carta = carta_family(self);
                !current_voice_prefs(self).for_family(carta)
                    .same_recognition_options(&wanted.for_family(carta))
            }
            _ => lane == Some(ServiceLane::Voice),
        };
        match self.bridge.request_service(action.clone()) {
            Ok(()) => {
                if self.live_launch && matches!(&action,HostRequest::Mute(true)|HostRequest::Voice(None)|HostRequest::RetryVoiceRelease) {
                    dewpoint_rune_preview::local_tts::maintain_for(dewpoint_rune_preview::local_tts::Provider::Pocket,false);
                    dewpoint_rune_preview::local_tts::interrupt();
                }
                if matches!(&action, HostRequest::Poll) {
                    self.service_ui.status_bootstrap_attempted = true;
                    self.service_ui.last_poll = Some(Instant::now());
                }
                if let Some(lane) = lane {
                    if clear_disposition {
                        self.service_ui.voice_route_note = None;
                        self.service_ui.routes.clear();
                    }
                    if matches!(&action, HostRequest::Voice(Some(config)) if config.provider.is_local()) {
                        self.service_ui.local_voice_held = true;
                    }
                    self.service_ui.put_feedback(
                        lane,
                        ServiceFeedback {
                            label: pending_label(&action).into(),
                            state: FeedbackState::Pending,
                        },
                    );
                    self.service_ui.pending_control = Some(action);
                }
                self.service_ui.note = Some("Service request pending...".into());
            }
            Err(e) => {
                if let Some(lane) = lane {
                    self.service_ui.put_feedback(
                        lane,
                        ServiceFeedback {
                            label: format!("Request failed: {e}"),
                            state: FeedbackState::Denied,
                        },
                    );
                }
                self.service_ui.note = Some(e);
            }
        }
    }
    pub(crate) fn poll_service_receipt(&mut self) -> bool {
        let Some(result) = self.bridge.poll_service() else {
            return false;
        };
        let action = self.service_ui.pending_control.take();
        // Explicit controls and Settings admission affordances must reflect
        // completion even if the service state itself did not change. Other
        // pages should sleep after indistinguishable background polls.
        let mut changed = action.is_some() || self.page==6;
        match result {
            Ok(mut reply) => {
                changed |= host_status_paint_changed(self.service_ui.status.as_ref(), &reply.status, self.page==6)
                    || reply.result.is_err() || reply.inputs.is_some() || !reply.routes.is_empty()
                    || !reply.api_publication_errors.is_empty();
                let previous_note=self.service_ui.note.clone();
                let previous_voice_held=self.service_ui.local_voice_held;
                if let Some(action) = &action {
                    if let Some(lane) = action_lane(action) {
                        self.service_ui
                            .put_feedback(lane, service_receipt(action, &reply));
                    }
                }
                // Keep the draft until the exact explicit save is acknowledged,
                // and release the pending lock if the host rejects the request.
                if let Some(editor)=self.service_ui.wake_editor.as_mut() {
                    if let Some(wanted)=editor.pending.take() {
                        if matches!(&action,Some(HostRequest::VoicePrefs(p)) if *p==wanted)
                            && reply.result.is_ok() && reply.status.voice_prefs==wanted {
                            self.service_ui.wake_editor=None;
                        } else if !matches!(&action,Some(HostRequest::VoicePrefs(_))) {
                            editor.pending=Some(wanted);
                        }
                    }
                }
                self.service_ui.preferences.observe_service(&mut reply);
                let fresh_status = self.service_ui.status.is_none()
                    || matches!(action, Some(HostRequest::VoicePrefs(_)));
                if fresh_status && self.service_ui.hud_preference_queue.follows_receipt() {
                    self.hud_lifecycle
                        .set_placement(HudPlacement::from_prefs(&reply.status.voice_prefs));
                }
                let generation = |host: &HostStatus| match &host.voice {
                    Phase::Running { generation, .. } if !host.closing => Some(*generation),
                    _ => None,
                };
                let old_generation = self.service_ui.status.as_ref().and_then(generation);
                let new_generation = generation(&reply.status);
                let old_listening = self.service_ui.status.as_ref().and_then(|h| h.voice_status.as_ref())
                    .is_some_and(|v| v.state == VoiceState::Listening);
                let new_listening = reply.status.voice_status.as_ref().is_some_and(|v| v.state == VoiceState::Listening);
                // A denied mute must not reset pause or stale a readback while
                // capture is still confirmed active. Reset only on observation.
                if old_generation != new_generation || (old_listening && !new_listening) {
                    self.service_ui.navigator.reset_voice_session();
                }
                self.service_ui.observe_voice_provider(&reply.status.voice, reply.status.voice_status.is_some());
                self.service_ui.status = Some(reply.status);
                if let Err(e) = reply.result {
                    self.service_ui.note = Some(format!("Service request denied: {e:?}"));
                } else if !reply.api_publication_errors.is_empty() {
                    self.service_ui.note = Some(format!(
                        "API state publication failed: {:?}",
                        reply.api_publication_errors
                    ));
                } else {
                    self.service_ui.note = None;
                }
                changed |= previous_note != self.service_ui.note || previous_voice_held != self.service_ui.local_voice_held;
                self.service_ui.routes.extend(reply.routes);
            }
            Err(e) => {
                changed = true;
                if matches!(&action,Some(HostRequest::VoicePrefs(_))) {
                    if let Some(editor)=&mut self.service_ui.wake_editor { editor.pending=None; }
                }
                if let Some(lane) = action.as_ref().and_then(action_lane) {
                    self.service_ui.put_feedback(
                        lane,
                        ServiceFeedback {
                            label: format!("Service worker unavailable: {e:?}"),
                            state: FeedbackState::Denied,
                        },
                    );
                }
                self.service_ui.preferences.service_error();
                self.service_ui.note = Some(format!("Service worker unavailable: {e:?}"));
            }
        }
        changed
    }
    fn update_voice_guidance(&mut self, generation: Option<u64>, now: Instant) -> bool {
        let Some((generation, host, voice)) = generation.and_then(|generation| {
            let host = self.service_ui.status.as_ref()?;
            let voice = host.voice_status.as_ref()?;
            matches!(&host.voice, Phase::Running { config, .. } if config.provider.is_local())
                .then_some((generation, host, voice))
        }) else {
            return self.service_ui.last_heard.take().is_some() && self.service_ui.voice_route_note.take().is_some();
        };
        let listening = voice.state == VoiceState::Listening;
        let seq = voice.last_phrase_seq;
        let previous = self.service_ui.last_heard;
        if let Some((owner, observed, was_listening)) = previous {
            if owner == generation && (seq < observed || (seq == observed && listening == was_listening)) {
                return false;
            }
        }
        self.service_ui.last_heard = Some((generation, seq, listening));
        let changed = self.service_ui.voice_route_note.take().is_some();
        // Advance the watermark while muted and never re-interpret a cached
        // phrase on a state change without a newer transcript.
        if !listening || previous.is_some_and(|(owner, observed, _)| owner == generation && seq <= observed) {
            return changed;
        }
        let Some(phrase) = voice.last_phrase.as_deref() else { return changed; };
        if voice.last_command.is_some() || voice.wake_armed || voice.partial_phrase.is_some()
            || self.service_ui.navigator.paused || self.service_ui.voice_start_pending.is_some()
        {
            return changed;
        }
        let mut prefs = host.voice_prefs.clone();
        prefs.wake_word.clone_from(&voice.wake_word);
        prefs.wake_enabled = voice.wake_enabled;
        if let Some(hint) = dewpoint_voice::retry_hint(phrase, &prefs) {
            self.hud_subtitle.set_voice_result(generation, &hint, now);
            self.service_ui.voice_route_note = Some(hint);
            return true;
        }
        changed
    }

    pub(crate) fn poll_service_runtime(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.poll_default_voice_setup();
        if self.voice_auto_setup_pending() { tx.wake_after(Duration::from_millis(100)); }
        if self.live_launch {
            let active=tts_can_reside(self.can_live_services(),self.experience.setting("voice")!=0,self.service_ui.status.as_ref(),self.service_ui.pending_control.as_ref());
            dewpoint_rune_preview::local_tts::maintain_for(dewpoint_rune_preview::local_tts::Provider::Pocket,active);
        }
        let now = Instant::now();
        let voice_generation = self.service_ui.status.as_ref().and_then(|h| {
            match &h.voice {
                Phase::Running { generation, .. } if !h.closing => Some(generation.caption_generation()),
                _ => None,
            }
        });
        self.hud_subtitle.observe_voice(
            voice_generation,
            self.service_ui
                .status
                .as_ref()
                .and_then(|h| h.voice_status.as_ref()),
            now,
        );
        changed |= self.update_voice_guidance(voice_generation, now);
        if self.step_timed_dab() {
            changed = true;
        }
        if self.timed_dab.is_some() {
            tx.wake_after(Duration::from_millis(350));
        }
        changed|=self.poll_pending_voice_start(now,tx);
        self.poll_voice_stop_grace(now);
        #[cfg(windows)] if self.live_launch && (self.service_ui.status.as_ref().and_then(|h|h.voice_status.as_ref()).is_some_and(|v|v.partial_phrase.is_some()) || !self.service_ui.routes.is_empty()){dewpoint_rune_preview::interrupt();}
        for route in std::mem::take(&mut self.service_ui.routes) {
            // Any other accepted voice command consumes the old confirmation.
            // A repeated proposal cannot silently extend or re-arm the same lease.
            if self.service_ui.navigator.paused && !hands_free::allowed_while_paused(&route) {
                self.cancel_pending_voice_start("Hands-Free is paused.");
                let message = "Hands-Free paused. Say resume hands free to continue.";
                self.service_ui.voice_route_note = Some(message.into());
                if let Some(generation) = voice_generation {
                    self.hud_subtitle.set_voice_result(generation, message, now);
                }
                self.speak_navigation(message);
                changed = true;
                continue;
            }
            let repeating = matches!(&route, VoiceRoute::HandsFree(dewpoint_voice::HandsFree::Repeat));
            let cancelling = matches!(&route, VoiceRoute::HandsFree(dewpoint_voice::HandsFree::Cancel));
            let narrate = matches!(&route, VoiceRoute::HandsFree(_) | VoiceRoute::OpenPage(_)
                | VoiceRoute::OpenDevicePicker | VoiceRoute::ShowShortcuts | VoiceRoute::CloseDialog
                | VoiceRoute::OpenCommandPalette | VoiceRoute::OpenHud | VoiceRoute::CloseHud
                | VoiceRoute::NextTheme | VoiceRoute::PreviousTheme | VoiceRoute::SetPreference { .. }
                | VoiceRoute::SetTextSize(_) | VoiceRoute::SetReplyLength(_) | VoiceRoute::ShowScores
                | VoiceRoute::OpenLastSession | VoiceRoute::FilterHistory(_) | VoiceRoute::UnknownPage);
            let followup_stop=matches!(&route,VoiceRoute::LocalPhysicalReview(r) if r.is_stop_followup());
            let other=!followup_stop&&!matches!(&route,VoiceRoute::LocalStartDecision{..}|VoiceRoute::LocalStartInvalidated(_));
            let repeat=self.service_ui.voice_start_pending.is_some() && matches!(&route,VoiceRoute::LocalPhysicalReview(r) if r.command==dewpoint_voice::VoiceCommand::StartSession);
            let cancelled_start = other && self.cancel_pending_voice_start("An intervening voice command cancelled the prior start.");
            let disposition = if cancelling && cancelled_start {
                "Start confirmation cancelled. Nothing was started.".into()
            } else if repeat {
                if let VoiceRoute::LocalPhysicalReview(r)=&route {
                    self.service_ui.last_voice_start_proposal=Some((r.generation,r.emitted_at()));
                }
                "Repeated start cancelled the earlier confirmation. Repeat a new start request only if you still intend to start.".into()
            } else {match route {
                VoiceRoute::HandsFree(action) => self.hands_free_action(action, tx),
                VoiceRoute::OpenPage(p) => {
                    let (page, label) = voice_page(p);
                    self.page(page);
                    self.voice_open_primary();
                    format!("Opened {label}.")
                }
                VoiceRoute::ReadStatus(query) => {
                    let snapshot=self.bridge.snapshot();
                    let answer=if query==VoiceStatusQuery::Theme {
                        format!("Theme: {}.", crate::THEMES[self.theme].name)
                    } else {
                        crate::insights::history_answer(&mut self.experience,&snapshot.sessions,query,Instant::now()).unwrap_or_else(||voice_status_summary(query,&snapshot,now_ms()))
                    };
                    let spoken = status_speech(query, &snapshot, &answer, self.experience.setting("voice"))
                        .map(|text| self.experience.reply(text));
                    self.remember_and_speak(&answer, spoken);
                    answer
                },
                route @ (VoiceRoute::SetTheme(_) | VoiceRoute::NextTheme | VoiceRoute::PreviousTheme
                    | VoiceRoute::SetPreference { .. } | VoiceRoute::SetTextSize(_) | VoiceRoute::SetReplyLength(_)
                    | VoiceRoute::OpenDevicePicker | VoiceRoute::ShowShortcuts | VoiceRoute::OpenCommandPalette
                    | VoiceRoute::CloseDialog | VoiceRoute::ShowDailyChallenge | VoiceRoute::OpenLastSession
                    | VoiceRoute::FilterHistory(_)) => self.apply_voice_app_route(&route).unwrap_or_default(),
                VoiceRoute::OpenHud => {
                    if !self.hud_lifecycle.wants_open() {
                        self.toggle_hud(tx);
                        if self.hud_lifecycle.wants_open() {
                            "HUD open requested; waiting for the window.".into()
                        } else {
                            "HUD could not be opened yet; try the HUD button.".into()
                        }
                    } else {
                        "HUD is already open.".into()
                    }
                }
                VoiceRoute::CloseHud => {
                    if self.hud_lifecycle.wants_open() {
                        self.toggle_hud(tx);
                        if !self.hud_lifecycle.wants_open() {
                            "HUD close requested.".into()
                        } else {
                            "HUD close request could not be queued; try the HUD button.".into()
                        }
                    } else {
                        "HUD is already closed.".into()
                    }
                }
                VoiceRoute::ShowScores => {
                    self.page(4);
                    self.experience.lab.tab=crate::intelligence::Tab::Recent;
                    self.voice_open_primary();
                    "Opened Session History.".into()
                }
                VoiceRoute::MoveHud(pos) => {
                    self.move_hud_to_anchor(HudPlacementAnchor::from_voice(pos), tx)
                }
                VoiceRoute::NudgeHud { dx, dy } => self.nudge_hud_pixels(dx, dy),
                VoiceRoute::ResetHudPosition => self.reset_hud_position(tx),
                VoiceRoute::StartDabTimed { duration_s, scope } => {
                    if self.local_whisper_voice_owned() {
                        "Local Whisper cannot request timed heating. No device action was sent.".into()
                    } else { self.start_dab_timed(duration_s, &scope) }
                }
                VoiceRoute::LocalVoiceNotApplied(command) => {
                    format!("Local Whisper recognized: {}. Device commands are not applied in this mode.", dewpoint_voice::command_label(&command))
                }
                VoiceRoute::LocalPhysicalReview(review) => self.present_local_voice_review(&review,now),
                VoiceRoute::LocalStartDecision {generation,decision,emitted_at,utterance_started_at} => {
                    let Some(message)=self.handle_voice_start_decision(generation,decision,emitted_at,utterance_started_at,now) else {continue;};
                    message
                }
                VoiceRoute::LocalStartInvalidated(generation)=>{
                    if !self.service_ui.voice_start_pending.as_ref().is_some_and(|p|p.scope.generation==generation) {continue;}
                    self.cancel_pending_voice_start("Voice or device context changed.");
                    "Start confirmation cancelled. Nothing was started.".into()
                }
                VoiceRoute::OwnerReview(command) => {
                    // Navigate only. The owner presses the normal scoped device control;
                    // no stale device intent from speech can be applied automatically.
                    let (page, message) = manual_voice_review(&command);
                    if !self.local_whisper_voice_owned()&&self.voice_primary_focused() {self.page(page);}
                    self.action_note = Some(message.clone());
                    message
                }
                VoiceRoute::UnknownPage => "Page not recognized; try Control Deck, Profiles, Settings or Appearance.".into(),
                VoiceRoute::VoiceAlreadyMuteRequested => "Microphone mute requested; check observed status.".into(),
                VoiceRoute::ExplicitUnmuteRequired => "Use the microphone button to unmute.".into(),
                VoiceRoute::Ignored => continue,
            }};
            if let Some(generation)=voice_generation {
                self.hud_subtitle.set_voice_result(generation,&disposition,now);
            }
            if repeating {
                self.speak_repeat();
            } else if narrate {
                self.speak_navigation(&disposition);
            }
            self.service_ui.voice_route_note = Some(disposition);
            changed = true;
        }
        // Poll once after actual route dispositions, so the HUD can display
        // confirmed navigation or explicit review/denial in this same frame.
        let subtitle_after = self.hud_subtitle.current(now).filter(|v|v.kind==crate::hud_native::HudSubtitleKind::Coach || self.experience.setting("a11y_captions")==0);
        let subtitle_scale = if self.experience.setting("a11y_large") == 1 || self.experience.setting("type_size") == 2 { 1.2 }
            else if self.experience.setting("type_size") == 1 { 0.92 } else { 1.0 };
        let subtitle_live = subtitle_after.is_some();
        changed |= self.hud_lifecycle.poll_subtitle_scaled(now, subtitle_after, subtitle_scale);
        if subtitle_live || self.hud_lifecycle.wants_open() {
            tx.wake_after(Duration::from_millis(200));
        }
        // Prioritize a queued placement save over background Poll (when safe).
        changed |= self.flush_hud_placement();
        // Restore persisted preferences exactly once on live startup. Poll
        // is observational only; it cannot create capture, API or BLE work.
        if self.service_ui.needs_initial_status(self.can_live_services(), self.bridge.service_pending()) {
            self.service_ui.status_bootstrap_attempted = true;
            self.service_ui.last_poll = Some(now);
            if let Err(e) = self.bridge.request_service(HostRequest::Poll) {
                self.service_ui.note = Some(format!("Could not load saved service options: {e}. Use Check service status to retry."));
            }
            changed = true;
        }
        let interval = self.service_ui.status.as_ref().and_then(|s| {
            service_poll_interval(
                matches!(s.api, Phase::Running { .. }),
                matches!(s.voice, Phase::Running { .. }),
                s.voice_status.as_ref().map(|v| v.state), s.closing,
            )
        });
        if let Some(interval) = interval.filter(|_| self.can_live_services()) {
            let now = Instant::now();
            if !self.bridge.service_pending()
                && self
                    .service_ui
                    .last_poll
                    .is_none_or(|t| now.saturating_duration_since(t) >= interval)
            {
                let _ = self.bridge.request_service(HostRequest::Poll);
                self.service_ui.last_poll = Some(now);
            }
            tx.wake_after(interval);
        }
        changed
    }
    /// The API mode is chosen only by an explicit local start button when the
    /// previously observed owner is Off/Failed. Never persist or infer it.
    fn start_api_service(&mut self, writes_enabled: bool) {
        if !self.can_live_services() { return; }
        if !self.service_ui.status.as_ref().is_some_and(|status|
            !status.closing && matches!(status.api, Phase::Off | Phase::Failed { .. }))
            || self.service_ui.preferences.pending() || self.bridge.service_pending()
        {
            let label = "Stop the API and verify release before choosing its mode.".to_string();
            self.service_ui.put_feedback(ServiceLane::Api, ServiceFeedback { label, state: FeedbackState::Denied });
            return;
        }
        let port = self.bridge.snapshot().settings.api_port;
        let config = if writes_enabled { ApiConfig::with_writes(port) } else { ApiConfig::read_only(port) };
        self.request_live_service(HostRequest::Api(Some(config)));
    }
    fn stop_api_service(&mut self) {
        if self.service_ui.status.as_ref().is_some_and(|status|
            !status.closing && matches!(status.api, Phase::Running { .. }))
        {
            self.request_live_service(HostRequest::Api(None));
        }
    }
    fn toggle_voice_service(&mut self) {
        let stop = self
            .service_ui
            .status
            .as_ref()
            .is_some_and(|s| matches!(s.voice, Phase::Running { .. }));
        if stop {
            self.request_live_service(HostRequest::Voice(None));
        } else {
            self.start_default_voice_setup();
        }
    }

}
fn phase<C>(p: Option<&Phase<C>>) -> &'static str {
    match p {
        None | Some(Phase::Off) => "Off",
        Some(Phase::Running { .. }) => "Running",
        Some(Phase::Starting { .. }) => "Starting",
        Some(Phase::Stopping { .. }) => "Stopping",
        Some(Phase::Failed { .. }) => "Failed",
        Some(Phase::Unconfirmed { .. }) => "Release unconfirmed",
    }
}
fn button(p: Palette, key: &'static str, title: &str, enabled: bool) -> El {
    let prominent = key == "service-voice-toggle" && title != "Stop microphone"
        && !title.starts_with("Stop") || key == "service-api-toggle" && title.contains("Start");
    crate::settings_nav::control_surface(
        el().key(key).role("button").label(title.to_owned()).disabled(!enabled)
            .focusable(enabled).aria_disabled(!enabled).h(34.).px(12.).center()
            .child(label(title, 12., 600., if enabled { TEXT } else { DIM })),
        p, prominent, enabled,
    )
}
pub fn api_controls(p: Palette, s: &State) -> El {
    let phase_ref = s.service_ui.status.as_ref().map(|v| &v.api);
    let running = matches!(phase_ref, Some(Phase::Running { .. }));
    let can_start = matches!(phase_ref, Some(Phase::Off | Phase::Failed { .. }))
        && !s.service_ui.preferences.pending();
    let enabled = s.can_live_services() && !s.bridge.service_pending()
        && s.service_ui.status.as_ref().is_some_and(|status| !status.closing);
    let status_label = match phase_ref {
        Some(Phase::Starting { config, .. } | Phase::Running { config, .. } | Phase::Stopping { config, .. }) =>
            format!("Service: {} ({})", phase(phase_ref), config.mode_label()),
        _ => format!("Service: {}", phase(phase_ref)),
    };
    let mut body = col().gap(6.)
        .child(pill(status_label,if running{p.primary}else{DIM}))
        .child(label("Only apps on this PC can connect. Read-only shares app data. Write access also allows edits and device controls. Stop the server to change modes.",13.,400.,MUTED));
    if running {
        body = body.child(button(p,"service-api-toggle","Stop local API",enabled)
            .on_press(|s:&mut State|s.stop_api_service()));
    } else {
        body = body.child(button(p,"service-api-toggle","Start read-only API",enabled && can_start)
            .on_press(|s:&mut State|s.start_api_service(false)))
            .child(button(p,"service-api-writes-start","Start write-enabled API",enabled && can_start)
                .on_press(|s:&mut State|s.start_api_service(true)));
    }
    if let Some(feedback) = &s.service_ui.api_feedback {
        body = body.child(feedback_view(p, "service-api-feedback", feedback));
    }
    body
}
fn voice_page(page: LocalPage) -> (usize, &'static str) {
    match page {
        LocalPage::Dashboard => (0, "Control Deck"),
        LocalPage::Curves => (1, "Heat Curve Studio"),
        LocalPage::Profiles => (2, "Flash Profiles"),
        LocalPage::Lantern => (3, "Mood Lights"),
        LocalPage::History => (4, "Session History"),
        LocalPage::Achievements => (5, "Achievements"),
        LocalPage::Settings => (6, "Settings"),
        LocalPage::Appearance => (7, "Appearance"),
    }
}
/// Read-only voice answer from the current accepted snapshot. Never infer
/// heating from a preset or display interpolation; never dispatch or focus.
fn voice_status_summary(query:VoiceStatusQuery,s:&dewpoint_core::snapshot::Snapshot,wall_ms:u64)->String {
    use dewpoint_core::snapshot::ConnStatus;
    use VoiceStatusQuery::*;
    let unavailable="Current device readings are unavailable.".to_string();
    let stale="Device readings are stale. Waiting for fresh data.".to_string();
    if let Some(carta)=&s.carta {
        if !carta.connected||s.connection.status!=ConnStatus::Connected { return "No CARTA connected.".into(); }
        let name=if carta.name.trim().is_empty() {"CARTA"}else{carta.name.as_str()};
        if query==Device {
            return format!("{name} connected (read-only).{}",if carta.stale {" Readings are stale."}else{""});
        }
        if carta.stale {return stale;}
        let Some(v)=&carta.sample else {return unavailable;};
        return match query {
            Battery=>v.reported_battery_percent().map(|level|format!("Battery: {level}%.")).unwrap_or(unavailable),
            Temperature=>v.current_temp_f.filter(|f|f.is_finite()&&v.atomizer_present)
                .map(|f|format!("Current temperature: {f:.0} F.")).unwrap_or(unavailable),
            Session=>format!("CARTA reports {} seconds remaining. Session activity is not independently verified.",v.remaining_s),
            Profile=>format!("CARTA reports {}. Flash-profile details are unavailable.",v.preset_label()),
            _=>unavailable,
        };
    }
    let Some(device)=s.device.as_ref().filter(|_|s.connection.status==ConnStatus::Connected) else {
        return "No device connected.".into();
    };
    let sample_current=!s.live.stale&&s.live.updated_ms>0&&wall_ms.checked_sub(s.live.updated_ms)
        .is_some_and(|age|age<=crate::control_intents::MAX_TELEMETRY_AGE_MS);
    if query==Device {
        let family=s.device_family().label();
        let name=if device.name.trim().is_empty(){family}else{device.name.as_str()};
        return format!("{name} connected.{}",if sample_current {""}else{" Fresh readings unavailable."});
    }
    if !sample_current {return stale;}
    match query {
        Battery if s.live.battery_pct.is_finite()&&(0.0..=100.0).contains(&s.live.battery_pct)=>
            format!("Battery: {:.0}%.",s.live.battery_pct),
        Temperature if s.live.temp_f.is_finite()=>
            format!("Current temperature: {:.0} F.",s.live.temp_f),
        Session if s.session.active=>{
            if s.session.remaining_s.is_finite()&&s.session.remaining_s>=0.0 {
                format!("Session active. {:.0} seconds remaining.",s.session.remaining_s)
            } else {"Session active. Remaining time unavailable.".into()}
        }
        Session if s.live.heating||s.live.state.is_heating()=> "Device reports heating. Session timing unavailable.".into(),
        Session=> "No active session.".into(),
        Profile|SavedSlot(_)=>{
            let Some(slot)=(if let SavedSlot(i)=query{Some(i)}else{s.active_slot}) else {return "No active flash profile reported.".into();};
            let mut found=s.profiles.iter().filter(|p|p.slot==slot);
            let Some(profile)=found.next().filter(|_|found.next().is_none()) else {return "Active flash profile readback unavailable.".into();};
            if !profile.temp_f.is_finite()||!profile.duration_s.is_finite() {
                return "Active flash profile values unavailable.".into();
            }
            let name=if profile.name.trim().is_empty(){"Unnamed profile"}else{profile.name.as_str()};
            format!("Slot {}: {name}, {:.0} F for {:.0} seconds.",u16::from(slot)+1,profile.temp_f,profile.duration_s)
        }
        _=>unavailable,
    }
}
/// A readback's visible text may contain device/profile names. Only use known
/// app text or typed numbers for spoken output; never voice arbitrary names.
fn status_speech(query: VoiceStatusQuery, snapshot: &dewpoint_core::snapshot::Snapshot, answer: &str, style: u64) -> Option<String> {
    use VoiceStatusQuery::*;
    if style == 0 { return None; }
    match query {
        Session | Theme => Some(answer.to_owned()),
        Device => {
            use dewpoint_core::snapshot::ConnStatus;
            if snapshot.connection.status != ConnStatus::Connected {
                return Some("No device connected.".into());
            }
            if let Some(carta) = &snapshot.carta {
                if !carta.connected { return Some("No CARTA connected.".into()); }
                return Some(if carta.stale { "CARTA connected. Readings are stale." } else { "CARTA connected. Telemetry-only monitoring." }.into());
            }
            if snapshot.device.is_some() {
                return Some(format!("{} connected.{}", snapshot.device_family().label(),
                    if answer.ends_with("Fresh readings unavailable.") {" Fresh readings unavailable."}else{""}));
            }
            Some("No device connected.".into())
        }
        Profile | SavedSlot(_) if answer.starts_with("Slot ") => {
            let slot = match query { SavedSlot(i) => Some(i), _ => snapshot.active_slot }?;
            let mut profiles = snapshot.profiles.iter().filter(|p| p.slot == slot);
            let profile = profiles.next().filter(|_| profiles.next().is_none())?;
            if !profile.temp_f.is_finite() || !profile.duration_s.is_finite() { return None; }
            // Avoid standalone "slot N" (it is also a recognized device
            // selection command), particularly when the owner uses optional wake.
            let kind = if matches!(query, SavedSlot(_)) { "Saved entry" } else { "Active entry" };
            Some(format!("{kind} number {} reports {:.0} degrees Fahrenheit for {:.0} seconds.", u16::from(slot)+1, profile.temp_f, profile.duration_s))
        }
        Profile | SavedSlot(_) if answer.starts_with("No active flash profile") || answer.starts_with("Active flash profile") => Some(answer.to_owned()),
        Profile | SavedSlot(_) if snapshot.carta.is_some() && answer.starts_with("CARTA reports") => {
            let carta=snapshot.carta.as_ref().filter(|c|c.connected&&!c.stale)?;
            let label=carta.sample.as_ref()?.preset_label();
            let selection=if label.starts_with("Preset "){"a preset"}
                else if label=="Manual"{"manual mode"}
                else if label=="Standby"{"standby"}
                else{"an unknown selection"};
            Some(format!("CARTA reports {selection}. Flash-profile details are unavailable."))
        },
        _ => crate::experience::spoken(style, answer),
    }
}
fn manual_voice_review(command: &dewpoint_voice::VoiceCommand) -> (usize, String) {
    use dewpoint_voice::VoiceCommand as V;
    let (page, guidance) = match command {
        V::StartSession => (LocalPage::Dashboard, "Use Start in Control Deck after checking the current profile.".to_string()),
        V::StartDabSpecified {temp_f,duration_s} => (LocalPage::Profiles,format!("Requested {temp_f:.0} degrees F for {duration_s} seconds. Combined temperature and duration overrides are not verified yet; no profile was edited or session started. Review and set values manually before using Start.")),
        V::StartDabTimed {duration_s} => (LocalPage::Profiles,format!("Requested {duration_s} seconds. Review the flash-profile duration manually; Start only after confirming the desired profile in Control Deck.")),
        V::StopSession => (LocalPage::Dashboard, "Use Stop in Control Deck or the HUD.".to_string()),
        V::Boost => (LocalPage::Dashboard, "Use Boost in Control Deck during the current session.".to_string()),
        V::AddTemp(_) | V::AddTime(_) => (LocalPage::Dashboard,
            "Use the session temperature/time controls in Control Deck; verify the requested amount.".to_string()),
        V::SetTemp(_) => (LocalPage::Dashboard, "Set the target draft in Control Deck, then use Apply.".to_string()),
        V::SetTime(_) => (LocalPage::Dashboard, "Absolute live time has no direct control; use the session time steps in Control Deck or review duration in Flash Profiles before starting.".to_string()),
        V::SelectSlot(slot) => (LocalPage::Profiles, format!("Choose Select saved for slot {} in Flash Profiles.", usize::from(*slot) + 1)),
        V::RunCurve(_) | V::StopCurve => (LocalPage::Curves,
            "Review the matching curve and its Run or Stop control in Heat Curve Studio.".to_string()),
        V::LanternOn | V::LanternOff | V::LanternSelect(_) | V::SetBrightness(_)
        | V::BrightnessUp | V::BrightnessDown | V::LedSpeedUp | V::LedSpeedDown
        | V::RunLedShow(_) | V::StopLedShow | V::AutoSessionGlow(_) | V::SetPalette(_) =>
            (LocalPage::Lantern, "Use the matching control in Mood Lights to confirm manually.".to_string()),
        V::Scan => (LocalPage::Settings, "Open the Device Picker and choose Scan.".to_string()),
        V::Disconnect => (LocalPage::Settings, "Open the Device Picker and choose Disconnect.".to_string()),
        V::PowerOff | V::Sleep => (LocalPage::Dashboard,
            "This application does not expose that device control. Use the device's own controls.".to_string()),
        _ => (LocalPage::Dashboard, "Review the command manually.".to_string()),
    };
    (voice_page(page).0, format!("Voice recognized: {}. Not executed. {guidance}", dewpoint_voice::command_label(command)))
}

fn direct_lighting_label(command:&dewpoint_voice::VoiceCommand)->Option<&'static str> {
    use dewpoint_voice::VoiceCommand as V;
    match command {
        V::LanternOn=>Some("Mood Lights on"),
        V::LanternOff=>Some("Mood Lights off"),
        V::LanternSelect(_)=>Some("Select lighting effect"),
        V::SetBrightness(_)=>Some("Set brightness"),
        V::AutoSessionGlow(true)=>Some("Mood Lights follow session on"),
        V::AutoSessionGlow(false)=>Some("Mood Lights follow session off"),
        V::RunLedShow(_)=>Some("Run lighting show"),
        V::StopLedShow=>Some("Stop lighting show"),
        V::SetPalette(_)=>Some("Set lighting palette"),
        _=>None,
    }
}
fn preference_field(option:dewpoint_voice::AppPreference)->(&'static str,&'static str) {
    use dewpoint_voice::AppPreference as P;
    match option {
        P::Captions=>("a11y_captions","Captions"),
        P::HighContrast=>("a11y_contrast","High contrast"),
        P::ReducedMotion=>("a11y_motion","Reduced motion"),
        P::LargeHud=>("a11y_large","Large HUD"),
        P::Ambient=>("ambient","Ambient particles"),
        P::Humor=>("humor","Humor"),
    }
}
/// Captions are persisted inverted (0 = on); every other preference is 1 = on.
fn preference_stored(option:dewpoint_voice::AppPreference,current:u64,on:Option<bool>)->(bool,u64) {
    use dewpoint_voice::AppPreference as P;
    let currently_on=if option==P::Captions {current==0} else {current!=0};
    let desired=on.unwrap_or(!currently_on);
    let stored=if option==P::Captions {u64::from(!desired)} else {u64::from(desired)};
    (desired,stored)
}
/// Consume each direct lighting event once, even if the current snapshot
/// rejects the operation. A later snapshot cannot revive a rejected event.
fn voice_lighting_plan_once(review:&LocalVoiceReview,ctx:crate::live_device_control_candidate::Context<'_>,
    now:Instant,wall:u64,last:&mut Option<(Ticket,Instant)>)
    ->Result<(PhysicalDeviceScope,dewpoint_core::engine::Op),String> {
    if direct_lighting_label(&review.command).is_none() {
        return Err("This lighting command requires manual review.".into());
    }
    if last.as_ref().is_some_and(|(g,t)|*g==review.generation&&*t>=review.emitted_at()) {
        return Err("Duplicate or older lighting request ignored.".into());
    }
    *last=Some((review.generation,review.emitted_at()));
    review.lighting_plan(ctx,now,wall)
}
/// A typed absolute setpoint request changes only the same local draft used
/// by Control Deck. Recognition context must still match before capturing the
/// render key. No engine command or persistence authority is produced here.
fn voice_target_draft(
    review: &LocalVoiceReview,
    mode: Option<crate::engine_session::SessionMode>,
    live_launch: bool,
    closed: bool,
    snapshot: &dewpoint_core::snapshot::Snapshot,
    now: Instant,
    wall: u64,
    pending: bool,
    existing: &mut Option<crate::control_intents::SetpointDraft>,
) -> Result<f64, String> {
    let dewpoint_voice::VoiceCommand::SetTemp(target) = review.command else {
        return Err("This request is not an absolute target edit.".into());
    };
    review.context(snapshot, now, wall)?;
    let rendered = RenderControl::capture(mode, live_launch, closed, snapshot)
        .ok_or_else(|| "Device controls are unavailable.".to_string())?;
    let draft = rendered.edit_target(
        mode, live_launch, closed, snapshot, wall, pending, existing.as_ref(),
        crate::physical_control_render::TargetEdit::Preset(target),
    ).map_err(|e| e.reason())?;
    let value = draft.value_f();
    *existing = Some(draft);
    Ok(value)
}
impl State {
    /// Local, reversible UI routes that need no device work and no window
    /// handle. Returns None for routes handled by the main voice loop.
    fn apply_voice_app_route(&mut self, route: &VoiceRoute) -> Option<String> {
        use crate::navigation_model::Overlay;
        use crate::read_views::SessionFilter;
        use dewpoint_core::scoring::SessionKind;
        Some(match route {
            VoiceRoute::SetTheme(id) => {
                let Some((idx, palette)) = crate::THEMES.iter().enumerate().find(|(_, p)| p.id.eq_ignore_ascii_case(id)) else {
                    return Some(format!("Unknown theme: {id}."));
                };
                self.select_theme(idx);
                if self.bridge.mode() == crate::core_bridge::BridgeMode::Preview {
                    format!("Theme set to {}.", palette.name)
                } else {
                    format!("Theme requested: {}.", palette.name)
                }
            }
            VoiceRoute::NextTheme => {
                let idx = (self.theme + 1) % crate::THEMES.len();
                self.select_theme(idx);
                let name = crate::THEMES[idx].name;
                if self.bridge.mode() == crate::core_bridge::BridgeMode::Preview {
                    format!("Theme set to {name}.")
                } else {
                    format!("Theme requested: {name}.")
                }
            }
            VoiceRoute::PreviousTheme => {
                let idx = (self.theme + crate::THEMES.len() - 1) % crate::THEMES.len();
                self.select_theme(idx);
                let name = crate::THEMES[idx].name;
                if self.bridge.mode() == crate::core_bridge::BridgeMode::Preview {
                    format!("Theme set to {name}.")
                } else {
                    format!("Theme requested: {name}.")
                }
            }
            VoiceRoute::SetPreference { option, on } => {
                let (field, label) = preference_field(*option);
                let current = self.experience.setting(field);
                let (desired, stored) = preference_stored(*option, current, *on);
                if stored == current {
                    format!("{label} is already {}.", if desired { "on" } else { "off" })
                } else {
                    self.experience.set(field, serde_json::json!(stored), self.live_launch);
                    format!("{label} {}.", if desired { "on" } else { "off" })
                }
            }
            VoiceRoute::SetTextSize(value) => {
                const LABELS: [&str; 3] = ["Standard", "Compact", "Large"];
                let value = (*value).min(2);
                let current = self.experience.setting("type_size");
                if current == u64::from(value) {
                    format!("Text size is already {}.", LABELS[value as usize])
                } else {
                    self.experience.set("type_size", serde_json::json!(value), self.live_launch);
                    format!("Text size set to {}.", LABELS[value as usize])
                }
            }
            VoiceRoute::SetReplyLength(value) => {
                const LABELS: [&str; 3] = ["Normal", "Short", "Detailed"];
                let value = (*value).min(2);
                let current = self.experience.setting("length");
                if current == u64::from(value) {
                    format!("Reply length is already {}.", LABELS[value as usize])
                } else {
                    self.experience.set("length", serde_json::json!(value), self.live_launch);
                    format!("Reply length set to {}.", LABELS[value as usize])
                }
            }
            VoiceRoute::OpenDevicePicker => {
                self.overlay(Overlay::DevicePicker);
                self.voice_open_primary();
                "Device picker opened.".into()
            }
            VoiceRoute::ShowShortcuts => {
                self.overlay(Overlay::Shortcuts);
                self.voice_open_primary();
                "Shortcuts shown.".into()
            }
            VoiceRoute::OpenCommandPalette => {
                self.overlay(Overlay::Palette);
                self.voice_open_primary();
                "Command palette opened.".into()
            }
            VoiceRoute::CloseDialog => {
                if self.error_popup.is_some() {
                    self.dismiss_error_popup();
                    "Dialog closed.".into()
                } else if self.navigation.overlay != Overlay::None {
                    self.overlay(Overlay::None);
                    "Dialog closed.".into()
                } else {
                    "No dialog is open.".into()
                }
            }
            VoiceRoute::ShowDailyChallenge => {
                self.page(5);
                self.achievement_tab=crate::bound_pages::achievements::Tab::Challenges;
                self.voice_open_primary();
                "Challenges. Daily, weekly and monthly goals.".into()
            }
            VoiceRoute::OpenLastSession => {
                self.page(4);
                self.experience.lab.tab=crate::intelligence::Tab::Recent;
                self.voice_open_primary();
                self.history_filter = SessionFilter::All;
                if self.experience.profile()["history_device"].as_str().is_some_and(|value| !value.is_empty()) {
                    self.experience.set("history_device", serde_json::json!(""), self.live_launch);
                }
                let snap = self.bridge.snapshot();
                if let Some(id) = snap.sessions.first().map(|s| s.id.clone()) {
                    self.select_history_record(&id);
                    if self.selected_session_detail.is_some() {
                        "Opened latest session replay.".into()
                    } else {
                        "Opened latest session summary; full replay record unavailable.".into()
                    }
                } else {
                    "No recorded sessions yet.".into()
                }
            }
            VoiceRoute::FilterHistory(filter) => {
                self.page(4);
                self.experience.lab.tab=crate::intelligence::Tab::Recent;
                self.voice_open_primary();
                self.history_filter = *filter;
                let snap = self.bridge.snapshot();
                let visible = self.selected_session.as_deref().is_some_and(|id| {
                    snap.sessions.iter().any(|s| {
                        s.id == id
                            && (*filter == SessionFilter::All
                                || matches!((*filter, s.kind), (SessionFilter::Profile, SessionKind::Profile) | (SessionFilter::Curve, SessionKind::Curve)))
                    })
                });
                if !visible {
                    self.selected_session = None;
                    self.selected_session_detail = None;
                }
                match filter {
                    SessionFilter::All => "Showing all sessions.",
                    SessionFilter::Profile => "Showing profile sessions.",
                    SessionFilter::Curve => "Showing curve sessions.",
                }.into()
            }
            _ => return None,
        })
    }
}

impl State {
    pub(crate) fn cancel_pending_voice_start(&mut self,why:&str)->bool {
        self.service_ui.voice_stop_grace=None;
        let Some(pending)=self.service_ui.voice_start_pending.take() else {return false;};
        let message=format!("Start confirmation cancelled. {why} Nothing was started.");
        self.action_note=Some(message.clone());
        self.service_ui.voice_route_note=Some(message.clone());
        self.hud_subtitle.set_voice_result(pending.scope.generation.caption_generation(),&message,Instant::now());
        true
    }
    fn voice_start_still_current(&self,p:&PendingVoiceStart,s:&dewpoint_core::snapshot::Snapshot,now:Instant)->bool {
        self.can_live_services() && self.bridge.pending_count()==0
            && self.bridge.action_revision()==Some(p.action_revision) && self.timed_dab.is_none()
            && self.service_ui.voice_physical_actions.is_empty() && !self.service_ui.control_pending()
            && self.service_ui.status.as_ref().is_some_and(|h| {
                !h.closing && matches!(&h.voice,Phase::Running{generation,config}
                    if *generation==p.scope.generation&&config.provider.is_local())
                    && h.voice_prefs.start_mode==p.mode
                    && h.voice_status.as_ref().is_some_and(|v|v.state==VoiceState::Listening&&v.wake_word==p.wake_word)
            })
            && p.scope.matches(s,now,now_ms())
            && self.local_review_control_denial(&dewpoint_voice::VoiceCommand::StartSession,s).is_none()
    }
    fn poll_pending_voice_start(&mut self,now:Instant,tx:&mut Tx)->bool {
        let Some(p)=self.service_ui.voice_start_pending.as_ref() else {return false;};
        let s=self.bridge.snapshot();
        if !self.voice_start_still_current(p,&s,now) {
            return self.cancel_pending_voice_start("The deadline, microphone, device, active profile or safety state changed.");
        }
        let seconds=p.seconds(now);
        let changed=p.last_seconds!=seconds;
        if changed {
            let msg=p.message(now);
            let generation=p.scope.generation.caption_generation();
            self.service_ui.voice_start_pending.as_mut().expect("pending lease").last_seconds=seconds;
            self.action_note=Some(msg.clone());
            self.service_ui.voice_route_note=Some(msg.clone());
            self.hud_subtitle.set_voice_result(generation,&msg,now);
        }
        tx.wake_after(Duration::from_millis(150));
        changed
    }
    fn arm_voice_start(&mut self,review:&LocalVoiceReview,s:&dewpoint_core::snapshot::Snapshot,now:Instant)->Option<String>{
        if self.service_ui.voice_start_pending.is_some()||self.timed_dab.is_some()||!self.service_ui.voice_physical_actions.is_empty()
            || self.bridge.pending_count()!=0 {return None;}
        let scope=review.start_scope(s,now,now_ms())?;
        if self.service_ui.last_voice_start_proposal.is_some_and(|(g,t)|g==scope.generation&&scope.emitted_at<=t) {return None;}
        self.service_ui.last_voice_start_proposal=Some((scope.generation,scope.emitted_at));
        let host=self.service_ui.status.as_ref()?;
        let wake_word=host.voice_status.as_ref()?.wake_word.clone();
        let mode=host.voice_prefs.start_mode;
        if wake_word.trim().is_empty()||!review.start_mode_matches(mode,&wake_word){return None;}
        let armed_at=Instant::now();
        let wake_required=host.voice_prefs.wake_enabled;
        let mut p=PendingVoiceStart {scope,armed_at,action_revision:self.bridge.action_revision()?,wake_word,wake_required,mode,last_seconds:0};
        if !self.voice_start_still_current(&p,s,armed_at){return None;}
        p.last_seconds=p.seconds(armed_at);
        let message=p.message(armed_at);
        self.service_ui.voice_start_pending=Some(p);
        Some(message)
    }
    fn handle_voice_start_decision(&mut self,generation:Ticket,decision:VoiceReviewDecision,emitted_at:Instant,utterance_started_at:Instant,now:Instant)->Option<String>{
        if decision!=VoiceReviewDecision::ConfirmStart {self.service_ui.voice_stop_grace=None;}
        let Some(p)=self.service_ui.voice_start_pending.take() else {
            return (decision==VoiceReviewDecision::ConfirmStart).then(||"No armed active-profile start. Nothing was started.".into());
        };
        let s=self.bridge.snapshot();
        let message=if decision!=VoiceReviewDecision::ConfirmStart {
            "Start confirmation cancelled. Nothing was started.".into()
        } else if !p.valid_decision(generation,emitted_at,utterance_started_at,now)||!self.voice_start_still_current(&p,&s,now) {
            "Start confirmation expired, was spoken too early, or context changed. Nothing was started.".into()
        } else {
            // The lease has been consumed before any plan or dispatch; no retry
            // on denial, timeout, duplicate recognition or subsequent poll.
            self.dispatch_voice_physical(generation,&s,crate::control_intents::ControlAction::Start,"Start",Some(p.scope))
        };
        self.action_note=Some(message.clone());
        Some(message)
    }
    fn poll_voice_stop_grace(&mut self,now:Instant) {
        let Some(g)=self.service_ui.voice_stop_grace.as_mut() else {return;};
        let s=self.bridge.snapshot();
        let current=self.service_ui.status.as_ref().is_some_and(|h|!h.closing&&matches!(&h.voice,Phase::Running{generation,config} if *generation==g.scope.generation&&config.provider.is_local())&&h.voice_status.as_ref().is_some_and(|v|v.state==VoiceState::Listening));
        if !current||!g.matches(&s,now,self.bridge.action_revision(),self.service_ui.voice_physical_actions.contains_key(&g.start_action)) {
            self.service_ui.voice_stop_grace=None;
        }
    }
    fn handle_followup_stop(&mut self,review:&LocalVoiceReview,s:&dewpoint_core::snapshot::Snapshot,now:Instant)->String {
        if let Some(p)=self.service_ui.voice_start_pending.take() {
            if p.scope.generation==review.generation&&review.emitted_at()>p.scope.emitted_at&&review.device_matches(s)
                && self.bridge.action_revision()==Some(p.action_revision)&&p.scope.stop_grace_scope_matches(s,now) {
                return "Pending start cancelled by stop. Nothing was started.".into();
            }
        }
        let Some(mut grace)=self.service_ui.voice_stop_grace.take() else {return "No current wake-scoped start to stop. Say the wake word and stop.".into();};
        if grace.scope.generation!=review.generation||review.emitted_at()<=grace.scope.emitted_at||!review.device_matches(s)
            ||!grace.matches(s,now,self.bridge.action_revision(),self.service_ui.voice_physical_actions.contains_key(&grace.start_action)) {
            return "Stop follow-up expired or its device/session changed. Say the wake word and stop.".into();
        }
        self.dispatch_voice_physical(review.generation,s,crate::control_intents::ControlAction::Stop,"Stop",None)
    }
    fn dispatch_voice_physical(&mut self,generation:Ticket,s:&dewpoint_core::snapshot::Snapshot,action:crate::control_intents::ControlAction,label:&'static str,start_scope:Option<VoiceStartScope>)->String{
        let mode=self.bridge.owned_mode();
        let Some(rendered)=RenderControl::capture(mode,self.live_launch,self.bridge.is_closed(),s) else {
            return format!("{label} not applied: verified device controls unavailable.");
        };
        let plan=rendered.plan(mode,self.live_launch,self.bridge.is_closed(),s,now_ms(),self.bridge.pending_count()!=0,action);
        match plan {
            Ok((scope,op))=>match self.bridge.dispatch_control_scoped(scope,op) {
                Ok(id)=>{
                    self.physical_pending.insert(id);
                    self.service_ui.voice_physical_actions.insert(id,(generation,label));
                    if let (Some(scope),Some(action_revision))=(start_scope,self.bridge.action_revision()){
                        self.service_ui.voice_stop_grace=Some(VoiceStopGrace{scope,start_action:id,action_revision,accepted_by_core:false,observed_session:None});
                    }
                    self.last_action=None;self.setpoint_draft=None;
                    let message=format!("{label} requested; awaiting the verified core response.");
                    self.action_note=Some(message.clone());
                    self.refresh();
                    self.action_note.clone().unwrap_or(message)
                }
                Err(e)=>{
                    let message=format!("{label} not applied: {e}");
                    self.show_action_blocked(message.clone());
                    message
                }
            },
            Err(e)=>{
                let message=format!("{label} not applied: {}",e.reason());
                self.show_control_denied(&e);
                message
            }
        }
    }
    fn apply_voice_lighting(&mut self,review:&LocalVoiceReview,s:&dewpoint_core::snapshot::Snapshot,now:Instant,label:&'static str)->String{
        use crate::live_device_control_candidate as gate;
        use crate::engine_session::SessionMode;
        let owner=match self.bridge.owned_mode() {
            Some(SessionMode::CallerOwnedStore) if self.live_launch=>gate::Owner::ExplicitLive,
            Some(SessionMode::SimulatorOnly)=>gate::Owner::SimulatorOnly,
            Some(SessionMode::CallerOwnedStore)=>gate::Owner::StoreNotAuthorized,
            _=>gate::Owner::Preview,
        };
        let pending=self.bridge.pending_count()
            .saturating_add(usize::from(self.timed_dab.is_some()||!self.service_ui.voice_physical_actions.is_empty()));
        let ctx=gate::Context {owner,closed:self.bridge.is_closed(),pending,snapshot:s};
        match voice_lighting_plan_once(review,ctx,now,now_ms(),&mut self.service_ui.last_voice_lighting_review) {
            Ok((scope,op))=>match self.bridge.dispatch_scoped(scope,op) {
                Ok(id)=>{
                    self.physical_pending.insert(id);
                    self.service_ui.voice_physical_actions.insert(id,(review.generation,label));
                    self.last_action=None;
                    let message=format!("{label} requested; awaiting the verified core response.");
                    self.action_note=Some(message.clone());
                    self.refresh();
                    self.action_note.clone().unwrap_or(message)
                }
                Err(e)=>{
                    let message=format!("{label} not applied: {e}");
                    self.show_action_blocked(message.clone());
                    message
                }
            },
            Err(e)=>{
                let message=format!("{label} not applied: {e}");
                self.show_action_blocked(e);
                message
            }
        }
    }
    /// A typed review is independent from ordinary voice events. The only
    /// direct routine operations here are same-device emergency Stop and
    /// exact idle profile selection through normal guarded controls. A Start
    /// merely arms the visible, distinct two-utterance confirmation lease.
    fn present_local_voice_review(&mut self,review:&LocalVoiceReview,now:Instant)->String {
        let still_local=self.service_ui.status.as_ref().is_some_and(|h| {
            !h.closing && matches!(&h.voice,Phase::Running{generation,config}
                if *generation==review.generation && config.provider.is_local())
                && h.voice_status.as_ref().is_some_and(|v|v.state==VoiceState::Listening)
        });
        if !self.can_live_services() || !still_local || self.service_ui.control_pending() || !review.is_fresh(now) {
            return "Voice review expired or voice service changed. Nothing was applied; use the normal controls.".into();
        }
        let (page,guidance)=manual_voice_review(&review.command);
        let snapshot=self.bridge.snapshot();
        if review.is_stop_followup() {
            let message=self.handle_followup_stop(review,&snapshot,now);
            self.action_note=Some(message.clone());return message;
        }
        use dewpoint_voice::VoiceCommand as V;
        if matches!(review.command, V::SetTemp(_)) {
            let result = if self.experience.layout.is_some() {
                Err("Finish layout editing first.".into())
            } else {
                voice_target_draft(
                    review, self.bridge.owned_mode(), self.live_launch, self.bridge.is_closed(),
                    &snapshot, now, now_ms(), self.bridge.pending_count() != 0
                        || self.timed_dab.is_some() || !self.service_ui.voice_physical_actions.is_empty(),
                    &mut self.setpoint_draft,
                )
            };
            let message = match result {
                Ok(value) => {
                    self.cancel_pending_voice_start("A local target draft was edited.");
                    // Never open/focus a window as a side effect of a draft edit.
                    if self.voice_primary_focused() { self.page(0); }
                    format!("Target draft: {value} F. Not applied. Use Apply in Control Deck to save.")
                }
                Err(reason) => format!("Target draft unchanged. Not applied: {reason}"),
            };
            self.action_note = Some(message.clone());
            return message;
        }
        let context=review.context(&snapshot,now,now_ms());
        if review.is_active_session_stop() && context.is_err() {
            // An unaddressed Stop is never permission to navigate/focus or
            // dispatch against an idle or different session.
            return "No current matching active session to stop.".into();
        }
        if let Some(label)=direct_lighting_label(&review.command) {
            // No window opening, page navigation, or Lantern editor mutation.
            // The captured live basis is the only authorization to plan.
            let message=self.apply_voice_lighting(review,&snapshot,now,label);
            self.action_note=Some(message.clone());
            return message;
        }
        if context.is_ok() {
            if review.command==V::StartSession {
                // The first phrase only presents the exact active profile.
                let denial=self.local_review_control_denial(&review.command,&snapshot);
                if denial.is_none() {
                    let Some(host)=self.service_ui.status.as_ref() else {return "Voice state unavailable; Start not applied.".into();};
                    let Some(voice)=host.voice_status.as_ref() else {return "Voice state unavailable; Start not applied.".into();};
                    let mode=host.voice_prefs.start_mode;
                    let wake=voice.wake_word.clone();
                    if !review.start_mode_matches(mode,&wake)||host.voice_prefs.effective_wake(carta_family(self))!=wake {
                        return "Voice mode or wake changed before Start. Nothing was started.".into();
                    }
                    if review.permits_direct_start(mode,&wake) {
                        // Explicit persisted Direct mode and literal addressed
                        // Start. Never open/focus/navigate a window as a side effect.
                        let Some(scope)=review.start_scope(&snapshot,now,now_ms()) else {
                            return "Direct Start denied: active profile or device changed.".into();
                        };
                        if self.service_ui.last_voice_start_proposal.is_some_and(|(g,t)|g==scope.generation&&scope.emitted_at<=t) {
                            return "Duplicate Start ignored.".into();
                        }
                        self.service_ui.last_voice_start_proposal=Some((scope.generation,scope.emitted_at));
                        if !self.voice_surface_visible() {return "Direct Start denied: open the main window or HUD first.".into();}
                        if self.timed_dab.is_some()||!self.service_ui.voice_physical_actions.is_empty()||self.bridge.pending_count()!=0 {
                            return "Direct Start denied: another control is in progress.".into();
                        }
                        let message=self.dispatch_voice_physical(review.generation,&snapshot,crate::control_intents::ControlAction::Start,"Start",Some(scope));
                        self.action_note=Some(message.clone());return message;
                    }
                    if mode==VoiceStartMode::Direct {
                        let message=if host.voice_prefs.wake_enabled {
                            format!("Start unclear. Try \"{wake}, heat the chamber\". No heating started.")
                        } else {
                            "Start unclear. Try \"start a dab\". No heating started.".into()
                        };
                        self.action_note=Some(message.clone());return message;
                    }
                    // Confirmation belongs only to the deliberately selected
                    // Confirm mode; do not unexpectedly ask twice in Direct.
                    if self.voice_primary_focused(){self.page(0);}
                    if self.voice_surface_visible() {
                        if let Some(message)=self.arm_voice_start(review,&snapshot,now) {
                            self.action_note=Some(message.clone());return message;
                        }
                    }
                }
            } else if review.command==V::StopSession {
                let active=snapshot.live.stale || snapshot.live.heating || snapshot.session.active || snapshot.live.state.is_heating()
                    || snapshot.curve_run.is_some() || self.bridge.pending_count()!=0;
                let message=if active {self.dispatch_voice_physical(review.generation,&snapshot,crate::control_intents::ControlAction::Stop,"Stop",None)}
                    else {"No active session to stop.".into()};
                self.action_note=Some(message.clone());return message;
            } else if matches!(review.command, V::SelectSlot(_) | V::AddTemp(_) | V::AddTime(_) | V::SetTime(_)) {
                if let Ok(preview)=crate::flow::quick_correction_command(&review.command,&snapshot) {
                    let denial=self.local_review_control_denial(&review.command,&snapshot);
                    let message=format!("Quick correction preview. {} Not executed.{}", preview.message, denial.map(|d|format!(" Not ready: {d}")).unwrap_or_default());
                    let page=if matches!(review.command,V::SelectSlot(_)) || !snapshot.live.heating {2}else{0};
                    self.experience.correction_preview=Some(preview);
                    if self.voice_primary_focused(){self.page(page);}
                    self.action_note=Some(message.clone());return message;
                }
            }
        }
        let note=match context {
            Err(reason)=>format!("Local Whisper: {guidance} Not ready: {reason}"),
            Ok(context)=>{
                let denial=self.local_review_control_denial(&review.command,&snapshot);
                match denial {
                    Some(reason)=>format!("Local Whisper: {guidance} {context} Not ready: {reason}"),
                    None=>format!("Local Whisper: {guidance} {context}"),
                }
            }
        };
        if self.voice_primary_focused(){self.page(page);}
        self.action_note=Some(note.clone());
        note
    }
    /// Read the same current admission model as visible Control Deck buttons
    /// only to explain why they may be disabled. Never dispatch the resulting
    /// plan, persist a draft, or change any setting.
    fn local_review_control_denial(&self,cmd:&dewpoint_voice::VoiceCommand,s:&dewpoint_core::snapshot::Snapshot)->Option<String> {
        use dewpoint_voice::VoiceCommand as V;
        use crate::control_intents::{ControlAction as C,Step};
        let action=match cmd {
            V::StartSession=>C::Start,
            V::StartDabTimed {duration_s}=>C::StartTimed(*duration_s),
            V::StopSession=>C::Stop,
            V::Boost=>C::Boost,
            V::SelectSlot(slot)=>C::SelectSlot(*slot),
            V::AddTemp(delta) if delta.is_finite() && *delta!=0.=>C::AdjustTemp(if *delta>0.{Step::Plus}else{Step::Minus}),
            V::AddTime(delta) if delta.is_finite() && *delta!=0.=>C::AdjustTime(if *delta>0.{Step::Plus}else{Step::Minus}),
            _=>return None,
        };
        let mode=self.bridge.owned_mode();
        let Some(rendered)=RenderControl::capture(mode,self.live_launch,self.bridge.is_closed(),s) else { return Some("Device controls are unavailable.".into()); };
        rendered.plan(mode,self.live_launch,self.bridge.is_closed(),s,now_ms(),self.bridge.pending_count()!=0,action)
            .err().map(|e|e.reason())
    }
}
pub(crate) fn voice_start_confirmation_card(p:Palette,s:&State)->Option<El> {
    let pending=s.service_ui.voice_start_pending.as_ref()?;
    Some(col().key("voice-start-confirmation").gap(6.).w_full().padding(8.).radius(10.)
        .fill(ca(0xfbbf24,0.12)).border(1.,ca(0xfbbf24,0.75))
        .child(label(pending.message(Instant::now()),12.,600.,TEXT).role("status"))
        .child(button(p,"voice-start-cancel","Cancel voice start",true).on_press(|s:&mut State|{
            s.cancel_pending_voice_start("Cancelled by owner.");
        })))
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuidanceTone {
    Good,
    Note,
    Attention,
    Error,
}
/// One plain next step for the observed state, including why controls are
/// disabled or what to do after a capture failure. Pure for headless tests.
fn voice_next_step(
    live: bool,
    status_loaded: bool,
    setting_up: bool,
    local_held: bool,
    phase_ref: Option<&Phase<VoiceConfig>>,
    running: bool,
    input_state: Option<VoiceState>,
    ai_present: bool,
    eligible: bool,
    wake_enabled: bool,
) -> (String, GuidanceTone) {
    if !live {
        return ("Preview · Requires the live service.".into(), GuidanceTone::Note);
    }
    if setting_up {
        return ("Preparing Whisper · Microphone off, not listening yet".into(), GuidanceTone::Attention);
    }
    if !status_loaded {
        return ("Checking saved voice options before voice can be enabled.".into(), GuidanceTone::Attention);
    }
    if matches!(phase_ref, Some(Phase::Unconfirmed { .. })) {
        return ("Microphone release is not confirmed. Select Verify microphone release before enabling voice again.".into(), GuidanceTone::Attention);
    }
    if matches!(phase_ref, Some(Phase::Failed { .. })) {
        return ("Voice did not start. Read the message below, then select Reset voice service to Off to try again.".into(), GuidanceTone::Attention);
    }
    if matches!(phase_ref, Some(Phase::Starting { .. })) {
        return ("Opening the microphone...".into(), GuidanceTone::Attention);
    }
    if matches!(phase_ref, Some(Phase::Stopping { .. })) {
        return ("Stopping the microphone...".into(), GuidanceTone::Attention);
    }
    if running {
        let (text, tone) = match input_state {
            Some(VoiceState::Listening) =>
                (if wake_enabled { "Listening. Say the wake phrase and your command in one sentence." } else { "Listening. Say your command directly; no wake phrase is needed." }, GuidanceTone::Good),
            Some(VoiceState::Muted) =>
                ("Microphone is muted and not capturing. Select Unmute to listen again.", GuidanceTone::Attention),
            Some(VoiceState::Starting) =>
                ("Microphone is starting...", GuidanceTone::Attention),
            Some(VoiceState::NoMic) =>
                ("No microphone found. Stop the microphone, choose an input below, then enable voice again.", GuidanceTone::Error),
            Some(VoiceState::PermissionDenied) =>
                ("Windows blocked microphone access. Allow access in Windows privacy settings, stop the microphone, then enable voice again.", GuidanceTone::Error),
            Some(VoiceState::Unsupported) =>
                ("This input cannot capture speech. Stop the microphone, choose another input below, then enable voice again.", GuidanceTone::Error),
            Some(VoiceState::Error) =>
                ("Voice capture hit an error. Check the detail below, stop the microphone, then enable voice again.", GuidanceTone::Error),
            Some(VoiceState::Off) | None =>
                ("Worker is running but capture is not confirmed. Stop the microphone and enable voice again.", GuidanceTone::Attention),
        };
        return (text.into(), tone);
    }
    if local_held {
        return ("The previous voice worker is still releasing the microphone. Wait or verify release before enabling voice again.".into(), GuidanceTone::Attention);
    }
    if !ai_present {
        return ("Whisper is not ready. Wait for local AI components to load, then select Enable Hands-Free.".into(), GuidanceTone::Attention);
    }
    if !eligible {
        return ("Finishing the current change. Enable Hands-Free becomes available when it completes.".into(), GuidanceTone::Attention);
    }
    ("Turn on Hands-Free to set up recognition. The microphone opens after setup.".into(), GuidanceTone::Note)
}
/// Exact phrase examples use the active wake label and saved Start mode.
fn voice_examples(wake_label: &str, mode: VoiceStartMode, wake_enabled: bool) -> String {
    if !wake_enabled {
        return match mode {
            VoiceStartMode::Direct => "Try \"start a dab\" or \"start\" to heat the active profile (safety checks apply), \"mute\", or \"stop\".".into(),
            VoiceStartMode::Confirm => "Try \"start a dab\" (or \"start\"), then \"confirm start\". One-sentence UI commands: \"mute\" or \"open settings\".".into(),
        };
    }
    match mode {
        VoiceStartMode::Direct => format!(
            "Try \"{wake_label}, start a dab\" or \"{wake_label} start\" to heat the active profile (safety checks apply), \"{wake_label} mute\", or \"{wake_label} stop\"."
        ),
        VoiceStartMode::Confirm => format!(
            "Try \"{wake_label}, start a dab\" (or \"{wake_label} start\"), then \"{wake_label} confirm start\". One-sentence UI commands: \"{wake_label} mute\" or \"{wake_label} open settings\"."
        ),
    }
}
/// Custom wake editor feedback: empty, invalid, ready and saving states.
fn wake_editor_status(text: &str, valid: bool, pending: bool) -> (String, u32) {
    if pending {
        return ("Saving the new wake phrase...".into(), 0xfbbf24);
    }
    if text.trim().is_empty() {
        return ("Type 1–4 English words (2–40 letters/spaces), not an existing command, then select Save phrase.".into(), MUTED);
    }
    if !valid {
        return ("That phrase cannot be saved. Use 1–4 English words (2–40 letters/spaces), not an existing command.".into(), 0xf87171);
    }
    ("Ready to save. Select Save phrase to apply, or Cancel to discard.".into(), TEXT)
}
pub fn voice_controls(p: Palette, s: &State) -> El {
    let prefs = current_voice_prefs(s);
    let carta = carta_family(s);
    let requested_wake = prefs.effective_wake(carta);
    let phase_ref = s.service_ui.status.as_ref().map(|v| &v.voice);
    let running = matches!(phase_ref, Some(Phase::Running { .. }));
    let local_owned = s.service_ui.local_voice_held;
    let setting_up = s.voice_auto_setup_pending();
    let default_eligible = local_voice_can_begin(s);
    let unconfirmed = matches!(phase_ref, Some(Phase::Unconfirmed { .. }));
    let eligible = s.can_live_services() && !s.bridge.service_pending();
    let draft_eligible = s.can_live_services() && !setting_up
        && s.service_ui.status.as_ref().is_some_and(|h|!h.closing);
    let prefs_eligible = eligible && draft_eligible;
    let enabled = eligible
        && (running || !s.service_ui.preferences.pending())
        && !matches!(
            phase_ref,
            Some(Phase::Unconfirmed { .. } | Phase::Starting { .. } | Phase::Stopping { .. })
        );
    let status = s
        .service_ui
        .status
        .as_ref()
        .and_then(|v| v.voice_status.as_ref());
    let muted = status.is_some_and(|v| v.state == VoiceState::Muted);
    let input_state = status.map(|v| v.state);
    let (input_label, input_color) = match (running, input_state) {
        (true, Some(VoiceState::Listening)) => ("Listening", p.primary),
        (true, Some(VoiceState::Muted)) => ("Muted", 0xfbbf24),
        (true, Some(VoiceState::Starting)) => ("Starting", 0xfbbf24),
        (true, Some(VoiceState::NoMic)) => ("No microphone", 0xf87171),
        (true, Some(VoiceState::PermissionDenied)) => ("Permission denied", 0xf87171),
        (true, Some(VoiceState::Unsupported)) => ("Unsupported", 0xf87171),
        (true, Some(VoiceState::Error)) => ("Error", 0xf87171),
        (true, Some(VoiceState::Off) | None) => ("Capture unconfirmed", 0xfbbf24),
        (false, _) => (phase(phase_ref), DIM),
    };
    let capture_failed = matches!(input_state, Some(VoiceState::NoMic|VoiceState::PermissionDenied|VoiceState::Error|VoiceState::Unsupported|VoiceState::Off));
    let (next_step, next_tone) = voice_next_step(
        s.can_live_services(),
        s.service_ui.status.is_some(),
        setting_up,
        local_owned,
        phase_ref,
        running,
        input_state,
        s.ai.is_some(),
        default_eligible || running,
        prefs.wake_enabled,
    );
    let next_color = match next_tone {
        GuidanceTone::Good => p.primary,
        GuidanceTone::Note => MUTED,
        GuidanceTone::Attention => 0xfbbf24,
        GuidanceTone::Error => 0xf87171,
    };
    let mut body = col().w_full().min_w(0.)
        .gap(9.)
        .child(row().w_full().min_w(0.).center_y().gap(8.).flex_wrap()
            .child(label("Voice control", 16., 650., TEXT))
            .child(el().grow(1.))
            .child(pill(format!("Microphone: {input_label}"), input_color)))
        .child(label(next_step, 13., 550., next_color).wrap().role("status").key("service-voice-next-step"))
        .child(if local_owned {
            label("Speech stays on this PC. Stop Hands-Free before changing models.",11.5,400.,MUTED).wrap()
        } else if running {
            label("Restart Hands-Free to use the local model.",11.5,400.,MUTED).wrap()
        } else {el().h(0.)})
        .child(
            row().w_full().min_w(0.).flex_wrap()
                .gap(6.)
                .child(
                    button(
                        p,
                        "service-voice-toggle",
                        if running && capture_failed { "Stop and choose input" } else if running { "Stop microphone" } else if setting_up { "Preparing Whisper..." } else { "Turn on Hands-Free" },
                        (enabled && running) || (default_eligible && s.ai.is_some()),
                    )
                    .on_press(|s: &mut State| s.toggle_voice_service()),
                )
                .child(if running {
                    button(
                        p,
                        "service-voice-mute",
                        if muted { "Unmute" } else { "Mute" },
                        eligible && running,
                    )
                    .on_press(move |s: &mut State| s.request_live_service(HostRequest::Mute(!muted)))
                } else {el().w(0.)})
                .child(button(p, "voice-open-guide", "Try a phrase", true)
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        crate::settings_nav::voice_tab(s, 3, tx);
                        tx.focus_when_shown("voice-try", true);
                    })),
        );
    // Surface the recognizer's observed state near the start/stop controls,
    // not under all wake settings. A failed worker is still an owned worker.
    if let Some(v) = status {
        let detail = label(format!("{} · {} · {}", v.engine, v.state, v.detail), 11.5, 500.,
            if capture_failed { 0xf87171 } else { MUTED }).wrap_anywhere().role("status").key("service-voice-capture-detail");
        body = if capture_failed {
            body.child(detail)
        } else {
            body.child(crate::settings_nav::disclosure(p, s, "voice-diagnostics", "Recognition details",
                "Microphone and transcription diagnostics", || detail))
        };
    }
    if let Some(Phase::Failed {message} | Phase::Unconfirmed {message})=phase_ref {
        body=body.child(label(message,11.5,500.,0xfbbf24).wrap_anywhere().role("status").key("service-voice-start-failure"));
    }
    if local_owned {
        let name = match phase_ref {
            Some(Phase::Starting {config,..} | Phase::Running {config,..} | Phase::Stopping {config,..}) => match config.provider {
                VoiceProvider::LocalWhisper(model) => format!("Local Whisper | {}", model.label()),
                _ => "Voice worker | release not yet confirmed".into(),
            },
            _ => "Local Whisper | release not yet confirmed".into(),
        };
        body = body.child(label(name, 12., 600., p.primary))
            .child(label(if prefs.wake_enabled {
                "Say the wake phrase and device command together. Profile changes need review. Stop works briefly after an addressed Start."
            } else {
                "Say commands directly. Profile changes need review."
            }, 11.5, 400., MUTED));
    } else if let Some(setup) = &s.service_ui.voice_auto_setup {
        let progress = s.ai.as_ref().and_then(|ai| ai.voice_auto_setup_progress(setup.ticket));
        let caption = progress.map(|p| format!("Preparing {} | {}%", p.label, p.percent()))
            .unwrap_or_else(|| "Checking the selected speech runtime and model...".into());
        body = body.child(label(caption,12.,600.,p.primary).role("status"))
            .child(label("Setup is not listening. Cancelling will leave the microphone off.",11.5,400.,MUTED))
            .child(button(p,"service-voice-cancel-setup","Cancel setup",true).on_press(|s: &mut State| s.cancel_default_voice_setup()));
    } else if matches!(phase_ref, Some(Phase::Failed { .. })) {
        body = body.child(button(p, "service-voice-reset", "Reset voice service to Off", eligible)
            .on_press(|s: &mut State| s.request_live_service(HostRequest::Voice(None))));
    }
    if unconfirmed {
        body = body.child(
            button(p, "service-voice-retry", "Verify microphone release", eligible)
                .on_press(|s: &mut State| s.request_live_service(HostRequest::RetryVoiceRelease)),
        );
    }
    // Wake-word status and what the engine last heard.
    let effective_wake = if running { status.map(|v| v.wake_word.as_str()).unwrap_or(&requested_wake) } else { &requested_wake };
    let wake_label = wake_word(effective_wake).map(|w| w.label).unwrap_or(effective_wake);
    let window_s = prefs.phrase_window_ms as f32 / 1000.;
    let (caption, caption_color) = if s.can_live_services() && s.service_ui.status.is_none() {
        ("Checking voice settings…".to_string(), 0xfbbf24)
    } else if running && muted {
        ("Microphone is muted.".to_string(), 0xfbbf24)
    } else if running && capture_failed {
        ("Capture is not ready.".into(), 0xfbbf24)
    } else if running && status.is_some_and(|v|v.state==VoiceState::Starting) {
        ("Microphone is starting…".into(), 0xfbbf24)
    } else if running && s.service_ui.navigator.paused {
        let wake = if prefs.wake_enabled { format!("{wake_label}, ") } else { String::new() };
        (format!("Paused. Say “{wake}resume hands free” to continue."), 0xfbbf24)
    } else if running && prefs.wake_enabled && status.is_some_and(|v|v.wake_armed) {
        let remaining = status.map(|v|v.wake_armed_remaining_ms).unwrap_or(0) as f32/1000.;
        (format!("Listening for one app request · {remaining:.1} s left"), p.primary)
    } else if running && prefs.wake_enabled {
        (format!("Try “{wake_label}, what can I say?” or “{wake_label}, battery”. Device requests always need the wake word and command together."), p.primary)
    } else if running {
        ("Listening for a command. No wake phrase needed.".to_string(), p.primary)
    } else {
        ("Voice is off".to_string(), MUTED)
    };
    body = body.child(
        label(caption, 12., 550., caption_color).wrap()
            .role("status")
            .key("service-voice-caption"),
    );
    if running && matches!(input_state, Some(VoiceState::Listening)) && !s.service_ui.navigator.paused {
        body = body.child(
            label(voice_examples(&wake_label, prefs.start_mode, prefs.wake_enabled), 11.5, 450., MUTED).wrap()
                .key("service-voice-examples"),
        );
    }
    if let Some(v) = status {
        if v.state == VoiceState::Listening {
            if let Some(partial) = &v.partial_phrase {
                body = body.child(
                    label(format!("Hearing: {partial}…"), 11.5, 500., TEXT)
                        .key("service-voice-hearing"),
                );
            }
            if let Some(phrase) = &v.last_phrase {
                body = body.child(
                    label(format!("Heard: \"{phrase}\""), 11.5, 450., MUTED)
                        .key("service-voice-heard"),
                );
            }
            if let Some(command) = &v.last_command {
                body = body.child(
                    label(format!("Last command: {command}"), 11.5, 550., p.primary)
                        .key("service-voice-last-command"),
                );
            }
        }
        let level = v.input_level.clamp(0.0, 1.0);
        body = body.child(
            row()
                .gap(8.)
                .center_y()
                .child(label("Input", 10.5, 500., MUTED))
                .child(
                    row()
                        .w(170.)
                        .h(5.)
                        .radius(2.5)
                        .fill(ca(p.tint, 0.18))
                        .child(
                            el()
                                .w((170. * level).max(1.5))
                                .h(5.)
                                .radius(2.5)
                                .fill(ca(p.primary, if level > 0.0 { 0.95 } else { 0.25 })),
                        ),
                )
                .child(label(format!("{:.0}%", level * 100.0), 10.5, 500., MUTED)),
        );
    }
    if let Some(disposition) = &s.service_ui.voice_route_note {
        body = body.child(label(format!("Last voice result: {disposition}"), 12., 550., TEXT).wrap_anywhere().role("status").key("service-voice-route-result"));
    }
    if let Some(feedback) = &s.service_ui.voice_feedback {
        body = body.child(feedback_view(p, "service-voice-feedback", feedback));
    }
    if let Some(note) = &s.service_ui.note {
        if s.service_ui.pending_control.is_none() && !note.starts_with("Service request") {
            body = body.child(label(note, 11.5, 400., MUTED).key("service-voice-note"));
        }
    }

    body = body.child(el().w_full().h(1.).mt(6.).mb(6.).fill(ca(p.tint,0.14)))
        .child(label("Microphone input", 14., 650., TEXT));
    let snapshot = s.bridge.snapshot();
    body = body.child(label(snapshot.settings.voice_input.as_ref().map(|v| v.name.as_str())
        .unwrap_or("Auto microphone (active input)"), 12., 500., p.secondary).wrap())
        .child(crate::service_controls::mic_picker(p, s, &snapshot));
    // Adjustable wake-word options: saved to voice.json and applied live to a running engine.
    if s.can_live_services() && s.service_ui.status.is_none() {
        body = body.child(button(p, "voice-check-service-status", "Check service status", eligible)
            .on_press(|s: &mut State| s.request_live_service(HostRequest::Poll)));
    }
    body = body.child(el().w_full().h(1.).mt(6.).mb(6.).fill(ca(p.tint,0.14)));
    // New preferences default to Direct; migrated or explicitly saved Confirm is
    // retained. This UI reflects the acknowledged preference, never a guessed mode.
    // The saved choice is acknowledged through the ordinary VoicePrefs host
    // write; changing it invalidates any old recognition or start lease.
    body=body.child(label("Start confirmation",15.,650.,TEXT))
        .child(label("Start right away skips confirmation. Profile and safety checks still apply. Stop stays available.",12.5,450.,MUTED))
        .child(row().flex_wrap().gap(6.)
            .child(choice_chip(p,"service-voice-start-confirm","Ask me first",prefs_eligible,prefs.start_mode==VoiceStartMode::Confirm,|s:&mut State|{
                let mut next=current_voice_prefs(s);next.start_mode=VoiceStartMode::Confirm;
                s.request_live_service(HostRequest::VoicePrefs(next));
            }))
            .child(choice_chip(p,"service-voice-start-direct","Start right away",prefs_eligible,prefs.start_mode==VoiceStartMode::Direct,|s:&mut State|{
                let mut next=current_voice_prefs(s);next.start_mode=VoiceStartMode::Direct;
                s.request_live_service(HostRequest::VoicePrefs(next));
            })));
    body = body.child(crate::settings_nav::separator()).child(row().w_full().min_w(0.).gap(8.).center_y().flex_wrap()
        .child(pill(if prefs.wake_enabled { "Wake phrase required" } else { "Wake phrase optional" }, p.primary))
        .child(label(if prefs.wake_enabled {
            "Say the wake phrase and command together."
        } else {
            "Say a command directly."
        }, 11., 400., MUTED).grow(1.)));
    body = body.child(row().gap(6.).center_y().flex_wrap()
        .child(choice_chip(p, "service-voice-wake-required", "Required", prefs_eligible, prefs.wake_enabled, |s: &mut State| {
            let mut next = current_voice_prefs(s);
            next.wake_enabled = true;
            s.request_live_service(HostRequest::VoicePrefs(next));
        }))
        .child(choice_chip(p, "service-voice-wake-optional", "Optional", prefs_eligible, !prefs.wake_enabled, |s: &mut State| {
            let mut next = current_voice_prefs(s);
            next.wake_enabled = false;
            s.request_live_service(HostRequest::VoicePrefs(next));
        })));
    let default_wake = VoicePrefs::family_default(carta);
    let default_label = if carta { "Carta" } else { "Puffco" };
    let default_key = if carta { "service-voice-wake-carta" } else { "service-voice-wake-puffco" };
    let saved_wake_label = wake_word(&requested_wake).map(|w| w.label.to_owned()).unwrap_or_else(|| requested_wake.clone());
    if requested_wake != default_wake {
        body = body.child(label(format!("{default_label} wake phrase · {saved_wake_label}"), 11.5, 600., TEXT));
    }
    if running && effective_wake != requested_wake {
        body = body.child(label("Applying wake phrase…", 11., 400., 0xfbbf24));
    }
    body = body.child(row().gap(6.).center_y()
        .child(choice_chip(p, default_key, default_label, prefs_eligible, requested_wake == default_wake, move |s: &mut State| {
            let mut next = current_voice_prefs(s);
            if next.set_family_wake(carta, default_wake) { s.request_live_service(HostRequest::VoicePrefs(next)); }
            s.service_ui.wake_editor = None;
        }))
        .child(button(p, "service-voice-wake-custom", "Custom phrase", draft_eligible).on_press(move |s: &mut State| {
            if s.service_ui.wake_editor.as_ref().is_some_and(|e|e.carta==carta) { return; }
            s.service_ui.wake_editor = Some(WakeEditor { carta, edit: TextEdit::new(""), pending:None });
        })));
    if let Some(editor) = s.service_ui.wake_editor.as_ref().filter(|editor| editor.carta == carta) {
        let mut validation = prefs.clone();
        let valid = validation.set_family_wake(carta, &editor.edit.text);
        let edit_ready = draft_eligible && editor.pending.is_none();
        let (editor_hint, editor_hint_color) = wake_editor_status(&editor.edit.text, valid, editor.pending.is_some());
        body = body.child(crate::text_fields::single_line(&editor.edit, TextStyle::new(12., 500.))
            .key("service-voice-wake-input").label("Your wake phrase").max_len(40).w_full().h(37.).px(10.).radius(8.)
            .fill(p.inset_surface()).border(1., ca(p.tint, 0.3)).focus_border(crate::c(p.primary)).color(crate::c(TEXT))
            .align(rune::Align::Center).align_y(rune::Align::Center)
            .placeholder("Type a new wake phrase",crate::c(DIM))
            .invalid(!editor.edit.text.trim().is_empty()&&!valid).disabled(!edit_ready)
            .on_edit_opt(move |s: &mut State| s.service_ui.wake_editor.as_mut().filter(|e| e.carta == carta&&e.pending.is_none()).map(|e| &mut e.edit)))
            .child(label(editor_hint, 11., 400., editor_hint_color).role("status").key("service-voice-wake-help"))
            .child(row().gap(6.)
                .child(button(p, "service-voice-wake-save", if editor.pending.is_some() {"Saving..."}else{"Save phrase"}, prefs_eligible && valid && edit_ready).on_press(move |s: &mut State| {
                    if carta_family(s) != carta { return; }
                    let Some(editor) = s.service_ui.wake_editor.as_ref().filter(|e| e.carta == carta) else { return; };
                    let mut next = current_voice_prefs(s);
                    if next.set_family_wake(carta, &editor.edit.text) {
                        s.request_live_service(HostRequest::VoicePrefs(next.clone()));
                        if matches!(&s.service_ui.pending_control,Some(HostRequest::VoicePrefs(wanted)) if *wanted==next) {
                            if let Some(editor)=&mut s.service_ui.wake_editor {editor.pending=Some(next);}
                        }
                    }
                }))
                .child(button(p, "service-voice-wake-cancel", "Cancel", editor.pending.is_none()).on_press(|s: &mut State| s.service_ui.wake_editor = None)));
    }
    let mut advanced = col().w_full().min_w(0.).gap(7.);
    let empty=TextEdit::new("");
    let alias=s.service_ui.alias.as_ref().unwrap_or(&empty);
    let targets=["battery","temperature","open history","open settings","open hud","best session this week","slot one","slot two","slot three","slot four"];
    let target=targets[s.service_ui.alias_target%targets.len()];
    let phrase=alias.text.trim().to_ascii_lowercase();
    let valid=VoicePrefs::valid_alias(&phrase,target)&&prefs.aliases.len()<12;
    advanced=advanced.child(label("Status shortcuts only · No heating controls",11.,500.,MUTED).w_full().wrap())
        .child(crate::text_fields::single_line(alias,TextStyle::new(13.,500.)).key("alias-input").label("Shortcut phrase").max_len(40).w_full().h(32.).px(8.).radius(8.).fill(p.inset_surface()).color(crate::c(TEXT)).placeholder("Example: power report",crate::c(DIM)).on_edit_opt(|s:&mut State|Some(s.service_ui.alias.get_or_insert_with(||TextEdit::new("")))))
        .child(row().gap(6.).child(button(p,"alias-target",target,true).on_press(|s:&mut State|s.service_ui.alias_target=(s.service_ui.alias_target+1)%10))
        .child(button(p,"alias-add","Save shortcut",prefs_eligible&&valid).on_press(move|s:&mut State|{
            let mut next=current_voice_prefs(s);
            if next.aliases.len()<12 && VoicePrefs::valid_alias(&phrase,target){
                next.aliases.insert(phrase.clone(),target.into());
                s.request_live_service(HostRequest::VoicePrefs(next));
            }
        })));
    for (index,(name,action)) in prefs.aliases.iter().enumerate(){
        let name=name.clone();
        advanced=advanced.child(row().gap(6.).child(label(format!("{name} → {action}"),11.,500.,TEXT).grow(1.).wrap())
            .child(button(p,"alias-remove","Remove",prefs_eligible).key(format!("alias-remove-{index}")).on_press(move|s:&mut State|{
                let mut next=current_voice_prefs(s);next.aliases.remove(&name);s.request_live_service(HostRequest::VoicePrefs(next));
            })));
    }
    let vocab=s.service_ui.vocab.as_ref().unwrap_or(&empty);
    let words=VoicePrefs::vocabulary_words(&vocab.text);
    advanced=advanced.child(label("Recognition hints only · No commands",11.,500.,MUTED).w_full().wrap())
        .child(crate::text_fields::single_line(vocab,TextStyle::new(13.,500.)).key("vocab-input").label("Recognition words").max_len(96).w_full().h(32.).px(8.).radius(8.).fill(p.inset_surface()).color(crate::c(TEXT)).placeholder("Example: citrus, jesse james, rig",crate::c(DIM)).on_edit_opt(|s:&mut State|Some(s.service_ui.vocab.get_or_insert_with(||TextEdit::new("")))))
        .child(row().gap(6.).center_y()
            .child(label(if prefs.vocabulary.is_empty(){"No saved words.".into()}else{prefs.vocabulary.join(" · ")},11.,500.,MUTED).grow(1.).wrap())
            .child(button(p,"vocab-save","Save words",prefs_eligible).on_press(move|s:&mut State|{
                let mut next=current_voice_prefs(s);
                let key=s.experience.key.clone();
                s.experience.prefs[&key]["voice_profile"]["vocabulary"]=serde_json::json!(words);
                s.experience.save(s.live_launch);
                if next.vocabulary!=words {next.vocabulary=words.clone();s.request_live_service(HostRequest::VoicePrefs(next));}
            })));
    let dec_enabled = prefs_eligible && prefs.phrase_window_ms > MIN_PHRASE_WINDOW_MS;
    let inc_enabled = prefs_eligible && prefs.phrase_window_ms < MAX_PHRASE_WINDOW_MS;
    advanced = advanced.child(
        row()
            .gap(6.)
            .center_y()
            .flex_wrap()
            .child(
                button(p, "service-voice-window-dec", "-0.5 s", dec_enabled).on_press(|s: &mut State| {
                    let mut next = current_voice_prefs(s);
                    next.phrase_window_ms = next
                        .phrase_window_ms
                        .saturating_sub(PHRASE_WINDOW_STEP_MS);
                    s.request_live_service(HostRequest::VoicePrefs(next));
                }),
            )
            .child(label(format!("Wait after wake phrase: {window_s:.1} s"), 11.5, 600., TEXT).key("service-voice-window"))
            .child(
                button(p, "service-voice-window-inc", "+0.5 s", inc_enabled).on_press(|s: &mut State| {
                    let mut next = current_voice_prefs(s);
                    next.phrase_window_ms = next
                        .phrase_window_ms
                        .saturating_add(PHRASE_WINDOW_STEP_MS);
                    s.request_live_service(HostRequest::VoicePrefs(next));
                }),
            )
            .child(label("Applies to app commands only.", 11., 400., MUTED).grow(1.)),
    );
    body = body.child(crate::settings_nav::disclosure(p, s, "voice-advanced", "Advanced recognition",
        format!("{} shortcuts · {} recognition words · {:.1}s follow-up window",
            prefs.aliases.len(), prefs.vocabulary.len(), window_s), || advanced));
    body
}
fn hud_delta_words(dx: i32, dy: i32) -> String {
    let mut parts = Vec::new();
    if dx != 0 {
        parts.push(format!("{} {} px", if dx < 0 { "left" } else { "right" }, dx.abs()));
    }
    if dy != 0 {
        parts.push(format!("{} {} px", if dy < 0 { "up" } else { "down" }, dy.abs()));
    }
    parts.join(", ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimedDabPhase {
    Starting,
    AwaitSession,
}

/// A voice-requested start awaiting verified same-device telemetry. The core applies
/// the temporary session-length override atomically with the scoped start.
#[derive(Debug)]
pub(crate) struct TimedDab {
    target_s: u32,
    requested_s: u32,
    device: PhysicalDeviceScope,
    slot: u8,
    observed_ms: u64,
    deadline: Instant,
    start_action: Option<crate::core_bridge::ActionId>,
    phase: TimedDabPhase,
}

fn voice_timed_profile(snap: &dewpoint_core::snapshot::Snapshot, target_s: u32) -> Result<u8, String> {
    if !(dewpoint_voice::DAB_MIN_DURATION_S..=dewpoint_voice::DAB_MAX_DURATION_S).contains(&target_s) {
        return Err(format!(
            "Timed dab duration must be between {} and {} seconds.",
            dewpoint_voice::DAB_MIN_DURATION_S, dewpoint_voice::DAB_MAX_DURATION_S
        ));
    }
    let slot = snap.active_slot.ok_or_else(|| "Active profile duration is unavailable.".to_owned())?;
    let mut profiles = snap.profiles.iter().filter(|profile| profile.slot == slot);
    let profile = profiles.next().ok_or_else(|| "Active profile duration is unavailable.".to_owned())?;
    if profiles.next().is_some() || !profile.duration_s.is_finite() || profile.duration_s <= 0.0 {
        return Err("Active profile duration is not verified.".into());
    }
    Ok(slot)
}

impl State {
    fn persist_hud_placement(&mut self, placement: HudPlacement) {
        self.hud_lifecycle.set_placement(placement);
        if !self.can_live_services() { return; }
        self.service_ui.hud_preference_queue.remember(placement);
        self.flush_hud_placement();
    }

    fn flush_hud_placement(&mut self) -> bool {
        if !self.can_live_services() || self.bridge.service_pending()
            || self.service_ui.pending_control.is_some() { return false; }
        let Some(status) = self.service_ui.status.as_ref() else { return false; };
        if status.closing { return false; }
        let Some(next) = self.service_ui.hud_preference_queue.take_for_save(&status.voice_prefs)
            else { return false; };
        self.request_live_service(HostRequest::VoicePrefs(next));
        true
    }

    /// Moves the HUD to an anchor preset (clears the pixel offset) and opens it if needed.
    pub(crate) fn move_hud_to_anchor(&mut self, anchor: HudPlacementAnchor, tx: &mut Tx) -> String {
        let placement = HudPlacement::at_anchor(anchor);
        self.hud_lifecycle.forget_geometry();
        self.hud_lifecycle.set_placement(placement);
        if self.hud_lifecycle.wants_open() {
            let _ = self.hud_lifecycle.apply_placement(placement);
        } else {
            self.toggle_hud(tx);
        }
        self.persist_hud_placement(placement);
        format!("HUD anchor requested: {}", anchor.label().to_lowercase())
    }

    /// Returns the HUD to its default anchor (top right) and clears any pixel offset.
    pub(crate) fn reset_hud_position(&mut self, _tx: &mut Tx) -> String {
        let placement = HudPlacement::default();
        self.hud_lifecycle.forget_geometry();
        if self.hud_lifecycle.wants_open() {
            let _ = self.hud_lifecycle.apply_placement(placement);
        }
        self.persist_hud_placement(placement);
        format!("HUD reset to {}", placement.anchor.label().to_lowercase())
    }

    /// Relative HUD move in physical pixels (right/down positive), clamped to the monitor work
    /// area. Clean entry point for semantic moves from the optional local-AI module: resolve a
    /// target anchor (`move_hud_to_anchor`) or pixel delta and call this.
    pub(crate) fn nudge_hud_pixels(&mut self, dx: i32, dy: i32) -> String {
        if dx == 0 && dy == 0 {
            return "HUD was not moved.".into();
        }
        let Some(actual) = self.hud_lifecycle.nudge_visible(dx, dy) else {
            return "HUD position unavailable; open HUD and wait for native coordinates.".into();
        };
        if actual == (0, 0) {
            return "HUD is already at the edge of the work area.".into();
        }
        // Native move already calculated the exact anchor-relative offset
        // from the clamped base coordinates, including queued rapid presses.
        let placement=self.hud_lifecycle.placement();
        self.persist_hud_placement(placement);
        let message = format!("HUD move requested {}", hud_delta_words(actual.0, actual.1));
        if actual != (dx, dy) {
            format!("{message} (clamped at the work-area edge)")
        } else {
            message
        }
    }

    /// Direct user-entered physical desktop coordinates; no recognition model,
    /// screenshot, or command parser involved.
    pub(crate) fn set_hud_absolute_pixels(&mut self,x:i32,y:i32)->String {
        let Some(receipt)=self.hud_lifecycle.set_absolute_visible(x,y) else {
            return "Open the HUD and wait for native position readback first.".into();
        };
        let placement=self.hud_lifecycle.placement();
        self.persist_hud_placement(placement);
        if receipt.applied==receipt.requested {
            format!("Position requested: X {} / Y {} px. Awaiting native readback.",receipt.applied.0,receipt.applied.1)
        } else {
            format!("Clamped to current monitor: X {} / Y {} px. Awaiting native readback.",receipt.applied.0,receipt.applied.1)
        }
    }

    /// Hook for the optional local-AI module: show a short plain-text reply in the open HUD,
    /// replacing the heard-phrase subtitle for a few seconds.
    pub(crate) fn set_ai_reply(&mut self, text: impl Into<String>) {
        self.hud_subtitle.set_ai_reply(text.into(), Instant::now());
    }

    /// Clears a previously shown local assistant response or explicit transcription.
    pub(crate) fn clear_ai_reply(&mut self) {
        self.hud_subtitle.clear_ai_reply();
    }
    /// Presentation-only handoff of an explicit local AI job result. The event
    /// is never fed into a parser, voice route, physical command, or service op.
    pub(crate) fn apply_ai_hud_caption(&mut self,event:crate::ai_controls::HudCaptionEvent) {
        use crate::ai_controls::HudCaptionEvent;
        match event {
            HudCaptionEvent::Reply(text)=>self.set_ai_reply(text),
            HudCaptionEvent::Transcript(text)=>self.hud_subtitle.set_ai_transcript(text,Instant::now()),
            HudCaptionEvent::Clear=>self.clear_ai_reply(),
        }
    }

    fn timed_dab_note(&self, target_s: u32, requested_s: u32, suffix: &str) -> String {
        let snap = self.bridge.snapshot();
        let temp = (snap.live.target_f.is_finite() && snap.live.target_f > 0.0)
            .then_some(snap.live.target_f);
        let clamp_note = if requested_s != target_s {
            format!(
                " (clamped from {requested_s} s to the {}-{} s device range)",
                dewpoint_voice::DAB_MIN_DURATION_S, dewpoint_voice::DAB_MAX_DURATION_S
            )
        } else {
            String::new()
        };
        match temp {
            Some(t) => format!("Device reports a {target_s} s session at {t:.0} °F{clamp_note}. {suffix}"),
            None => format!("Device reports a {target_s} s session{clamp_note}. {suffix}"),
        }
    }

    /// Voice-requested start through the guarded physical-control path. The core starts
    /// the active profile and applies the temporary session-length override in one scoped command.
    fn start_dab_timed(&mut self, requested_s: u32, host_scope: &TimedVoiceScope) -> String {
        if self.timed_dab.is_some() {
            return "A timed dab is already starting.".into();
        }
        let target_s = clamp_dab_duration(requested_s);
        let snap = self.bridge.snapshot();
        if !host_scope.matches_snapshot(&snap, Instant::now(), now_ms()) {
            let message = "Voice timed request expired or device/profile changed. Nothing was started; use Control Deck to review.".to_string();
            self.action_note = Some(message.clone());
            return message;
        }
        let Some(expected) = RenderControl::capture(
            self.bridge.owned_mode(),
            self.live_launch,
            self.bridge.is_closed(),
            &snap,
        ) else {
            let message = if snap.carta.is_some() {
                "Timed dab needs a connected Puffco; CARTA is read-only.".to_string()
            } else if snap.connection.status == dewpoint_core::snapshot::ConnStatus::Connected {
                "Timed dab needs a connected Puffco with verified identity (simulator and demo devices are excluded).".to_string()
            } else {
                "No Puffco connected; timed dab was not started.".to_string()
            };
            self.action_note = Some(message.clone());
            return message;
        };
        let slot = match voice_timed_profile(&snap, target_s) {
            Ok(slot) => slot,
            Err(message) => {
                self.action_note = Some(message.clone());
                return message;
            }
        };
        let Some(device) = PhysicalDeviceScope::from_snapshot(&snap) else {
            return "Timed start requires verified device identity.".into();
        };
        let plan = expected.plan(
            self.bridge.owned_mode(),
            self.live_launch,
            self.bridge.is_closed(),
            &snap,
            now_ms(),
            self.bridge.pending_count() != 0,
            crate::control_intents::ControlAction::StartTimed(target_s),
        );
        match plan {
            Ok((scope, op)) => match self.bridge.dispatch_control_scoped(scope, op) {
                Ok(id) => {
                    self.physical_pending.insert(id);
                    self.timed_dab = Some(TimedDab {
                        target_s,
                        requested_s,
                        device,
                        slot,
                        observed_ms: snap.live.updated_ms,
                        deadline: Instant::now() + Duration::from_secs(20),
                        start_action: Some(id),
                        phase: TimedDabPhase::Starting,
                    });
                    let message = format!(
                        "Starting dab for {target_s} s at the active profile temperature; waiting for the verified core response."
                    );
                    self.action_note = Some(message.clone());
                    self.refresh();
                    message
                }
                Err(e) => {
                    let message = format!("Timed dab was not started: {e}");
                    self.action_note = Some(message.clone());
                    self.show_action_blocked(e.to_string());
                    message
                }
            },
            Err(denied) => {
                let message = format!("Timed dab not allowed now: {denied:?}");
                self.action_note = Some(message.clone());
                self.show_control_denied(&denied);
                message
            }
        }
    }

    /// Called when a tracked physical-control action completes. Advances a pending timed dab.
    pub(crate) fn note_physical_result(
        &mut self,
        id: crate::core_bridge::ActionId,
        outcome: &Result<crate::core_bridge::ActionOutcome, String>,
    ) {
        if self.service_ui.voice_stop_grace.as_ref().is_some_and(|g|g.start_action==id) {
            if matches!(outcome,Ok(crate::core_bridge::ActionOutcome::EngineAccepted)) {
                if let Some(grace)=self.service_ui.voice_stop_grace.as_mut(){grace.accepted_by_core=true;}
            } else {self.service_ui.voice_stop_grace=None;}
        }
        if let Some((generation,label))=self.service_ui.voice_physical_actions.remove(&id) {
            let message=match outcome {
                Ok(crate::core_bridge::ActionOutcome::EngineAccepted)=>format!("{label} request accepted by core; device telemetry remains authoritative."),
                Err(e) if label=="Start"=>format!("Start not confirmed: {e}. If unsure whether heating began, say the wake word and Stop, or use manual Stop."),
                Err(e)=>format!("{label} not confirmed: {e}"),
                _ if label=="Start"=>"Start was not confirmed. If unsure whether heating began, use addressed or manual Stop.".into(),
                _=>format!("{label} was not confirmed."),
            };
            self.action_note=Some(message.clone());self.service_ui.voice_route_note=Some(message.clone());
            self.hud_subtitle.set_voice_result(generation.caption_generation(),&message,Instant::now());
        }
        let is_start = match self.timed_dab.as_ref() {
            Some(t) => t.start_action == Some(id),
            None => return,
        };
        if is_start {
            match outcome {
                Ok(crate::core_bridge::ActionOutcome::EngineAccepted) => {
                    if let Some(t) = self.timed_dab.as_mut() {
                        t.start_action = None;
                        t.phase = TimedDabPhase::AwaitSession;
                    }
                    self.action_note = Some("Start accepted; waiting for same-device session telemetry.".into());
                }
                Err(e) => {
                    self.timed_dab = None;
                    self.action_note = Some(format!("Timed dab not started: {e}"));
                }
                Ok(crate::core_bridge::ActionOutcome::PreviewRecorded) => {
                    self.timed_dab = None;
                    self.action_note = Some("Timed dab was not started; preview only.".into());
                }
            }
        }
    }

    /// Observes the accepted start only. Expiry and identity changes retire the request.
    pub(crate) fn step_timed_dab(&mut self) -> bool {
        let timed = match self.timed_dab.as_ref() {
            Some(t) => t,
            None => return false,
        };
        let snap = self.bridge.snapshot();
        if !timed.device.matches_snapshot(&snap) || snap.active_slot != Some(timed.slot) {
            self.timed_dab = None;
            self.action_note = Some("Timed start confirmation retired: device or active profile changed.".into());
            return true;
        }
        if Instant::now() >= timed.deadline {
            self.timed_dab = None;
            self.action_note = Some("Timed start confirmation expired; check device state before retrying.".into());
            return true;
        }
        if timed.phase != TimedDabPhase::AwaitSession
            || snap.live.stale || snap.live.updated_ms <= timed.observed_ms
            || now_ms().checked_sub(snap.live.updated_ms).is_none_or(|age| age > crate::control_intents::MAX_TELEMETRY_AGE_MS)
            || !snap.live.heating || !snap.live.planned_s.is_finite() || snap.live.planned_s <= 0.0 {
            return false;
        }
        let target_s = timed.target_s;
        let requested_s = timed.requested_s;
        self.timed_dab = None;
        self.action_note = Some(if (snap.live.planned_s - f64::from(target_s)).abs() < 0.5 {
            self.timed_dab_note(target_s, requested_s, "Confirmed from device telemetry.")
        } else {
            format!("Device reports a {:.0} s session instead of {target_s} s; check device state.", snap.live.planned_s)
        });
        true
    }
}

fn choice_chip(
    p: Palette,
    key: &'static str,
    title: &str,
    enabled: bool,
    selected: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let fg = if !enabled {
        DIM
    } else if selected {
        p.primary
    } else {
        TEXT
    };
    interactive_feedback(
        el().key(key)
            .role("button")
            .disabled(!enabled)
            .focusable(enabled)
            .aria_disabled(!enabled)
            .h(30.)
            .px(10.)
            .center()
            .radius(8.)
            .fill(ca(if selected { p.primary } else { p.tint }, if selected { 0.20 } else { 0.12 }))
            .border(
                1.,
                ca(
                    if selected { p.primary } else { 0xffffff },
                    if selected { 0.55 } else if enabled { 0.16 } else { 0.07 },
                ),
            )
            .child(label(title, 11.5, 600., fg)),
        p.primary,
        enabled,
    )
    .on_press(move |s: &mut State| on_press(s))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_service_host_candidate::HostError;
    #[test]
    fn voice_lighting_consumes_exact_host_basis_once_without_editor_or_heating() {
        use crate::live_device_control_candidate as gate;
        use dewpoint_core::{snapshot::{Snapshot,ConnStatus,DeviceInfo},fields::{Family,OpState},
            lantern::LanternKind,codec::Rgb,engine::Op};
        use dewpoint_voice::VoiceCommand as V;
        let mut s=Snapshot::default();
        let wall=now_ms();
        s.connection.status=ConnStatus::Connected;
        s.connection.device_id=Some("fixture-id".into());
        s.device=Some(DeviceInfo {serial:"fixture-serial".into(),family:Family::Peak,brightness:120,..Default::default()});
        s.live.state=OpState::Idle;
        s.live.updated_ms=wall;
        s.live.temp_display_epoch=Some(1);
        s.led.brightness=120;s.led.kind=Some(LanternKind::Static);
        s.led.color=Rgb::steady(12,34,56);
        s.lantern.kind=s.led.kind;s.lantern.color=s.led.color;
        fn ctx(snap:&Snapshot)->gate::Context<'_> {gate::Context {owner:gate::Owner::ExplicitLive,closed:false,pending:0,snapshot:snap}}
        let now=Instant::now();
        use crate::service_lifecycle::{ServiceAdmission,ServiceLifecycle,Effect};
        let mut lifecycle=ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission{microphone:true,..Default::default()});
        let effects=lifecycle.request_voice(Some(VoiceConfig{input_id:None,online_dictation:false,provider:VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast)})).unwrap();
        let Effect::StartVoice{ticket:generation,..}=effects[0] else {panic!("missing fake voice start")};
        let event=LocalVoiceReview::fixture(generation,V::LanternOn,&s,now);
        let mut last=None;
        assert!(matches!(voice_lighting_plan_once(&event,ctx(&s),now,wall,&mut last),Ok((_,Op::LanternStartWith{kind:LanternKind::Static,..}))));
        assert!(voice_lighting_plan_once(&event,ctx(&s),now,wall,&mut last).is_err());
        let mut changed=s.clone();changed.live.temp_display_epoch=Some(2);
        let later=now+Duration::from_millis(1);
        let event=LocalVoiceReview::fixture(generation,V::LanternOn,&s,later);
        assert!(voice_lighting_plan_once(&event,ctx(&changed),later,wall,&mut last).is_err());
        assert!(voice_lighting_plan_once(&event,ctx(&s),later,wall,&mut last).is_err());
        let later=later+Duration::from_millis(1);
        let event=LocalVoiceReview::fixture(generation,V::SetBrightness(128),&s,later);
        assert!(matches!(voice_lighting_plan_once(&event,ctx(&s),later,wall,&mut last),Ok((_,Op::SetBrightness{value:128}))));
        let later=later+Duration::from_millis(1);
        let event=LocalVoiceReview::fixture(generation,V::SetPalette("ocean".into()),&s,later);
        assert!(matches!(voice_lighting_plan_once(&event,ctx(&s),later,wall,&mut last),Ok((_,Op::SetLedParams{params})) if params.palette.as_deref()==Some("ocean")));
        assert!(direct_lighting_label(&V::AutoSessionGlow(true)).is_some());
        assert!(direct_lighting_label(&V::RunLedShow(None)).is_some());
        assert!(direct_lighting_label(&V::StopLedShow).is_some());
        assert!(direct_lighting_label(&V::SetPalette("neon".into())).is_some());
        assert!(direct_lighting_label(&V::BrightnessUp).is_none());
        assert!(direct_lighting_label(&V::StartDabSpecified{temp_f:510.,duration_s:60}).is_none());
        assert!(direct_lighting_label(&V::StartSession).is_none());
    }

    #[test]
    fn wake_editor_starts_empty_centers_caret_and_retains_typing_during_poll() {
        use crate::engine_session::{EngineSession,ServiceShutdown};
        use rune::{Env,Runtime,Ime};
        fn render(state:&State,_:&mut rune::Cx<State>)->El {
            voice_controls(crate::palette::THEMES[0],state).w(620.)
        }
        let (session,observed)=EngineSession::fake_service_fixture().unwrap();
        let (mut state,owner)=State::from_owned_session(session);
        state.live_launch=true;
        state.request_live_service(HostRequest::Poll);
        let wait=|s:&mut State| {
            let end=Instant::now()+Duration::from_secs(2);
            while s.bridge.service_pending(){
                s.poll_service_receipt();
                assert!(Instant::now()<end);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        wait(&mut state);
        let before=current_voice_prefs(&state);
        let mut rt=Runtime::new(state,render,(620.,1400.),Env::new(true,1.));
        rt.frame(0.);
        rt.click("service-voice-wake-custom");
        rt.frame(0.);
        assert_eq!(rt.state.service_ui.wake_editor.as_ref().unwrap().edit.text,"");
        rt.click("service-voice-wake-input");
        rt.frame(0.);
        let field=rt.elements().into_iter().find(|e|e.key.as_deref()==Some("service-voice-wake-input")).unwrap();
        let caret=field.caret.expect("empty focused editor caret");
        assert!((caret[0]-(field.rect[0]+field.rect[2]/2.)).abs()<4., "{caret:?} vs {:?}",field.rect);
        assert!((caret[1]+caret[3]/2.-(field.rect[1]+field.rect[3]/2.)).abs()<4.);
        rt.ime(Ime::Commit("H".into()));
        rt.frame(0.);
        assert_eq!(rt.state.service_ui.wake_editor.as_ref().unwrap().edit.text,"H");
        rt.update(|s,_|s.request_live_service(HostRequest::Poll));
        rt.frame(0.);
        rt.ime(Ime::Commit("ello".into()));
        rt.frame(0.);
        assert_eq!(rt.state.service_ui.wake_editor.as_ref().unwrap().edit.text,"Hello");
        assert_eq!(current_voice_prefs(&rt.state),before);
        rt.update(|s,_| wait(s));
        rt.ime(Ime::Commit(" Deck".into()));
        rt.frame(0.);
        assert_eq!(rt.state.service_ui.wake_editor.as_ref().unwrap().edit.text,"Hello Deck");
        rt.click("service-voice-wake-save");
        rt.update(|s,_| wait(s));
        rt.frame(0.);
        assert!(rt.state.service_ui.wake_editor.is_none());
        assert_eq!(current_voice_prefs(&rt.state).effective_wake(false),"hello deck");
        assert!(observed().iter().all(|entry|!entry.contains("voice-start")));
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services,ServiceShutdown::Verified);
    }

    #[test]
    fn voice_app_routes_apply_theme_preferences_and_navigation_locally() {
        use crate::navigation_model::Overlay;
        use crate::read_views::SessionFilter;
        use dewpoint_core::snapshot::{SessionSummary, Snapshot};
        use dewpoint_voice::AppPreference as P;
        let mut state = State::from_preview_snapshot(Snapshot::default());
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::SetTheme("nord".into())).as_deref(), Some("Theme set to Nordic Frost."));
        assert_eq!(state.theme, 1);
        assert!(state.apply_voice_app_route(&VoiceRoute::SetTheme("nope".into())).unwrap().contains("Unknown theme"));
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::NextTheme).as_deref(), Some("Theme set to Tokyo Night."));
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::PreviousTheme).as_deref(), Some("Theme set to Nordic Frost."));
        let pref = |option, on| VoiceRoute::SetPreference { option, on };
        assert_eq!(state.apply_voice_app_route(&pref(P::Captions, Some(false))).as_deref(), Some("Captions off."));
        assert_eq!(state.experience.setting("a11y_captions"), 1);
        assert_eq!(state.apply_voice_app_route(&pref(P::Captions, None)).as_deref(), Some("Captions on."));
        assert_eq!(state.experience.setting("a11y_captions"), 0);
        assert_eq!(state.apply_voice_app_route(&pref(P::HighContrast, None)).as_deref(), Some("High contrast on."));
        assert_eq!(state.experience.setting("a11y_contrast"), 1);
        assert_eq!(state.apply_voice_app_route(&pref(P::HighContrast, None)).as_deref(), Some("High contrast off."));
        assert_eq!(state.experience.setting("a11y_contrast"), 0);
        assert_eq!(state.apply_voice_app_route(&pref(P::ReducedMotion, Some(true))).as_deref(), Some("Reduced motion on."));
        assert_eq!(state.experience.setting("a11y_motion"), 1);
        assert_eq!(state.apply_voice_app_route(&pref(P::LargeHud, Some(true))).as_deref(), Some("Large HUD on."));
        assert_eq!(state.experience.setting("a11y_large"), 1);
        assert_eq!(state.apply_voice_app_route(&pref(P::Ambient, Some(true))).as_deref(), Some("Ambient particles on."));
        assert_eq!(state.experience.setting("ambient"), 1);
        assert_eq!(state.apply_voice_app_route(&pref(P::Humor, Some(true))).as_deref(), Some("Humor on."));
        assert_eq!(state.experience.setting("humor"), 1);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::SetTextSize(2)).as_deref(), Some("Text size set to Large."));
        assert_eq!(state.experience.setting("type_size"), 2);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::SetTextSize(2)).as_deref(), Some("Text size is already Large."));
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::SetReplyLength(1)).as_deref(), Some("Reply length set to Short."));
        assert_eq!(state.experience.setting("length"), 1);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::OpenDevicePicker).as_deref(), Some("Device picker opened."));
        assert_eq!(state.navigation.overlay, Overlay::DevicePicker);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::CloseDialog).as_deref(), Some("Dialog closed."));
        assert_eq!(state.navigation.overlay, Overlay::None);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::CloseDialog).as_deref(), Some("No dialog is open."));
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::ShowShortcuts).as_deref(), Some("Shortcuts shown."));
        assert_eq!(state.navigation.overlay, Overlay::Shortcuts);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::OpenCommandPalette).as_deref(), Some("Command palette opened."));
        assert_eq!(state.navigation.overlay, Overlay::Palette);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::ShowDailyChallenge).as_deref(),Some("Challenges. Daily, weekly and monthly goals."));
        assert_eq!(state.page,5);
        assert_eq!(state.achievement_tab,crate::bound_pages::achievements::Tab::Challenges);
        assert_eq!(state.bridge.pending_count(),0);
        assert_eq!(state.apply_voice_app_route(&VoiceRoute::FilterHistory(SessionFilter::Profile)).as_deref(), Some("Showing profile sessions."));
        assert_eq!(state.page, 4);
        assert_eq!(state.history_filter, SessionFilter::Profile);
        let mut snap = Snapshot::default();
        let record = crate::scored_result_fixture::scored_result_fixture(Snapshot::default()).last_result.unwrap();
        let summary = SessionSummary::from(&record);
        let latest_id = summary.id.clone();
        snap.sessions.push(summary);
        let mut state = State::from_preview_snapshot(snap);
        state.experience.set("history_device", serde_json::json!("previous device"), false);
        let message = state.apply_voice_app_route(&VoiceRoute::OpenLastSession).unwrap();
        assert!(message.contains("latest session"), "{message}");
        assert_eq!(state.page, 4);
        assert_eq!(state.history_filter, SessionFilter::All);
        assert_eq!(state.selected_session.as_deref(), Some(latest_id.as_str()));
        assert_eq!(state.experience.profile()["history_device"], "");
    }

    #[test]
    fn spoken_status_is_scoped_and_does_not_read_arbitrary_profile_names() {
        use dewpoint_core::snapshot::{Snapshot, ConnStatus, DeviceInfo};
        use VoiceStatusQuery::*;
        let mut snap=Snapshot::default();
        snap.device=Some(DeviceInfo {name:"Do not speak this device name".into(),..Default::default()});
        let now=20_000;
        let answer=voice_status_summary(Device,&snap,now);
        assert_eq!(status_speech(Device,&snap,&answer,1).as_deref(),Some("No device connected."));
        snap.connection.status=ConnStatus::Connected;
        snap.live.updated_ms=now;
        snap.active_slot=Some(0);
        let profile=snap.profiles.iter_mut().find(|p|p.slot==0).unwrap();
        profile.name="Do not speak this profile name".into();
        profile.temp_f=505.;
        profile.duration_s=60.;
        let answer=voice_status_summary(Profile,&snap,now);
        assert!(answer.contains("Do not speak this profile name"));
        assert_eq!(status_speech(Profile,&snap,&answer,1).as_deref(),Some("Active entry number 1 reports 505 degrees Fahrenheit for 60 seconds."));
        snap.live.stale=true;
        let answer=voice_status_summary(Profile,&snap,now);
        assert_eq!(status_speech(Profile,&snap,&answer,1).as_deref(),Some("Device readings are stale. Waiting for fresh data."));
        let answer=voice_status_summary(Device,&snap,now);
        let spoken=status_speech(Device,&snap,&answer,1).unwrap();
        assert!(spoken.contains("Fresh readings unavailable") && !spoken.contains("Do not speak"));
    }

    #[test]
    fn read_only_voice_queries_reject_disconnected_stale_and_incomplete_snapshots() {
        use dewpoint_core::snapshot::{Snapshot,ConnStatus,DeviceInfo};
        use VoiceStatusQuery::*;
        let mut snap=Snapshot::default();
        let now=20_000;
        for query in [Battery,Temperature,Session,Device,Profile] {
            assert_eq!(voice_status_summary(query,&snap,now),"No device connected.");
        }
        snap.connection.status=ConnStatus::Connected;
        snap.device=Some(DeviceInfo {name:"Fixture".into(),..Default::default()});
        snap.live.updated_ms=now;
        snap.live.battery_pct=65.;
        snap.live.temp_f=465.;
        assert_eq!(voice_status_summary(Battery,&snap,now),"Battery: 65%.");
        assert_eq!(voice_status_summary(Temperature,&snap,now),"Current temperature: 465 F.");
        assert_eq!(voice_status_summary(Session,&snap,now),"No active session.");
        assert_eq!(voice_status_summary(Profile,&snap,now),"No active flash profile reported.");
        snap.active_slot=Some(0);
        snap.session.active=true;
        snap.session.remaining_s=37.;
        assert!(voice_status_summary(Profile,&snap,now).contains("Slot 1:"));
        assert!(voice_status_summary(Session,&snap,now).contains("37 seconds"));
        snap.live.battery_pct=f64::NAN;
        assert!(voice_status_summary(Battery,&snap,now).contains("unavailable"));
        snap.live.stale=true;
        assert!(voice_status_summary(Temperature,&snap,now).contains("stale"));
        assert!(voice_status_summary(Device,&snap,now).contains("Fresh readings unavailable"));
        snap.live.stale=false;
        assert!(voice_status_summary(Session,&snap,now+crate::control_intents::MAX_TELEMETRY_AGE_MS+1).contains("stale"));
        let (_,note)=manual_voice_review(&dewpoint_voice::VoiceCommand::StartDabSpecified{temp_f:510.,duration_s:60});
        assert!(note.contains("510")&&note.contains("60 seconds")&&note.contains("Not executed"));
    }
    #[test]
    fn carta_voice_battery_reports_zero_full_or_unavailable_without_losing_telemetry() {
        let mut snap = crate::synthetic_fixture();
        snap.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
        let now = 20_000;
        for (level, expected) in [(Some(0), "Battery: 0%."), (Some(100), "Battery: 100%."), (None, "Current device readings are unavailable."), (Some(101), "Current device readings are unavailable."), (Some(255), "Current device readings are unavailable.")] {
            snap.carta.as_mut().unwrap().sample.as_mut().unwrap().battery_percent = level;
            assert_eq!(voice_status_summary(VoiceStatusQuery::Battery, &snap, now), expected);
            assert!(voice_status_summary(VoiceStatusQuery::Temperature, &snap, now).starts_with("Current temperature:"));
        }
        snap.carta.as_mut().unwrap().stale = true;
        assert!(voice_status_summary(VoiceStatusQuery::Battery, &snap, now).contains("stale"));
    }

    #[test]
    fn carta_voice_profile_preserves_reported_selection_provenance() {
        use dewpoint_core::snapshot::CartaSelection;
        let mut snap=crate::synthetic_fixture();
        for (selection,preset,caption,spoken) in [(CartaSelection::Manual,None,"Manual","manual mode"),
            (CartaSelection::Preset,Some(3),"Preset 3","a preset"),
            (CartaSelection::Standby,None,"Standby","standby"),
            (CartaSelection::Unknown,None,"Unknown","an unknown selection"),
            (CartaSelection::Preset,Some(255),"Unknown","an unknown selection")] {
            let v=snap.carta.as_mut().unwrap().sample.as_mut().unwrap();v.selection=selection;v.preset=preset;
            let answer=voice_status_summary(VoiceStatusQuery::Profile,&snap,20_000);
            assert!(answer.contains(caption),"{answer}");
            assert_eq!(status_speech(VoiceStatusQuery::Profile,&snap,&answer,1),
                Some(format!("CARTA reports {spoken}. Flash-profile details are unavailable.")));
        }
    }
    #[test]
    fn voice_settings_offer_optional_whisper_wake() {
        use rune::{Env,Runtime};
        fn render(state:&State,_:&mut rune::Cx<State>)->El {
            voice_controls(crate::palette::THEMES[0],state).w(620.)
        }
        let mut rt=Runtime::new(State::default(),render,(620.,900.),Env::new(true,1.));
        rt.frame(0.);
        assert!(rt.find("service-voice-toggle").is_some());
        assert!(rt.find("service-voice-wake-required").is_some());
        assert!(rt.find("service-voice-wake-optional").is_some());
        assert!(rt.elements().iter().filter_map(|e|e.text.as_deref()).any(|t|t.contains("Wake phrase required")));
        assert!(rt.find("service-voice-windows-fallback").is_none());
        assert!(rt.find("service-voice-wake-toggle").is_none());
        assert!(rt.find("service-voice-window-inc").is_none());
        rt.click("settings-disclosure-voice-advanced");
        rt.frame(0.);
        assert!(rt.find("service-voice-window-inc").is_some());
        assert!(rt.find("vocab-input").is_some());
        assert!(rt.find("alias-input").is_some());
        assert_eq!(rt.state.bridge.pending_count(), 0);
        assert!(rt.elements().iter().filter_map(|e|e.text.as_deref()).any(|t|t=="Turn on Hands-Free"));
        assert!(!rt.elements().iter().filter_map(|e|e.text.as_deref()).any(|t|t.contains("Windows offline")));
    }

    #[test]
    fn service_poll_accelerates_only_observed_live_voice() {
        use dewpoint_voice::VoiceState::*;
        let active = Some(Duration::from_millis(100));
        let slow = Some(Duration::from_millis(350));
        assert_eq!(service_poll_interval(false, true, Some(Listening), false), active);
        assert_eq!(service_poll_interval(true, true, Some(Listening), false), active);
        for state in [None, Some(Starting), Some(Muted), Some(Off), Some(NoMic),
            Some(PermissionDenied), Some(Unsupported), Some(Error)] {
            assert_eq!(service_poll_interval(false, true, state, false), slow);
        }
        assert_eq!(service_poll_interval(true, false, Some(Listening), false), slow);
        assert_eq!(service_poll_interval(false, false, Some(Listening), false), None);
        assert_eq!(service_poll_interval(true, true, Some(Listening), true), None);
    }

    #[test]
    fn idle_service_poll_is_paint_quiet_but_preserves_meter_and_semantic_changes() {
        use crate::engine_session::{EngineSession, ServiceShutdown};
        let (session,observed)=EngineSession::fake_service_fixture().unwrap();
        let (mut s,owner)=State::from_owned_session(session);
        s.page(0);
        let poll=|s:&mut State|{
            s.bridge.request_service(HostRequest::Poll).unwrap();
            let deadline=Instant::now()+Duration::from_secs(2);
            loop {
                let repaint=s.poll_service_receipt();
                if !s.bridge.service_pending(){break repaint;}
                assert!(Instant::now()<deadline);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        assert!(poll(&mut s),"initial status must paint");
        let old=s.service_ui.status.as_ref().unwrap().clone();
        for _ in 0..10 {assert!(!poll(&mut s),"identical background Poll forced a repaint");}
        assert_eq!(s.service_ui.status.as_ref(),Some(&old));
        s.page(6);
        assert!(poll(&mut s),"Settings must reflect pending-control release");
        s.page(0);
        s.service_ui.pending_control=Some(HostRequest::Poll);
        assert!(poll(&mut s),"explicit control completion must paint");
        let mut status=old;
        status.voice_status=Some(dewpoint_voice::VoiceStatus{
            state:VoiceState::Listening,detail:String::new(),last_phrase:None,last_phrase_seq:0,last_command:None,last_command_at:None,input_level:0.,engine:"fixture".into(),partial_phrase:None,wake_enabled:true,wake_word:"fixture".into(),phrase_window_ms:3000,wake_armed:false,wake_armed_remaining_ms:0,
        });
        let mut next=status.clone();
        next.voice_status.as_mut().unwrap().input_level=0.3;
        assert!(!host_status_paint_changed(Some(&status),&next,false));
        assert!(host_status_paint_changed(Some(&status),&next,true));
        next.voice_status.as_mut().unwrap().partial_phrase=Some("fixture caption".into());
        assert!(host_status_paint_changed(Some(&status),&next,false));
        next.voice_status.as_mut().unwrap().state=VoiceState::Muted;
        assert!(host_status_paint_changed(Some(&status),&next,false));
        assert!(observed().is_empty());
        drop(s);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services,ServiceShutdown::Verified);
    }

    #[test]
    fn spoken_model_lifecycle_obeys_confirmed_listening_and_pending_mute() {
        use crate::service_lifecycle::{Effect,ServiceAdmission,ServiceLifecycle};
        let config=VoiceConfig {input_id:Some("fixture-mic".into()),online_dictation:false,provider:VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::BaseBalanced)};
        let mut life=ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission {microphone:true,..Default::default()});
        let effects=life.request_voice(Some(config.clone())).unwrap();
        let Effect::StartVoice{ticket:g,..}=effects[0] else {panic!("voice fixture")};
        let mut host=HostStatus{api:Phase::Off,voice:Phase::Running{generation:g,config},voice_status:Some(dewpoint_voice::VoiceStatus{
            state:VoiceState::Listening,detail:String::new(),last_phrase:None,last_phrase_seq:0,last_command:None,last_command_at:None,input_level:0.,engine:"fixture".into(),partial_phrase:None,wake_enabled:true,wake_word:"fixture".into(),phrase_window_ms:3000,wake_armed:false,wake_armed_remaining_ms:0,
        }),voice_prefs:Default::default(),closing:false,resources_verified_quiescent:false};
        assert!(tts_can_reside(true,true,Some(&host),None));
        assert!(!tts_can_reside(false,true,Some(&host),None));
        assert!(!tts_can_reside(true,false,Some(&host),None));
        assert!(!tts_can_reside(true,true,Some(&host),Some(&HostRequest::Mute(true))));
        assert!(!tts_can_reside(true,true,Some(&host),Some(&HostRequest::Voice(None))));
        host.voice_status.as_mut().unwrap().state=VoiceState::Muted;
        assert!(!tts_can_reside(true,true,Some(&host),Some(&HostRequest::Mute(false))));
        host.voice_status.as_mut().unwrap().state=VoiceState::Listening;
        host.closing=true;
        assert!(!tts_can_reside(true,true,Some(&host),None));
        host.closing=false;host.voice_status=None;
        assert!(!tts_can_reside(true,true,Some(&host),None));
    }

    #[test]
    fn local_model_lock_persists_until_verified_voice_release() {
        let mut ui = ServiceUi::default();
        let config = VoiceConfig {
            input_id: Some("fixture-mic".into()), online_dictation: false,
            provider: VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::BaseBalanced),
        };
        use crate::service_lifecycle::{Effect, ServiceAdmission, ServiceLifecycle};
        let mut life = ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission {microphone:true,..Default::default()});
        let effects = life.request_voice(Some(config)).unwrap();
        assert!(matches!(effects[0], Effect::StartVoice {..}));
        ui.observe_voice_provider(life.phase_voice(),false);
        assert!(ui.local_voice_held);
        ui.observe_voice_provider(&Phase::Unconfirmed {message:"release unknown".into()},false);
        assert!(ui.local_voice_held);
        ui.observe_voice_provider(&Phase::Off,false);
        assert!(!ui.local_voice_held);
        assert!(local_whisper_start_config(&State::default()).is_none());
    }

    #[test]
    fn confirmed_voice_start_lease_preserves_exact_active_profile_and_normal_plan() {
        use crate::service_lifecycle::{Effect,ServiceAdmission,ServiceLifecycle};
        use crate::control_intents::ControlAction;
        use crate::engine_session::SessionMode;
        use dewpoint_core::{engine::Op,fields::{Family,ChamberType,OpState},snapshot::{Snapshot,ConnStatus,DeviceInfo,HeaterRawStatus}};
        let mut life=ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission{microphone:true,..Default::default()});
        let effects=life.request_voice(Some(VoiceConfig{input_id:None,online_dictation:false,provider:VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast)})).unwrap();
        let Effect::StartVoice{ticket:g,..}=effects[0] else {panic!("fixture generation")};
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.connection.device_id=Some("review-only-virtual".into());
        snap.device=Some(DeviceInfo{name:"Fixture Peak".into(),serial:"review-only".into(),family:Family::Peak,chamber:ChamberType::Xl,..Default::default()});
        snap.active_slot=Some(2);
        snap.live.state=OpState::Idle;
        snap.live.temp_display_epoch=Some(42);
        snap.live.updated_ms=now_ms();
        snap.live.temp_f=70.;snap.live.heater_raw_f=Some(70.);snap.live.heater_raw_status=HeaterRawStatus::Measured;snap.live.battery_pct=100.;
        let emitted=Instant::now();
        let review=LocalVoiceReview::fixture(g,dewpoint_voice::VoiceCommand::StartSession,&snap,emitted);
        let armed=Instant::now();
        let scope=review.start_scope(&snap,armed,now_ms()).unwrap();
        let pending=PendingVoiceStart{scope,armed_at:armed,action_revision:1,wake_word:"puffco".into(),wake_required:true,mode:VoiceStartMode::Confirm,last_seconds:8};
        assert!(pending.message(armed).contains("slot 3")&&pending.message(armed).contains("Nothing has started"));
        let onset=armed+Duration::from_millis(500);
        let decoded=onset+Duration::from_secs(1);
        assert!(!pending.valid_decision(g,decoded,armed,decoded),"pre-arm utterance rejected");
        assert!(!pending.valid_decision(g,decoded,decoded+Duration::from_secs(1),decoded),"future onset rejected");
        assert!(!pending.valid_decision(g,decoded,onset,armed),"future receipt rejected");
        assert!(!pending.valid_decision(g,decoded,onset,armed+Duration::from_secs(9)),"expired confirmation denied");
        assert!(pending.valid_decision(g,decoded,onset,decoded));
        assert!(pending.scope.matches(&snap,decoded,now_ms()));
        let mutations:[fn(&mut Snapshot);7]=[
            |s:&mut Snapshot|s.live.temp_display_epoch=Some(43),
            |s:&mut Snapshot|s.profiles[2].temp_f+=5.,
            |s:&mut Snapshot|s.active_slot=Some(1),
            |s:&mut Snapshot|s.live.stale=true,
            |s:&mut Snapshot|s.settings.emergency_cutoff_f-=15.,
            |s:&mut Snapshot|s.session.active=true,
            |s:&mut Snapshot|s.device.as_mut().unwrap().chamber=ChamberType::ThreeD,
        ];
        for mutate in mutations {
            let mut changed=snap.clone();mutate(&mut changed);
            assert!(!pending.scope.matches(&changed,decoded,now_ms()));
        }
        // The first phrase has only review evidence. A valid second phrase is
        // the one-use lease consumed before producing the normal guarded plan.
        let mut grace=VoiceStopGrace{scope:pending.scope.clone(),start_action:crate::core_bridge::ActionId(1),action_revision:2,accepted_by_core:false,observed_session:None};
        assert!(grace.matches(&snap,decoded,Some(2),true),"known pending start may be stopped");
        assert!(!grace.matches(&snap,decoded,Some(3),true),"another operation invalidates grace");
        assert!(!grace.matches(&snap,decoded,Some(2),false),"unaccepted start cannot grant grace");
        grace.accepted_by_core=true;
        let mut heating=snap.clone();heating.live.heating=true;heating.session.active=true;heating.session.started_at=Some("warmup-session".into());
        assert!(grace.matches(&heating,decoded,Some(2),false));
        let mut rebound=heating.clone();rebound.session.started_at=Some("different-session".into());
        assert!(!grace.matches(&rebound,decoded,Some(2),false));
        let mut stale=heating.clone();stale.live.stale=true;
        assert!(grace.matches(&stale,decoded,Some(2),false),"same-device emergency stop permits stale heat observation");
        let mut reconnect=stale.clone();reconnect.live.temp_display_epoch=Some(99);
        assert!(!grace.matches(&reconnect,decoded,Some(2),false));
        assert!(!grace.matches(&heating,armed+Duration::from_secs(9),Some(2),false));
        let mut once=Some(grace);
        assert!(once.take().is_some());assert!(once.take().is_none(),"followup stop is one-use");
        let mut lease=Some(pending);
        let accepted=lease.take().unwrap();
        assert!(accepted.valid_decision(g,decoded,onset,decoded));
        assert!(lease.take().is_none(),"duplicate confirmation has no lease");
        let mode=Some(SessionMode::CallerOwnedStore);
        let render=RenderControl::capture(mode,true,false,&snap).unwrap();
        assert!(matches!(render.plan(mode,true,false,&snap,now_ms(),false,ControlAction::Start),Ok((_,Op::Start{slot:Some(2)}))));
        assert!(matches!(render.plan(mode,true,false,&snap,now_ms(),false,ControlAction::SelectSlot(1)),Ok((_,Op::SelectSlot{slot:1}))));
        let mut stale=snap.clone();stale.live.stale=true;
        assert!(matches!(render.plan(mode,true,false,&stale,now_ms(),true,ControlAction::Stop),Ok((_,Op::Stop))));
    }

    fn voice_target_fixture() -> dewpoint_core::snapshot::Snapshot {
        use dewpoint_core::{fields::{Family, ChamberType, OpState}, snapshot::{Snapshot, ConnStatus, DeviceInfo}};
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.connection.device_id = Some("target-fixture".into());
        snap.device = Some(DeviceInfo {name: "Fixture Peak".into(), serial: "target-fixture".into(),
            family: Family::Peak, chamber: ChamberType::Xl, ..Default::default()});
        snap.active_slot = Some(0);
        snap.live.state = OpState::Idle;
        snap.live.temp_display_epoch = Some(13);
        snap.live.updated_ms = now_ms();
        snap.live.temp_f = 70.;
        snap.live.heater_raw_f = Some(70.);
        snap.live.heater_raw_status = dewpoint_core::snapshot::HeaterRawStatus::Measured;
        snap.live.battery_pct = 100.;
        snap
    }

    fn voice_target_ticket() -> Ticket {
        use crate::service_lifecycle::{Effect, ServiceAdmission, ServiceLifecycle};
        let mut lifecycle = ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission {
            microphone: true, ..Default::default()
        });
        let effects = lifecycle.request_voice(Some(VoiceConfig {
            input_id: None, online_dictation: false,
            provider: VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast),
        })).unwrap();
        let Effect::StartVoice {ticket, ..} = effects[0] else {panic!("fixture generation")};
        ticket
    }

    #[test]
    fn voice_target_draft_matches_control_deck_without_mutating_snapshot() {
        use crate::{engine_session::SessionMode, physical_control_render::TargetEdit};
        use dewpoint_voice::VoiceCommand as V;
        let snap = voice_target_fixture();
        let generation = voice_target_ticket();
        let before = snap.clone();
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut draft = None;
        // Visible draft is in the normal UI's exact format and admission path.
        for value in [400., 512.5, 590.] {
            let review = LocalVoiceReview::fixture(generation, V::SetTemp(value), &snap, Instant::now());
            let wall = now_ms();
            let expected = RenderControl::capture(mode, true, false, &snap).unwrap()
                .edit_target(mode, true, false, &snap, wall, false, draft.as_ref(), TargetEdit::Preset(value)).unwrap();
            assert_eq!(voice_target_draft(&review, mode, true, false, &snap, Instant::now(), wall, false, &mut draft), Ok(value));
            assert_eq!(draft.as_ref(), Some(&expected));
            assert_eq!(draft.as_ref().unwrap().value_f(), value);
            assert_eq!(snap, before, "no saved profile, live target or session changed");
        }
    }

    #[test]
    fn voice_target_draft_rejects_changed_or_unverified_context_and_preserves_existing() {
        use crate::{engine_session::SessionMode, physical_control_render::TargetEdit};
        use dewpoint_core::{fields::ChamberType, snapshot::{ConnStatus, Snapshot}};
        use dewpoint_voice::VoiceCommand as V;
        let snap = voice_target_fixture();
        let generation = voice_target_ticket();
        let mode = Some(SessionMode::CallerOwnedStore);
        let wall = now_ms();
        let mut draft = Some(RenderControl::capture(mode, true, false, &snap).unwrap()
            .edit_target(mode, true, false, &snap, wall, false, None, TargetEdit::Preset(510.)).unwrap());
        let existing = draft.clone();
        let review = LocalVoiceReview::fixture(generation, V::SetTemp(525.), &snap, Instant::now());
        let mutations: [fn(&mut Snapshot); 8] = [
            |s| s.live.stale = true,
            |s| s.connection.status = ConnStatus::Disconnected,
            |s| s.live.temp_display_epoch = Some(14),
            |s| s.active_slot = Some(1),
            |s| s.profiles[0].temp_f += 5.,
            |s| s.device.as_mut().unwrap().chamber = ChamberType::Unknown,
            |s| s.session.active = true,
            |s| s.scan.scanning = true,
        ];
        for mutate in mutations {
            let mut changed = snap.clone();
            mutate(&mut changed);
            assert!(voice_target_draft(&review, mode, true, false, &changed, Instant::now(), now_ms(), false, &mut draft).is_err());
            assert_eq!(draft, existing);
        }
        for (owned, live, closed, pending) in [
            (None, false, false, false),
            (mode, false, false, false),
            (mode, true, true, false),
            (mode, true, false, true),
        ] {
            assert!(voice_target_draft(&review, owned, live, closed, &snap, Instant::now(), now_ms(), pending, &mut draft).is_err());
            assert_eq!(draft, existing);
        }
        assert!(voice_target_draft(&review, mode, true, false, &snap, Instant::now()+Duration::from_secs(3), now_ms(), false, &mut draft).is_err());
        for value in [399., 591., f64::NAN, f64::INFINITY] {
            let invalid = LocalVoiceReview::fixture(generation, V::SetTemp(value), &snap, Instant::now());
            assert!(voice_target_draft(&invalid, mode, true, false, &snap, Instant::now(), now_ms(), false, &mut draft).is_err());
            assert_eq!(draft, existing);
        }
        // A new request for a changed active profile must not take over an old draft.
        let mut changed = snap.clone();
        changed.active_slot = Some(1);
        let rebound = LocalVoiceReview::fixture(generation, V::SetTemp(525.), &changed, Instant::now());
        assert!(voice_target_draft(&rebound, mode, true, false, &changed, Instant::now(), now_ms(), false, &mut draft).is_err());
        assert_eq!(draft, existing);
    }

    #[test]
    fn local_review_navigates_with_manual_denial_and_never_dispatches() {
        use crate::engine_session::{EngineSession,ServiceShutdown};
        use dewpoint_voice::VoiceCommand;
        let (session,observed)=EngineSession::fake_service_fixture().unwrap();
        let (mut state,owner)=State::from_owned_session(session);
        state.live_launch=true;
        state.request_live_service(HostRequest::Poll);
        let wait=|s:&mut State| {
            let until=Instant::now()+Duration::from_secs(2);
            while s.bridge.service_pending() {
                s.poll_service_receipt();
                assert!(Instant::now()<until);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        wait(&mut state);
        state.ai=Some(crate::ai_controls::AiService::voice_setup_fixture().0);
        let want=local_whisper_start_config(&state).unwrap();
        state.request_live_service(HostRequest::Voice(Some(want)));
        wait(&mut state);
        let Phase::Running{generation,..}=state.service_ui.status.as_ref().unwrap().voice else {panic!("fake voice not running")};
        let now=Instant::now();
        let review=LocalVoiceReview::fixture(generation,VoiceCommand::SelectSlot(2),&state.bridge.snapshot(),now);
        let before=state.bridge.snapshot();
        let page_before=state.page;
        let message=state.present_local_voice_review(&review,now);
        assert_eq!(state.page,page_before,"background review does not navigate/focus");
        assert!(message.contains("Not executed")&&message.contains("No verified Puffco")&&message.contains("slot 3"));
        assert_eq!(state.action_note.as_deref(),Some(message.as_str()));
        let target_review=LocalVoiceReview::fixture(generation,VoiceCommand::SetTemp(525.),&before,now);
        let target_note=state.present_local_voice_review(&target_review,Instant::now());
        assert!(target_note.contains("Target draft unchanged. Not applied")&&target_note.contains("No verified Puffco"));
        assert!(state.setpoint_draft.is_none());
        assert_eq!(state.page,page_before,"background target denial must not navigate/focus");
        assert_eq!(state.bridge.pending_count(),0);
        let review=LocalVoiceReview::fixture(generation,VoiceCommand::StartSession,&before,now);
        let message=state.present_local_voice_review(&review,now);
        assert_eq!(state.page,page_before);
        assert!(message.contains("Use Start")&&message.contains("Not ready"));
        assert!(state.service_ui.voice_start_pending.is_none());
        let denial=state.handle_voice_start_decision(generation,VoiceReviewDecision::ConfirmStart,now,now,now).unwrap();
        assert!(denial.contains("No armed"));
        assert_eq!(*state.bridge.snapshot(),*before);
        assert_eq!(state.bridge.pending_count(),0);
        assert!(state.timed_dab.is_none());
        assert_eq!(observed(),["voice-start"]);
        state.page(3);
        let note=state.present_local_voice_review(&review,now+Duration::from_secs(3));
        assert!(note.contains("expired"));
        assert_eq!(state.page,3,"expired recognition must not navigate");
        state.request_live_service(HostRequest::Voice(None));
        wait(&mut state);
        assert_eq!(observed(),["voice-start","voice-stop"]);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services,ServiceShutdown::Verified);
    }

    #[test]
    fn default_setup_completion_dispatches_once_only_after_idle_exact_preference() {
        use crate::engine_session::{EngineSession,ServiceShutdown};
        let (session,observed) = EngineSession::fake_service_fixture().unwrap();
        let (mut state,owner) = State::from_owned_session(session);
        state.live_launch = true;
        state.request_live_service(HostRequest::Poll);
        let wait = |s:&mut State| {
            let end=Instant::now()+Duration::from_secs(2);
            while s.bridge.service_pending() {
                s.poll_service_receipt();
                assert!(Instant::now()<end);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        wait(&mut state);
        let (ai,ticket)=crate::ai_controls::AiService::voice_setup_fixture();
        state.ai=Some(ai);
        state.service_ui.voice_auto_setup=Some(VoiceAutoSetup {ticket,saved_endpoint:None});
        assert!(state.local_whisper_voice_owned());
        assert!(state.ai_service().is_none());
        assert!(observed().is_empty());
        // A Poll won first; retain the exact setup authorization, then
        // consume the success once the bridge is idle.
        state.request_live_service(HostRequest::Poll);
        assert!(!state.poll_default_voice_setup());
        assert!(state.voice_auto_setup_pending());
        wait(&mut state);
        assert!(state.poll_default_voice_setup());
        assert!(!state.voice_auto_setup_pending());
        assert!(state.local_whisper_voice_owned());
        assert!(!state.poll_default_voice_setup());
        wait(&mut state);
        assert_eq!(observed(),["voice-start"]);
        state.request_live_service(HostRequest::Voice(None));
        wait(&mut state);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services,ServiceShutdown::Verified);
    }

    #[test]
    fn cancelled_or_changed_default_setup_cannot_start_even_with_ready_receipt() {
        use crate::engine_session::{EngineSession,ServiceShutdown};
        for changed in [false,true] {
            let (session,observed)=EngineSession::fake_service_fixture().unwrap();
            let (mut state,owner)=State::from_owned_session(session);
            state.live_launch=true;
            state.service_ui.status=Some(HostStatus {api:Phase::Off,voice:Phase::Off,voice_status:None,
                voice_prefs:VoicePrefs::default(),closing:false,resources_verified_quiescent:true});
            let (ai,ticket)=crate::ai_controls::AiService::voice_setup_fixture();
            state.ai=Some(ai);
            state.service_ui.voice_auto_setup=Some(VoiceAutoSetup {ticket,
                saved_endpoint:changed.then(||"other-fixture-endpoint".into())});
            if changed { assert!(state.poll_default_voice_setup()); }
            else { state.cancel_default_voice_setup(); }
            assert!(!state.voice_auto_setup_pending());
            assert!(!state.poll_default_voice_setup());
            assert!(!state.bridge.service_pending());
            assert!(observed().is_empty());
            assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services,ServiceShutdown::Verified);
        }
    }

    #[test]
    fn initial_service_status_is_owner_scoped_and_one_shot_while_quiescent() {
        let mut ui = ServiceUi::default();
        assert!(!ui.needs_initial_status(false, false));
        assert!(!ui.needs_initial_status(true, true));
        assert!(ui.needs_initial_status(true, false));
        ui.status_bootstrap_attempted = true;
        assert!(!ui.needs_initial_status(true, false));
        // Observed Off still prevents an automatic bootstrap retry. Manual
        // Check service status remains available if a first read failed.
        ui.status = Some(HostStatus {
            api: Phase::Off,
            voice: Phase::Off,
            voice_status: None,
            voice_prefs: VoicePrefs::default(),
            closing: false,
            resources_verified_quiescent: true,
        });
        ui.status_bootstrap_attempted = false;
        assert!(!ui.needs_initial_status(true, false));
    }

    #[test]
    fn live_startup_reads_fake_service_options_without_starting_capture_or_device() {
        use crate::engine_session::{EngineSession, ServiceShutdown};
        let (session, observed) = EngineSession::fake_service_fixture().unwrap();
        let (mut state, owner) = State::from_owned_session(session);
        state.live_launch = true;
        let mut rt = rune::Runtime::new(state, crate::view, (1180., 760.), rune::Env::new(true, 1.));
        rt.update(|s, tx| { s.poll_service_runtime(tx); });
        assert!(rt.state.bridge.service_pending());
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            rt.update(|s, tx| { s.refresh(); s.poll_service_runtime(tx); });
            if !rt.state.bridge.service_pending() && rt.state.service_ui.status.is_some() {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let status = rt.state.service_ui.status.as_ref().unwrap();
        assert!(matches!(status.voice, Phase::Off));
        assert!(matches!(status.api, Phase::Off));
        assert!(!rt.state.bridge.snapshot().scan.scanning);
        assert!(rt.state.bridge.snapshot().device.is_none());
        // Status is now known and quiescent, so additional frames won't queue
        // another read or perform any microphone/listener operations.
        rt.update(|s, tx| { s.poll_service_runtime(tx); });
        assert!(!rt.state.bridge.service_pending());
        assert!(observed().is_empty());
        drop(rt);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services, ServiceShutdown::Verified);
        assert!(observed().is_empty());
    }

    #[test]
    fn rapid_hud_moves_coalesce_and_do_not_lose_new_wake_preferences() {
        let mut queue = HudPreferenceQueue::default();
        let initial = VoicePrefs::default();
        let first = HudPlacement { anchor: HudPlacementAnchor::TopLeft, offset: [1, 0] };
        let second = HudPlacement { anchor: HudPlacementAnchor::TopLeft, offset: [5, 0] };
        let third = HudPlacement { anchor: HudPlacementAnchor::TopLeft, offset: [25, -2] };
        queue.remember(first);
        let sent = queue.take_for_save(&initial).unwrap();
        assert_eq!(HudPlacement::from_prefs(&sent), first);
        queue.remember(second);
        queue.remember(third);
        // A receipt for the first write must not restore the older placement.
        assert!(!queue.follows_receipt());
        let mut saved = sent;
        saved.wake_enabled = false;
        saved.phrase_window_ms = 6_500;
        let final_save = queue.take_for_save(&saved).unwrap();
        assert_eq!(HudPlacement::from_prefs(&final_save), third);
        assert!(final_save.same_recognition_options(&saved));
        assert!(queue.follows_receipt());
        // A repeat of the observed placement is a no-op.
        queue.remember(third);
        assert!(queue.take_for_save(&final_save).is_none());
    }

    #[test]
    fn reviewed_voice_commands_route_to_manual_controls_without_execution() {
        use dewpoint_voice::VoiceCommand as V;
        assert_eq!(voice_page(LocalPage::Appearance), (7, "Appearance"));
        for (command, page) in [(V::StartSession, 0), (V::StopSession, 0),
            (V::SelectSlot(2), 2), (V::RunCurve(None), 1), (V::LanternOn, 3)] {
            let (route, note) = manual_voice_review(&command);
            assert_eq!(route, page);
            assert!(note.contains(&dewpoint_voice::command_label(&command)));
            assert!(note.contains("Not executed"));
        }
        for command in [V::Scan, V::Disconnect] {
            let (_, note) = manual_voice_review(&command);
            assert!(note.contains("Device Picker"));
            assert!(note.contains("Not executed"));
        }
        for command in [V::PowerOff, V::Sleep] {
            let (_, note) = manual_voice_review(&command);
            assert!(note.contains("does not expose"));
            assert!(note.contains("Not executed"));
        }
    }

    #[test]
    fn voice_timed_start_accepts_in_bounds_duration_for_unique_active_profile() {
        let mut snap = dewpoint_core::snapshot::Snapshot::default();
        assert!(voice_timed_profile(&snap, 120).is_err());
        snap.active_slot = Some(0);
        snap.profiles[0].duration_s = 45.0;
        assert_eq!(voice_timed_profile(&snap, 120), Ok(0));
        assert_eq!(voice_timed_profile(&snap, 45), Ok(0));
        assert!(voice_timed_profile(&snap, 5).is_err());
        assert!(voice_timed_profile(&snap, 300).is_err());
        snap.profiles[0].duration_s = f64::NAN;
        assert!(voice_timed_profile(&snap, 45).is_err());
    }
    #[test]
    fn timed_observer_confirms_planned_duration_from_telemetry() {
        use dewpoint_core::{fields::Family, snapshot::{ConnStatus, DeviceInfo, Snapshot}};
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.connection.device_id = Some("fixture-link".into());
        snap.device = Some(DeviceInfo { serial: "fixture-serial".into(), family: Family::Peak, is_demo: false, ..Default::default() });
        snap.live.temp_display_epoch = Some(1);
        snap.active_slot = Some(0);
        snap.profiles[0].duration_s = 45.0;
        let identity = PhysicalDeviceScope::from_snapshot(&snap).unwrap();
        snap.live.heating = true;
        let now = now_ms();
        snap.live.updated_ms = now.saturating_sub(10);
        snap.live.planned_s = 120.0;
        snap.live.total_s = 50.0;
        let mut state = crate::State::from_preview_snapshot(snap);
        state.timed_dab = Some(TimedDab { target_s: 120, requested_s: 120, device: identity, slot: 0, observed_ms: now.saturating_sub(20), deadline: Instant::now()+Duration::from_secs(20), start_action: None, phase: TimedDabPhase::AwaitSession });
        assert!(state.step_timed_dab());
        assert!(state.timed_dab.is_none());
        assert!(state.action_note.as_deref().is_some_and(|n| n.contains("Confirmed from device telemetry")));
    }
    #[test]
    fn timed_observer_retires_expired_or_reconnected_requests_without_dispatch() {
        use dewpoint_core::{fields::Family, snapshot::{ConnStatus, DeviceInfo, Snapshot}};
        let mut snap = Snapshot::default();
        snap.connection.status = ConnStatus::Connected;
        snap.connection.device_id = Some("fixture-link".into());
        snap.device = Some(DeviceInfo { serial: "fixture-serial".into(), family: Family::Peak, is_demo: false, ..Default::default() });
        snap.live.temp_display_epoch = Some(1);
        snap.active_slot = Some(0);
        let identity = PhysicalDeviceScope::from_snapshot(&snap).unwrap();
        let mut state = crate::State::from_preview_snapshot(snap.clone());
        state.timed_dab = Some(TimedDab { target_s: 45, requested_s: 45, device: identity.clone(), slot: 0, observed_ms: 0, deadline: Instant::now(), start_action: None, phase: TimedDabPhase::AwaitSession });
        assert!(state.step_timed_dab());
        assert!(state.timed_dab.is_none());
        assert_eq!(state.bridge.pending_count(), 0);
        snap.live.temp_display_epoch = Some(2);
        let mut reconnected = crate::State::from_preview_snapshot(snap);
        reconnected.timed_dab = Some(TimedDab { target_s: 45, requested_s: 45, device: identity, slot: 0, observed_ms: 0, deadline: Instant::now()+Duration::from_secs(20), start_action: None, phase: TimedDabPhase::AwaitSession });
        assert!(reconnected.step_timed_dab());
        assert!(reconnected.timed_dab.is_none());
        assert_eq!(reconnected.bridge.pending_count(), 0);
    }
    #[test]
    fn api_ui_modes_are_explicit_and_never_persist_or_promote_readonly() {
        use crate::engine_session::{EngineSession, ServiceShutdown};
        use rune::{Env, Runtime};
        fn render(state: &State, _: &mut rune::Cx<State>) -> El {
            api_controls(crate::palette::THEMES[0], state).w(620.)
        }
        let wait = |state: &mut State| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while state.bridge.service_pending() {
                state.poll_service_receipt();
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        let mut preview = Runtime::new(State::default(), render, (620., 500.), Env::new(true, 1.));
        preview.frame(0.);
        preview.click("service-api-writes-start");
        assert!(!preview.state.bridge.service_pending());
        assert!(preview.state.service_ui.status.is_none());
        let (session, observed) = EngineSession::fake_service_fixture().unwrap();
        let (mut state, owner) = State::from_owned_session(session);
        state.live_launch = true;
        state.request_live_service(HostRequest::Poll);
        wait(&mut state);
        let port = state.bridge.snapshot().settings.api_port;
        let enabled_pref = state.bridge.snapshot().settings.api_enabled;
        let mut rt = Runtime::new(state, render, (620., 500.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("service-api-toggle");
        rt.update(|s,_| wait(s));
        rt.frame(0.);
        assert!(matches!(rt.state.service_ui.status.as_ref().unwrap().api,
            Phase::Running { config, .. } if config == ApiConfig::read_only(port)));
        assert!(rt.find("service-api-writes-start").is_none());
        rt.update(|s,_| s.start_api_service(true)); // stale click, not a new start
        assert!(!rt.state.bridge.service_pending());
        rt.click("service-api-toggle");
        rt.update(|s,_| wait(s));
        rt.frame(0.);
        assert!(matches!(rt.state.service_ui.status.as_ref().unwrap().api, Phase::Off));
        rt.click("service-api-writes-start");
        rt.update(|s,_| wait(s));
        rt.frame(0.);
        assert!(matches!(rt.state.service_ui.status.as_ref().unwrap().api,
            Phase::Running { config, .. } if config == ApiConfig::with_writes(port)));
        rt.click("service-api-toggle");
        rt.update(|s,_| wait(s));
        rt.frame(0.);
        rt.click("service-api-toggle");
        rt.update(|s,_| wait(s));
        assert!(matches!(rt.state.service_ui.status.as_ref().unwrap().api,
            Phase::Running { config, .. } if config == ApiConfig::read_only(port)));
        assert_eq!(rt.state.bridge.snapshot().settings.api_enabled, enabled_pref);
        assert_eq!(rt.state.bridge.snapshot().settings.api_port, port);
        assert_eq!(observed().iter().filter(|event| **event == "api-start").count(), 3);
        assert!(observed().iter().all(|event| !event.contains("voice-start")));
        drop(rt);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services, ServiceShutdown::Verified);
    }

    #[test]
    fn service_feedback_does_not_confirm_ok_without_matching_state_or_publication() {
        let mut reply = HostReply {
            status: HostStatus {
                api: Phase::Off,
                voice: Phase::Off,
                voice_status: None,
                voice_prefs: Default::default(),
                closing: false,
                resources_verified_quiescent: true,
            },
            result: Ok(()),
            inputs: None,
            routes: vec![],
            api_publication_errors: vec![],
        };
        assert_eq!(
            service_receipt(&HostRequest::Api(Some(ApiConfig::read_only(8137))), &reply).state,
            FeedbackState::Unconfirmed
        );
        let mut lifecycle = crate::service_lifecycle::ServiceLifecycle::for_explicitly_owned_host(
            crate::service_lifecycle::ServiceAdmission { loopback_control_api: true, ..Default::default() });
        let ro = ApiConfig::read_only(8137);
        let rw = ApiConfig::with_writes(8137);
        let effects = lifecycle.request_api(Some(ro)).unwrap();
        let crate::service_lifecycle::Effect::StartApi { ticket, .. } = effects[0] else { panic!("missing start") };
        lifecycle.complete_api_start(ticket, Ok(ro)).unwrap();
        reply.status.api = lifecycle.phase_api().clone();
        assert_eq!(service_receipt(&HostRequest::Api(Some(rw)), &reply).state, FeedbackState::Unconfirmed);
        assert_eq!(service_receipt(&HostRequest::Api(Some(ro)), &reply).state, FeedbackState::Confirmed);
        reply.status.api = Phase::Off;
        assert_eq!(
            service_receipt(&HostRequest::Api(None), &reply).state,
            FeedbackState::Confirmed
        );
        assert_eq!(
            service_receipt(&HostRequest::Voice(None), &reply).state,
            FeedbackState::Confirmed
        );
        reply
            .api_publication_errors
            .push("fixture publish failure".into());
        assert_eq!(
            service_receipt(&HostRequest::Api(None), &reply).state,
            FeedbackState::Unconfirmed
        );
        reply.result = Err(HostError::WorkerClosed);
        assert_eq!(
            service_receipt(&HostRequest::Voice(None), &reply).state,
            FeedbackState::Denied
        );
        assert_eq!(action_lane(&HostRequest::Poll), None);
        assert_eq!(
            pending_label(&HostRequest::Mute(false)),
            "Unmuting microphone..."
        );
    }
    #[test]
    fn voice_next_step_examples_and_editor_hints_cover_human_states() {
        use GuidanceTone::*;
        let preview = voice_next_step(false, false, false, false, None, false, None, false, false, true);
        assert!(preview.0.contains("live service") && preview.0.contains("Preview") && preview.1 == Note, "{preview:?}");
        let setting_up = voice_next_step(true, true, true, false, Some(&Phase::Off), false, None, true, false, true);
        assert!(setting_up.0.contains("not listening yet") && setting_up.1 == Attention, "{setting_up:?}");
        let loading = voice_next_step(true, false, false, false, None, false, None, true, false, true);
        assert!(loading.0.contains("Checking saved voice options") && loading.1 == Attention, "{loading:?}");
        let off = voice_next_step(true, true, false, false, Some(&Phase::Off), false, None, true, true, true);
        assert!(off.0.contains("Turn on Hands-Free") && off.1 == Note, "{off:?}");
        let no_ai = voice_next_step(true, true, false, false, Some(&Phase::Off), false, None, false, true, true);
        assert!(no_ai.0.contains("Whisper is not ready") && no_ai.1 == Attention, "{no_ai:?}");
        let held = voice_next_step(true, true, false, true, Some(&Phase::Off), false, None, true, false, true);
        assert!(held.0.contains("still releasing") && held.1 == Attention, "{held:?}");
        let unconfirmed = voice_next_step(true, true, false, false, Some(&Phase::Unconfirmed { message: "x".into() }), false, None, true, true, true);
        assert!(unconfirmed.0.contains("Verify microphone release"), "{unconfirmed:?}");
        let failed = voice_next_step(true, true, false, false, Some(&Phase::Failed { message: "x".into() }), false, None, true, true, true);
        assert!(failed.0.contains("Reset voice service to Off"), "{failed:?}");
        let listening = voice_next_step(true, true, false, false, None, true, Some(VoiceState::Listening), true, true, true);
        assert!(listening.0.contains("one sentence") && listening.1 == Good, "{listening:?}");
        let muted = voice_next_step(true, true, false, false, None, true, Some(VoiceState::Muted), true, true, true);
        assert!(muted.0.contains("Unmute") && muted.1 == Attention, "{muted:?}");
        let no_mic = voice_next_step(true, true, false, false, None, true, Some(VoiceState::NoMic), true, true, true);
        assert!(no_mic.0.contains("Stop the microphone") && no_mic.0.contains("input below") && no_mic.1 == Error, "{no_mic:?}");
        let denied = voice_next_step(true, true, false, false, None, true, Some(VoiceState::PermissionDenied), true, true, true);
        assert!(denied.0.contains("Windows blocked microphone access") && denied.0.contains("privacy settings") && denied.1 == Error, "{denied:?}");
        let unsupported = voice_next_step(true, true, false, false, None, true, Some(VoiceState::Unsupported), true, true, true);
        assert!(unsupported.0.contains("cannot capture speech") && unsupported.0.contains("another input below") && unsupported.1 == Error, "{unsupported:?}");
        let error = voice_next_step(true, true, false, false, None, true, Some(VoiceState::Error), true, true, true);
        assert!(error.0.contains("hit an error") && error.1 == Error, "{error:?}");
        let worker = voice_next_step(true, true, false, false, None, true, Some(VoiceState::Off), true, true, true);
        let optional = voice_next_step(true, true, false, false, None, true, Some(VoiceState::Listening), true, true, false);
        assert!(optional.0.contains("no wake phrase is needed"), "{optional:?}");
        assert!(worker.0.contains("capture is not confirmed") && worker.1 == Attention, "{worker:?}");
        let direct = voice_examples("Puffco", VoiceStartMode::Direct, true);
        assert!(direct.contains("\"Puffco, start a dab\"") && direct.contains("\"Puffco start\"") && direct.contains("\"Puffco mute\"") && direct.contains("\"Puffco stop\""), "{direct}");
        let confirm = voice_examples("Puffco", VoiceStartMode::Confirm, true);
        assert!(confirm.contains("\"Puffco, start a dab\"") && confirm.contains("\"Puffco start\"") && confirm.contains("\"Puffco confirm start\"") && !confirm.contains("mute\" /"), "{confirm}");
        let custom = voice_examples("hello deck", VoiceStartMode::Direct, true);
        assert!(custom.contains("\"hello deck start\"") && custom.contains("\"hello deck stop\""), "{custom}");
        let optional = voice_examples("Puffco", VoiceStartMode::Direct, false);
        assert!(optional.contains("\"start a dab\"") && optional.contains("\"mute\"") && !optional.contains("Puffco"), "{optional}");
        let optional_confirm = voice_examples("Puffco", VoiceStartMode::Confirm, false);
        assert!(optional_confirm.contains("\"confirm start\"") && optional_confirm.contains("\"open settings\""), "{optional_confirm}");
        for (wake, phrase) in [("Puffco", "Puffco, start a dab"), ("Puffco", "Puffco start"), ("hello deck", "hello deck, start a dab"), ("hello deck", "hello deck start")] {
            assert!(dewpoint_voice::exact_direct_start_phrase(phrase, wake), "UI example not admitted as exact Direct Start: {phrase}");
        }
        assert!(wake_editor_status("", false, false).0.contains("Type 1–4 English words"));
        assert!(wake_editor_status("   ", false, false).0.contains("Save phrase"));
        assert!(wake_editor_status("puffco", false, false).0.contains("cannot be saved"));
        assert_eq!(wake_editor_status("puffco", false, false).1, 0xf87171);
        assert!(wake_editor_status("hello deck", true, false).0.contains("Ready to save"));
        assert!(wake_editor_status("hello deck", true, true).0.contains("Saving the new wake phrase"));
    }
    #[test]
    fn preview_and_rendered_voice_states_show_next_steps_and_examples() {
        use crate::engine_session::{EngineSession, ServiceShutdown};
        use rune::{Env, Runtime};
        fn render(state: &State, _: &mut rune::Cx<State>) -> El {
            voice_controls(crate::palette::THEMES[0], state).w(620.)
        }
        let text = |rt: &Runtime<State>, key: &str| {
            rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.text)
        };
        let mut preview = Runtime::new(State::default(), render, (620., 900.), Env::new(true, 1.));
        preview.frame(0.);
        assert!(text(&preview, "service-voice-next-step").unwrap().contains("live service"));
        assert!(text(&preview, "service-voice-caption").unwrap().contains("Voice is off"));
        assert!(text(&preview, "service-voice-examples").is_none());

        let (session, _observed) = EngineSession::fake_service_fixture().unwrap();
        let (mut state, owner) = State::from_owned_session(session);
        state.live_launch = true;
        state.request_live_service(HostRequest::Poll);
        let wait = |s: &mut State| {
            let end = Instant::now() + Duration::from_secs(2);
            while s.bridge.service_pending() {
                s.poll_service_receipt();
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(3));
            }
        };
        wait(&mut state);
        state.ai = Some(crate::ai_controls::AiService::voice_setup_fixture().0);
        let want = local_whisper_start_config(&state).unwrap();
        state.request_live_service(HostRequest::Voice(Some(want)));
        wait(&mut state);
        let fake_status = |state: VoiceState, detail: &str| dewpoint_voice::VoiceStatus {
            state, detail: detail.into(), last_phrase: None, last_phrase_seq: 0, last_command: None,
            last_command_at: None, input_level: 0.0, engine: "Local Whisper".into(), partial_phrase: None,
            wake_enabled: true, wake_word: "puffco".into(), phrase_window_ms: 3000,
            wake_armed: false, wake_armed_remaining_ms: 0,
        };
        let mut rt = Runtime::new(state, render, (620., 1400.), Env::new(true, 1.));
        rt.update(|s, _| {
            s.service_ui.status.as_mut().unwrap().voice_status = Some(fake_status(VoiceState::Listening, "Listening"));
        });
        rt.frame(0.);
        assert!(text(&rt, "service-voice-next-step").unwrap().contains("Say the wake phrase"));
        let examples = text(&rt, "service-voice-examples").unwrap();
        assert!(examples.contains("\"Puffco start\"") && examples.contains("\"Puffco mute\""), "{examples}");
        assert!(text(&rt, "service-voice-caption").unwrap().contains("Device requests always need the wake"));

        rt.update(|s, tx| {
            s.live_launch = false;
            s.service_ui.voice_route_note = Some("Opened History.".into());
            let voice = s.service_ui.status.as_mut().unwrap().voice_status.as_mut().unwrap();
            voice.last_phrase = Some("Puffco show me the garden".into());
            voice.last_phrase_seq = 1;
            s.poll_service_runtime(tx);
            assert!(s.service_ui.voice_route_note.as_deref().is_some_and(|note| note.contains("show numbers")));
            s.service_ui.voice_route_note = Some("Newer result".into());
            s.poll_service_runtime(tx);
            assert_eq!(s.service_ui.voice_route_note.as_deref(), Some("Newer result"));
            let voice = s.service_ui.status.as_mut().unwrap().voice_status.as_mut().unwrap();
            voice.last_phrase = Some("open profiles".into());
            voice.last_phrase_seq += 1;
            s.poll_service_runtime(tx);
            assert!(s.service_ui.voice_route_note.as_deref().is_some_and(|note| note.contains("puffco")));

            // Older same-generation status does not clear a newer result.
            s.service_ui.voice_route_note = Some("Latest result".into());
            let voice = s.service_ui.status.as_mut().unwrap().voice_status.as_mut().unwrap();
            voice.last_phrase = Some("Puffco show me the garden".into());
            voice.last_phrase_seq = 1;
            s.poll_service_runtime(tx);
            assert_eq!(s.service_ui.voice_route_note.as_deref(), Some("Latest result"));

            // Text observed only while muted cannot be interpreted on unmute.
            let voice = s.service_ui.status.as_mut().unwrap().voice_status.as_mut().unwrap();
            voice.state = VoiceState::Muted;
            voice.last_phrase_seq = 3;
            s.poll_service_runtime(tx);
            assert!(s.service_ui.voice_route_note.is_none());
            let voice = s.service_ui.status.as_mut().unwrap().voice_status.as_mut().unwrap();
            voice.state = VoiceState::Listening;
            s.poll_service_runtime(tx);
            assert!(s.service_ui.voice_route_note.is_none());
            let voice = s.service_ui.status.as_mut().unwrap().voice_status.as_mut().unwrap();
            voice.last_phrase_seq = 4;
            s.poll_service_runtime(tx);
            assert!(s.service_ui.voice_route_note.as_deref().is_some_and(|note| note.contains("show numbers")));
            s.live_launch = true;
        });

        rt.update(|s, _| {
            s.service_ui.status.as_mut().unwrap().voice_status = Some(fake_status(VoiceState::Muted, "Muted"));
        });
        rt.frame(0.1);
        rt.frame(0.2);
        assert!(text(&rt, "service-voice-next-step").unwrap().contains("Select Unmute"));
        assert!(text(&rt, "service-voice-caption").unwrap().contains("Microphone is muted"));
        let stale: Vec<_> = rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("service-voice-examples")).map(|e| (e.text, e.visible, e.rect)).collect();
        assert!(stale.is_empty(), "{stale:?}");

        rt.update(|s, _| {
            s.service_ui.status.as_mut().unwrap().voice_status = Some(fake_status(VoiceState::PermissionDenied, "Denied"));
        });
        rt.frame(0.);
        assert!(text(&rt, "service-voice-next-step").unwrap().contains("Windows blocked microphone access"));
        assert!(text(&rt, "service-voice-caption").unwrap().contains("Capture is not ready"));

        rt.update(|s, _| {
            s.service_ui.status.as_mut().unwrap().voice_status = Some(fake_status(VoiceState::Listening, "Listening"));
        });
        rt.click("service-voice-wake-custom");
        rt.frame(0.);
        assert!(text(&rt, "service-voice-wake-help").unwrap().contains("Type 1–4 English words"));
        rt.click("service-voice-wake-input");
        rt.ime(rune::Ime::Commit("a".into()));
        rt.frame(0.);
        let help = text(&rt, "service-voice-wake-help").unwrap();
        assert!(help.contains("cannot be saved"), "{help}");
        rt.ime(rune::Ime::Commit("hello".into()));
        rt.frame(0.);
        assert_eq!(rt.state.service_ui.wake_editor.as_ref().unwrap().edit.text, "ahello");
        assert!(text(&rt, "service-voice-wake-help").unwrap().contains("Ready to save"));
        rt.update(|s, _| {
            let host = s.service_ui.status.as_mut().unwrap();
            host.voice_prefs.wake_enabled = false;
            let mut status = fake_status(VoiceState::Listening, "Listening");
            status.wake_enabled = false;
            host.voice_status = Some(status);
        });
        rt.frame(0.3);
        assert!(text(&rt, "service-voice-next-step").unwrap().contains("no wake phrase is needed"));
        assert!(text(&rt, "service-voice-caption").unwrap().contains("No wake phrase needed"));
        let optional_examples = text(&rt, "service-voice-examples").unwrap();
        assert!(optional_examples.contains("\"start a dab\"") && !optional_examples.contains("Puffco"), "{optional_examples}");
        assert!(text(&rt, "service-voice-wake-optional").is_some() || rt.find("service-voice-wake-optional").is_some());
        drop(rt);
        assert_eq!(owner.shutdown(Duration::from_secs(2)).unwrap().services, ServiceShutdown::Verified);
    }
}
