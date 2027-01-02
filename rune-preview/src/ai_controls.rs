//! Explicit optional local-AI component management. Installing the pinned files
//! does not start microphone/screen capture. Native inference is explicitly
//! requested for text only; proposals do not dispatch physical actions.
use crate::{DIM, MUTED, State, TEXT, ca, label};
use dewpoint_ai::{InstallError, InstallProgress, InstallState, Status};
use dewpoint_ai::store::{Feature, SpeechAcceleration};
use dewpoint_ai::catalog::{SpeechModel, VisionModel, VisionBackend};
use rune::{El, TextEdit, TextStyle, Tx, col, el, row};
use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JobKind {
    InstallFeature(Feature),
    VoiceAutoSetup { ticket: u64, model: SpeechModel },
    InstallSpeechModel(SpeechModel),
    SelectSpeechModel(SpeechModel),
    SelectSpeechAcceleration(SpeechAcceleration),
    InstallVisionModel(VisionModel),
    SelectVisionModel(VisionModel),
    InstallVisionBackend(VisionBackend),
    SelectVisionBackend(VisionBackend),
    SetFeature(Feature, bool),
    Uninstall,
    Refresh,
    DisablePreference,
    Ask,
    Transcribe,
    RecordSpeech,
}
impl JobKind {
    fn pending_label(self) -> &'static str {
        match self {
            Self::Uninstall => "Removing installed local AI components…",
            Self::Refresh => "Checking local components…",
            Self::DisablePreference => "Clearing the stored AI preference…",
            Self::Ask => "Running local assistant (no microphone or live screen capture).",
            Self::Transcribe => "Transcribing selected WAV locally (no microphone or command execution).",
            Self::RecordSpeech => "Recording selected microphone for up to 8 seconds, then transcribing locally. Cancel discards it.",
            Self::VoiceAutoSetup { .. } => "Preparing the local Whisper speech provider.",
            Self::InstallFeature(Feature::Speech) => "Preparing AI speech components.",
            Self::InstallFeature(Feature::Vision) => "Preparing AI vision components.",
            Self::InstallSpeechModel(_) => "Preparing selected speech quality tier.",
            Self::SelectSpeechModel(_) => "Saving selected speech model.",
            Self::SelectSpeechAcceleration(_) => "Saving speech hardware preference.",
            Self::InstallVisionModel(_) => "Preparing selected vision model and matching projector.",
            Self::SelectVisionModel(_) => "Saving selected vision model.",
            Self::InstallVisionBackend(_) => "Installing or verifying selected vision runtime.",
            Self::SelectVisionBackend(_) => "Saving selected vision runtime.",
            Self::SetFeature(_, _) => "Saving AI feature preference.",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Notice {
    text: String,
    failed: bool,
}
impl Notice {
    fn success(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: false,
        }
    }
    fn failure(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            failed: true,
        }
    }
}
struct Completion {
    notice: Notice,
    status: Status,
    reply: Option<AssistantReply>,
    transcript: Option<String>,
}
/// One-shot UI event only. No recognized text is interpreted as a command.
#[derive(Clone,Debug,PartialEq,Eq)]
pub(crate) enum HudCaptionEvent { Clear, Reply(String), Transcript(String) }
#[derive(Clone, Debug, PartialEq, Eq)]
struct AssistantReply {
    text: String,
    proposal: Option<HudSuggestion>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HudSuggestion {
    Move(i32, i32),
    Anchor(dewpoint_ai::HudAnchor),
    Reset,
}
impl HudSuggestion {
    fn from_action(action: &dewpoint_ai::AiAction) -> Option<Self> {
        use dewpoint_ai::AiAction;
        match action {
            AiAction::HudMove { dx, dy } => Some(Self::Move(
                (*dx).clamp(-2000, 2000),
                (*dy).clamp(-2000, 2000),
            )),
            AiAction::HudAnchor { anchor } => Some(Self::Anchor(*anchor)),
            AiAction::HudReset => Some(Self::Reset),
            AiAction::StartDab { .. } | AiAction::StopDab | AiAction::Boost => None,
        }
    }
    fn description(self) -> String {
        match self {
            Self::Move(dx, dy) => format!("Move HUD ({dx:+}, {dy:+}) pixels"),
            Self::Anchor(anchor) => format!("Place HUD at {}", anchor.as_str().replace('_', " ")),
            Self::Reset => "Reset HUD position".into(),
        }
    }
    fn apply(self, state: &mut State, tx: &mut Tx) -> String {
        use crate::hud_native::HudPlacementAnchor as NativeAnchor;
        use dewpoint_ai::HudAnchor as AiAnchor;
        match self {
            Self::Move(dx, dy) => state.nudge_hud_pixels(dx, dy),
            Self::Reset => state.reset_hud_position(tx),
            Self::Anchor(anchor) => state.move_hud_to_anchor(
                match anchor {
                    AiAnchor::TopLeft => NativeAnchor::TopLeft,
                    AiAnchor::TopRight => NativeAnchor::TopRight,
                    AiAnchor::BottomLeft => NativeAnchor::BottomLeft,
                    AiAnchor::BottomRight => NativeAnchor::BottomRight,
                    AiAnchor::Center => NativeAnchor::Center,
                },
                tx,
            ),
        }
    }
}
/// Only a recognized UI-only action may be proposed from a completed explicit
/// microphone recording. No vision inference, physical commands, or service
/// dispatch is involved. The caller must ask the owner to click Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpeechUiIntent {
    Move(dewpoint_voice::HudPosition), Nudge(i32, i32), Reset, OpenHud, CloseHud, Page(usize),
}
impl SpeechUiIntent {
    fn parse(text: &str, prefs: &dewpoint_voice::VoicePrefs) -> Option<Self> {
        use dewpoint_voice::VoiceCommand as V;
        let command = dewpoint_voice::recording_ui_request(text, prefs)?;
        Some(match command {
            V::MoveHud(pos) => Self::Move(pos),
            V::NudgeHud { dx, dy } if (dx == 0) != (dy == 0)
                && (-2000..=2000).contains(&dx) && (-2000..=2000).contains(&dy) => Self::Nudge(dx,dy),
            V::ResetHudPosition => Self::Reset,
            V::OpenHud => Self::OpenHud,
            V::CloseHud => Self::CloseHud,
            V::OpenTab(name) => Self::Page(match name.as_str() {
                "dashboard" => 0, "curves" => 1, "profiles" => 2, "lantern" => 3,
                "sessions" => 4, "achievements" => 5, "settings" => 6, "appearance" => 7,
                _ => return None,
            }),
            V::ShowScores => Self::Page(4),
            _ => return None,
        })
    }
    fn description(self) -> String {
        match self {
            Self::Move(pos) => format!("Place HUD at {pos}"),
            Self::Nudge(dx,dy) => format!("Move HUD ({dx:+}, {dy:+}) pixels"),
            Self::Reset => "Reset HUD position".into(),
            Self::OpenHud => "Open HUD".into(), Self::CloseHud => "Close HUD".into(),
            Self::Page(page) => format!("Open {}", ["Control Deck","Heat Curve Studio","Profiles","Mood Lights","Session History","Achievements","Settings","Appearance"][page]),
        }
    }
    fn apply(self, state: &mut State, tx: &mut Tx) -> String {
        match self {
            Self::Move(pos) => state.move_hud_to_anchor(crate::hud_native::HudPlacementAnchor::from_voice(pos),tx),
            Self::Nudge(dx,dy) => state.nudge_hud_pixels(dx,dy),
            Self::Reset => state.reset_hud_position(tx),
            Self::OpenHud => { if !state.hud_lifecycle.wants_open() { state.toggle_hud(tx); } "HUD requested open".into() },
            Self::CloseHud => { if state.hud_lifecycle.wants_open() { state.toggle_hud(tx); } "HUD requested closed".into() },
            Self::Page(page) => { state.page(page); self.description() },
        }
    }
}
fn speech_review_prefs(state: &State) -> dewpoint_voice::VoicePrefs {
    let carta = state.bridge.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta;
    state.service_ui.status.as_ref().map(|s| s.voice_prefs.clone()).unwrap_or_default().for_family(carta)
}
fn speech_review_admitted(state: &State) -> bool {
    state.live_launch && state.page == 6 && !state.bridge.is_closed()
}
#[derive(Default)]
struct JobUpdates {
    progress: Option<InstallProgress>,
    completion: Option<Completion>,
}
struct RunningJob {
    kind: JobKind,
    updates: Arc<Mutex<JobUpdates>>,
    cancel: Arc<AtomicBool>,
    // A completed worker only has its wake call remaining; don't join on UI thread.
    _worker: JoinHandle<()>,
}

// Only independent UI snapshots are protected. Worker panics are separately reported.
fn lock_updates(updates: &Mutex<JobUpdates>) -> MutexGuard<'_, JobUpdates> {
    updates.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub(crate) struct AiService {
    status: Status,
    running: Option<RunningJob>,
    progress: Option<InstallProgress>,
    notice: Option<Notice>,
    confirm_uninstall: bool,
    prompt: TextEdit,
    reply: Option<AssistantReply>,
    selected_image: Option<std::path::PathBuf>,
    hud_caption: Option<HudCaptionEvent>,
    speech_review: Option<String>,
    finish_recording: Option<Arc<AtomicBool>>,
    hud_caption_allowed: bool,
    waker: Option<rune::Waker>,
    voice_setup_seq: u64,
    voice_setup_result: Option<(u64, Result<SpeechModel,String>)>,
}
impl std::fmt::Debug for AiService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiService")
            .field("state", &self.status.state)
            .field("job", &self.running.as_ref().map(|job| job.kind))
            .field("progress", &self.progress)
            .field("notice", &self.notice)
            .finish()
    }
}
impl AiService {
    pub(crate) fn new(status: Status, waker: Option<rune::Waker>) -> Self {
        Self {
            status,
            running: None,
            progress: None,
            notice: None,
            confirm_uninstall: false,
            prompt: TextEdit::new(""),
            reply: None,
            selected_image: None,
            hud_caption:None,
            speech_review:None,
            finish_recording:None,
            hud_caption_allowed:false,
            waker,
            voice_setup_seq: 0,
            voice_setup_result: None,
        }
    }
    pub(crate) fn status(&self) -> Status {
        self.status.clone()
    }
    pub(crate) fn install_progress(&self) -> Option<InstallProgress> {
        self.progress.clone()
    }
    /// Only the explicit live-provider start consumes this selected tier.
    /// Nothing in status/install/enable automatically invokes a recognizer.
    pub(crate) fn local_whisper_model(&self) -> Option<SpeechModel> {
        (!self.busy() && !self.confirm_uninstall && self.status.feature_available(Feature::Speech))
            .then_some(self.status.speech_model)
    }
    /// Called only by an explicit, currently permitted Enable Hands-Free action.
    /// This worker prepares speech files/preferences, not microphone capture.
    pub(crate) fn request_voice_auto_setup(&mut self) -> Result<u64,String> {
        self.request_voice_auto_setup_with(setup_voice)
    }
    fn request_voice_auto_setup_with(
        &mut self,
        backend: impl FnOnce(&std::path::Path, SpeechModel, &Arc<Mutex<JobUpdates>>, &AtomicBool, &Option<rune::Waker>) -> Completion + Send + 'static,
    ) -> Result<u64,String> {
        if self.busy() || self.confirm_uninstall {
            return Err("Wait for the current local AI request to finish.".into());
        }
        let ticket = self.voice_setup_seq.checked_add(1).ok_or("Local voice request counter exhausted.")?;
        self.voice_setup_seq = ticket;
        self.voice_setup_result = None;
        let dir = self.status.dir.clone();
        let model = self.status.speech_model;
        self.spawn_job(JobKind::VoiceAutoSetup { ticket, model },
            move |updates,cancel,waker| backend(&dir,model,updates,cancel,waker));
        if self.running.is_none() {
            return Err(self.notice.as_ref().map(|n|n.text.clone()).unwrap_or_else(||"Could not start local Whisper setup.".into()));
        }
        Ok(ticket)
    }
    /// The caller owns the exact Enable request; no old ticket may trigger it.
    pub(crate) fn take_voice_auto_setup_result(&mut self, ticket:u64) -> Option<Result<SpeechModel,String>> {
        if self.voice_setup_result.as_ref().is_some_and(|(id,_)| *id == ticket) {
            self.voice_setup_result.take().map(|(_,result)|result.and_then(|model| {
                if self.confirm_uninstall || self.busy() || self.status.speech_model!=model || !self.status.feature_available(Feature::Speech) {
                    Err("Local Whisper readiness changed after setup; retry Enable Hands-Free.".into())
                } else { Ok(model) }
            }))
        } else { None }
    }
    pub(crate) fn cancel_voice_auto_setup(&mut self, ticket:u64) {
        if let Some(job)=&self.running {
            if matches!(job.kind,JobKind::VoiceAutoSetup { ticket:id,.. } if id == ticket) {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        if let Some((id,result))=&mut self.voice_setup_result {
            if *id==ticket { *result=Err("Local Whisper setup cancelled.".into()); }
        }
    }
    pub(crate) fn voice_auto_setup_progress(&self,ticket:u64)->Option<InstallProgress> {
        self.running.as_ref().and_then(|job| if matches!(job.kind,JobKind::VoiceAutoSetup { ticket:id,.. } if id==ticket) {
            self.install_progress()
        } else { None })
    }
    pub(crate) fn busy(&self) -> bool {
        self.running.is_some()
    }
    fn cancelling(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|job| job.cancel.load(Ordering::Relaxed))
    }
    pub(crate) fn cancel_install(&self) {
        if let Some(job) = &self.running {
            if matches!(job.kind, JobKind::InstallFeature(_) | JobKind::InstallSpeechModel(_) | JobKind::InstallVisionModel(_) | JobKind::InstallVisionBackend(_) | JobKind::VoiceAutoSetup { .. }) {
                // Independent cancellation flag, no other memory is published through it.
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
    pub(crate) fn request_uninstall(&mut self) {
        if self.busy() || self.status.state == InstallState::NotInstalled {
            return;
        }
        if !self.confirm_uninstall {
            self.confirm_uninstall = true;
            return;
        }
        self.start_job(JobKind::Uninstall);
    }
    fn cancel_uninstall(&mut self) {
        self.confirm_uninstall = false;
    }
    fn cancel_ask(&mut self) {
        let cancelled=self.running.as_ref().is_some_and(|job| {
            if matches!(job.kind,JobKind::Ask|JobKind::Transcribe|JobKind::RecordSpeech) {
                job.cancel.store(true,Ordering::Relaxed);true
            } else { false }
        });
        if cancelled { self.discard_hud_caption(); }
    }
    /// Called when explicit owner leaves Settings, cancels, or supersedes a
    /// request. A late worker success can update its result card, but cannot
    /// publish a stale caption to a different navigation context.
    pub(crate) fn discard_hud_caption(&mut self) {
        self.speech_review=None;
        if self.hud_caption_allowed || matches!(self.hud_caption.as_ref(),Some(HudCaptionEvent::Reply(_)|HudCaptionEvent::Transcript(_))) {
            self.hud_caption=Some(HudCaptionEvent::Clear);
        }
        self.hud_caption_allowed=false;
    }
    pub(crate) fn take_hud_caption(&mut self)->Option<HudCaptionEvent> { self.hud_caption.take() }

    fn speech_ready(&self) -> bool {
        self.status.feature_available(Feature::Speech)
    }
    pub(crate) fn capture_pending(&self) -> bool {
        self.running.as_ref().is_some_and(|job| job.kind == JobKind::RecordSpeech)
    }
    pub(crate) fn cancel_recording(&mut self) {
        let cancelled=self.running.as_ref().is_some_and(|job|{
            if job.kind==JobKind::RecordSpeech {job.cancel.store(true,Ordering::Relaxed);true} else {false}
        });
        if cancelled { self.discard_hud_caption(); }
    }
    fn request_transcribe(&mut self, path: std::path::PathBuf) {
        self.request_speech_with(JobKind::Transcribe, move |dir, cancel| {
            dewpoint_ai::speech::transcribe_wav_cancellable_in(dir, &path, &|| cancel.load(Ordering::Relaxed))
        });
    }
    fn request_recording(&mut self, endpoint: String) {
        self.request_recording_checked_with(
            move |dir, finish, cancel| {
                let pcm = dewpoint_voice::capture_owner::record_owned_pcm_until(
                    &endpoint, std::time::Duration::from_secs(8),
                    &|| finish.load(Ordering::Relaxed), &|| cancel.load(Ordering::Relaxed),
                )?;
                dewpoint_ai::speech::transcribe_pcm_cancellable_in(
                    dir, &pcm.samples, pcm.sample_rate, &|| cancel.load(Ordering::Relaxed),
                )
            }, dewpoint_ai::status_in,
        );
    }
    fn request_recording_checked_with(
        &mut self,
        backend: impl FnOnce(&std::path::Path, &AtomicBool, &AtomicBool) -> Result<String, String> + Send + 'static,
        check_status: impl FnOnce(&std::path::Path) -> Status + Send + 'static,
    ) {
        if self.busy() || self.confirm_uninstall || !self.speech_ready() { return; }
        let finish = Arc::new(AtomicBool::new(false));
        let worker_finish = finish.clone();
        self.request_speech_checked_with(JobKind::RecordSpeech,
            move |dir, cancel| backend(dir, &worker_finish, cancel), check_status);
        if self.capture_pending() { self.finish_recording = Some(finish); }
    }
    fn finish_recording_now(&mut self) {
        if self.capture_pending() && !self.cancelling() {
            if let Some(finish) = &self.finish_recording { finish.store(true, Ordering::Relaxed); }
        }
    }
    fn finishing_recording(&self) -> bool {
        self.finish_recording.as_ref().is_some_and(|finish| finish.load(Ordering::Relaxed))
    }
    fn request_speech_with(
        &mut self, kind: JobKind,
        backend: impl FnOnce(&std::path::Path, &AtomicBool) -> Result<String, String> + Send + 'static,
    ) {
        self.request_speech_checked_with(kind, backend, dewpoint_ai::status_in);
    }
    fn request_speech_checked_with(
        &mut self, kind: JobKind,
        backend: impl FnOnce(&std::path::Path, &AtomicBool) -> Result<String, String> + Send + 'static,
        check_status: impl FnOnce(&std::path::Path) -> Status + Send + 'static,
    ) {
        if self.busy() || self.confirm_uninstall || !self.speech_ready() || !matches!(kind, JobKind::Transcribe | JobKind::RecordSpeech) { return; }
        let dir = self.status.dir.clone();
        self.spawn_job(kind, move |_, cancel, _| {
            let status = check_status(&dir);
            let mut transcript=None;
            let notice = if cancel.load(Ordering::Relaxed) {
                Notice::success("Local speech request cancelled.")
            } else if !status.feature_available(Feature::Speech) {
                Notice::failure("Enable local speech and install its verified components first.")
            } else {
                let result = backend(&dir, cancel);
                match result {
                    _ if cancel.load(Ordering::Relaxed) => Notice::success("Local speech request cancelled."),
                    Ok(text) if text.trim().is_empty() => Notice::success("No speech was transcribed. No command executed."),
                    Ok(text) => {
                        let text=text.chars().take(8000).collect::<String>();
                        let notice=Notice::success(format!("Unverified transcript (not a command): {text}"));
                        transcript=Some(text);
                        notice
                    },
                    Err(err) => Notice::failure(format!("Local transcription failed: {err}")),
                }
            };
            Completion { notice, status, reply: None, transcript }
        });
    }
    fn request_ask(&mut self) {
        let image = self.selected_image.clone();
        self.request_ask_with(
            move |dir, prompt, cancel| {
                if let Some(image) = image.as_deref() {
                    return dewpoint_ai::vision::interpret_selected_image_cancellable_in(dir, prompt, image, &|| cancel.load(Ordering::Relaxed));
                }
                dewpoint_ai::vision::interpret_cancellable_in(
                    dir,
                    prompt,
                    None,
                    &dewpoint_ai::AiContext { hint: Some("Text-only request. Image is blank; no live scene, device or sensor data is available.".into()), ..Default::default() },
                    &|| cancel.load(Ordering::Relaxed),
                )
            },
            dewpoint_ai::status_in,
        );
    }
    // Matches the selected-image interpreter's bounded question input.
    // Never silently cut a recording into a different question.
    fn transcript_image_eligible(&self) -> bool {
        !self.busy() && !self.confirm_uninstall && self.speech_ready()
            && self.status.feature_available(Feature::Vision)
            && self.selected_image.is_some()
            && self.speech_review.as_ref().is_some_and(|text| dewpoint_ai::vision::validate_prompt(text).is_ok())
    }
    fn request_transcript_image(&mut self) {
        self.request_transcript_image_with(
            |dir, prompt, image, cancel| dewpoint_ai::vision::interpret_selected_image_cancellable_in(
                dir, prompt, image, &|| cancel.load(Ordering::Relaxed),
            ),
            dewpoint_ai::status_in,
        );
    }
    fn request_transcript_image_with(
        &mut self,
        backend: impl FnOnce(&std::path::Path, &str, &std::path::Path, &AtomicBool)
            -> Result<dewpoint_ai::AiResult, String> + Send + 'static,
        check_status: impl FnOnce(&std::path::Path) -> Status + Send + 'static,
    ) {
        if !self.transcript_image_eligible() { return; }
        let (Some(prompt), Some(image)) = (self.speech_review.clone(), self.selected_image.clone()) else { return; };
        self.request_ask_prompt_with(prompt, move |dir, prompt, cancel| backend(dir, prompt, &image, cancel), check_status);
    }
    fn choose_image_for_request(&mut self, path: std::path::PathBuf) {
        // Explicit file selection may follow a successful PTT recording.
        // Preserve only that pending review, not any prior assistant reply.
        let review = self.speech_review.take();
        self.selected_image = Some(path);
        self.reply = None;
        self.discard_hud_caption();
        if self.speech_ready() && self.status.feature_available(Feature::Vision) {
            self.speech_review = review;
        }
    }
    fn request_install_feature(&mut self, feature: Feature) {
        if !self.status.feature_ready(feature) { self.start_job(JobKind::InstallFeature(feature)); }
    }
    fn request_install_speech_model(&mut self, model: SpeechModel) {
        if !self.status.speech_model_ready(model) { self.start_job(JobKind::InstallSpeechModel(model)); }
    }
    fn request_speech_acceleration(&mut self, preference: SpeechAcceleration) {
        if self.status.speech_acceleration != preference {
            self.start_job(JobKind::SelectSpeechAcceleration(preference));
        }
    }
    fn request_select_speech_model(&mut self, model: SpeechModel) {
        if model != self.status.speech_model && self.status.speech_model_ready(model) { self.start_job(JobKind::SelectSpeechModel(model)); }
    }
    fn request_install_vision_model(&mut self, model: VisionModel) {
        if !self.status.vision_model_ready(model) { self.start_job(JobKind::InstallVisionModel(model)); }
    }
    fn request_select_vision_model(&mut self, model: VisionModel) {
        if model != self.status.vision_model && self.status.vision_model_ready(model) { self.start_job(JobKind::SelectVisionModel(model)); }
    }
    fn request_install_vision_backend(&mut self, backend: VisionBackend) {
        if !self.status.vision_backend_ready(backend) || backend == VisionBackend::Vulkan { self.start_job(JobKind::InstallVisionBackend(backend)); }
    }
    fn request_select_vision_backend(&mut self, backend: VisionBackend) {
        if backend != self.status.vision_backend && self.status.vision_backend_ready(backend) { self.start_job(JobKind::SelectVisionBackend(backend)); }
    }
    fn request_feature_enabled(&mut self, feature: Feature) {
        let enabled = !self.status.feature_enabled(feature);
        self.start_job(JobKind::SetFeature(feature, enabled));
    }
    fn request_ask_with(
        &mut self,
        backend: impl FnOnce(
            &std::path::Path,
            &str,
            &AtomicBool,
        ) -> Result<dewpoint_ai::AiResult, String>
        + Send
        + 'static,
        check_status: impl FnOnce(&std::path::Path) -> Status + Send + 'static,
    ) {
        self.request_ask_prompt_with(self.prompt.text.clone(), backend, check_status);
    }
    fn request_ask_prompt_with(
        &mut self,
        prompt: String,
        backend: impl FnOnce(&std::path::Path, &str, &AtomicBool)
            -> Result<dewpoint_ai::AiResult, String> + Send + 'static,
        check_status: impl FnOnce(&std::path::Path) -> Status + Send + 'static,
    ) {
        if self.busy() || !self.status.feature_available(Feature::Vision) || self.confirm_uninstall {
            return;
        }
        let prompt = match dewpoint_ai::vision::validate_prompt(&prompt) {
            Ok(text) => text.to_owned(),
            Err(error) => {
                self.notice = Some(Notice::failure(error));
                return;
            }
        };
        let dir = self.status.dir.clone();
        let image_only = self.selected_image.is_some();
        self.selected_image = None;
        self.spawn_job(JobKind::Ask, move |_, cancel, _| {
            let status = check_status(&dir);
            if !status.feature_available(Feature::Vision) {
                return Completion {
                    notice: Notice::failure("Enable installed speech and vision components first."),
                    status,
                    reply: None,
                    transcript:None,
                };
            }
            if cancel.load(Ordering::Relaxed) {
                return Completion {
                    notice: Notice::success("Local assistant request cancelled."),
                    status,
                    reply: None,
                    transcript:None,
                };
            }
            match backend(&dir, &prompt, cancel) {
                Ok(answer) if !cancel.load(Ordering::Relaxed) => {
                    // Text only: relative screen requests cannot be grounded without an image.
                    // Even allowed HUD suggestions never apply without a separate owner click.
                    let deterministic = dewpoint_ai::commands::parse(&prompt);
                    let proposal = if image_only || deterministic.sight_placement {
                        None
                    } else {
                        dewpoint_ai::effective_actions(&prompt, &answer.actions)
                            .iter()
                            .find_map(HudSuggestion::from_action)
                    };
                    Completion {
                        notice: Notice::success(
                            "Local assistant finished. No actions were applied.",
                        ),
                        status,
                        reply: Some(AssistantReply {
                            text: answer
                                .reply
                                .chars()
                                .take(dewpoint_ai::vision::MAX_REPLY_CHARS)
                                .collect(),
                            proposal,
                        }),
                        transcript:None,
                    }
                }
                _ if cancel.load(Ordering::Relaxed) => Completion {
                    notice: Notice::success("Local assistant request cancelled."),
                    status,
                    reply: None,
                    transcript:None,
                },
                Err(err) => Completion {
                    notice: Notice::failure(format!("Local assistant failed: {err}")),
                    status,
                    reply: None,
                    transcript:None,
                },
                Ok(_) => Completion {
                    notice: Notice::success("Local assistant request cancelled."),
                    status,
                    reply: None,
                    transcript:None,
                },
            }
        });
    }
    fn request_refresh(&mut self) {
        self.start_job(JobKind::Refresh);
    }
    pub(crate) fn toggle_enabled(&mut self) {
        // The flag alone isn't proof of an inference runtime. Only clearing a
        // previously saved flag is supported until native inference is wired.
        if self.status.enabled {
            self.start_job(JobKind::DisablePreference);
        }
    }
    fn start_job(&mut self, kind: JobKind) {
        let dir = self.status.dir.clone();
        self.spawn_job(kind, move |updates, cancel, waker| {
            let notice = match kind {
                JobKind::VoiceAutoSetup { .. } => Notice::failure("Voice setup requires an explicit Enable Hands-Free request."),
                JobKind::InstallFeature(feature) => install(&dir, Some(feature), None, None, None, updates, cancel, waker),
                JobKind::InstallSpeechModel(model) => install(&dir, Some(Feature::Speech), Some(model), None, None, updates, cancel, waker),
                JobKind::SelectSpeechAcceleration(preference) => match dewpoint_ai::store::set_speech_acceleration_in(&dir, preference) {
                    Ok(_) => Notice::success(format!("{} saved. The backend is checked on the next explicit Enable Hands-Free request; no microphone was opened.", preference.label())),
                    Err(err) => Notice::failure(err),
                },
                JobKind::SelectSpeechModel(model) => match dewpoint_ai::store::set_speech_model_in(&dir, model) {
                    Ok(_) => Notice::success(format!("{} selected for future explicit speech requests.", model.label())),
                    Err(err) => Notice::failure(err),
                },
                JobKind::InstallVisionModel(model) => install(&dir, Some(Feature::Vision), None, Some(model), None, updates, cancel, waker),
                JobKind::SelectVisionModel(model) => match dewpoint_ai::store::set_vision_model_in(&dir, model) {
                    Ok(_) => Notice::success(format!("{} selected for future explicit vision requests.", model.label())),
                    Err(err) => Notice::failure(err),
                },
                JobKind::InstallVisionBackend(backend) => install(&dir, Some(Feature::Vision), None, None, Some(backend), updates, cancel, waker),
                JobKind::SelectVisionBackend(backend) => match dewpoint_ai::store::set_vision_backend_in(&dir, backend) {
                    Ok(_) => Notice::success(format!("{} selected. Adapter/offload will be checked on an explicit vision request.", backend.label())),
                    Err(err) => Notice::failure(err),
                },
                JobKind::SetFeature(feature, enabled) => match dewpoint_ai::store::set_feature_enabled_in(&dir, feature, enabled) {
                    Ok(_) => Notice::success(format!("{} preference {}. No microphone or image capture started.", feature.label(), if enabled { "enabled" } else { "disabled" })),
                    Err(err) => Notice::failure(err),
                },
                JobKind::Uninstall => match dewpoint_ai::uninstall_in(&dir) {
                    Ok(()) => Notice::success("Installed local AI components removed."),
                    Err(err) => Notice::failure(format!("Uninstall failed: {err}")),
                },
                JobKind::Refresh => Notice::success("Local component status refreshed."),
                JobKind::DisablePreference => match dewpoint_ai::store::set_enabled_in(&dir, false)
                {
                    Ok(_) => Notice::success("Stored AI preference cleared."),
                    Err(err) => Notice::failure(format!("Unable to clear AI preference: {err}")),
                },
                JobKind::Ask => Notice::failure("Assistant requires an explicit prompt."),
                JobKind::Transcribe | JobKind::RecordSpeech => Notice::failure("Speech requires an explicit file or recording request."),
            };
            Completion {
                notice,
                status: dewpoint_ai::status_in(&dir),
                reply: None,
                transcript:None,
            }
        });
    }
    fn spawn_job(
        &mut self,
        kind: JobKind,
        task: impl FnOnce(&Arc<Mutex<JobUpdates>>, &AtomicBool, &Option<rune::Waker>) -> Completion
        + Send
        + 'static,
    ) {
        // Progress is absent before the first network callback; admission must
        // instead use the active job state, including early errors or cancellation.
        if self.busy() {
            return;
        }
        // Other AI jobs cannot allow an older unconsumed setup success to start capture.
        if let Some((_,result))=&mut self.voice_setup_result { *result=Err("Local Whisper setup was superseded by another AI request.".into()); }
        self.confirm_uninstall = false;
        self.progress = None;
        self.notice = None;
        self.reply = None;
        self.discard_hud_caption();
        self.hud_caption_allowed=matches!(kind,JobKind::Ask|JobKind::Transcribe|JobKind::RecordSpeech);
        if self.hud_caption_allowed { self.hud_caption=Some(HudCaptionEvent::Clear); }
        if kind != JobKind::Ask && !(kind == JobKind::RecordSpeech && self.status.feature_available(Feature::Vision)) {
            self.selected_image = None;
        }
        let updates = Arc::new(Mutex::new(JobUpdates::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_updates = Arc::clone(&updates);
        let worker_cancel = Arc::clone(&cancel);
        let waker = self.waker.clone();
        let last_status = self.status.clone();
        match std::thread::Builder::new().name("dewpoint-local-ai-store".into()).spawn(move || {
            // Always publish completion before waking, even for unexpected panics.
            let completion = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                task(&worker_updates, &worker_cancel, &waker)
            })).unwrap_or_else(|_| Completion {
                notice: Notice::failure("Local component worker stopped unexpectedly; refresh status before retrying."),
                status: last_status,
                reply: None,
                transcript:None,
            });
            lock_updates(&worker_updates).completion = Some(completion);
            if let Some(wake) = waker { wake(); }
        }) {
            Ok(worker) => self.running = Some(RunningJob { kind, updates, cancel, _worker: worker }),
            Err(err) => {
                self.discard_hud_caption();
                self.notice=Some(Notice::failure(format!("Cannot start local component worker: {err}")));
            }
        }
    }
    pub(crate) fn poll(&mut self) -> bool {
        let Some(job) = &self.running else {
            return false;
        };
        let (progress, completion) = {
            let mut updates = lock_updates(&job.updates);
            (updates.progress.clone(), updates.completion.take())
        };
        if let Some(mut completion) = completion {
            let kind=job.kind;
            let cancelled=job.cancel.load(Ordering::Relaxed);
            if let JobKind::VoiceAutoSetup { ticket, model }=kind {
                let result=if cancelled {
                    completion.notice=Notice::success("Local Whisper setup cancelled. Verified files already placed are kept; microphone was not started.");
                    Err("Local Whisper setup cancelled.".into())
                } else if completion.notice.failed {
                    Err(completion.notice.text.clone())
                } else if completion.status.speech_model!=model || !completion.status.feature_available(Feature::Speech) {
                    completion.notice=Notice::failure("Selected Whisper model is not ready and enabled.");
                    Err(completion.notice.text.clone())
                } else { Ok(model) };
                self.voice_setup_result=Some((ticket,result));
            }
            if kind==JobKind::Ask && cancelled {
                completion.reply=None;
                completion.notice=Notice::success("Local assistant request cancelled.");
            }
            if matches!(kind,JobKind::Transcribe|JobKind::RecordSpeech) && cancelled {
                completion.reply=None;
                completion.transcript=None;
                completion.notice=Notice::success("Local speech request cancelled.");
            }
            if cancelled {
                self.discard_hud_caption();
                if kind == JobKind::RecordSpeech { self.selected_image = None; }
            }
            if self.hud_caption_allowed && !completion.notice.failed {
                if kind == JobKind::RecordSpeech {
                    self.speech_review=completion.transcript.as_ref().filter(|t| !t.trim().is_empty()).cloned();
                }
                let event=match kind {
                    JobKind::Ask=>completion.reply.as_ref().filter(|r|!r.text.trim().is_empty())
                        .map(|r|HudCaptionEvent::Reply(r.text.clone())),
                    JobKind::Transcribe|JobKind::RecordSpeech=>completion.transcript.take()
                        .filter(|t|!t.trim().is_empty()).map(HudCaptionEvent::Transcript),
                    _=>None,
                };
                if let Some(event)=event { self.hud_caption=Some(event); }
            }
            // Worker has completed disk activity; only wake may remain.
            self.running = None;
            self.finish_recording = None;
            self.progress = None;
            self.status = completion.status;
            self.notice = Some(completion.notice);
            self.reply = completion.reply;
            return true;
        }
        let changed = self.progress != progress;
        if changed {
            self.progress = progress;
        }
        changed
    }
}
impl Drop for AiService {
    fn drop(&mut self) {
        // Cooperatively cancel an installation on shutdown: don't wait for network.
        self.cancel_install();
        self.cancel_ask();
    }
}

/// Only the selected speech tier and runtime are prepared. Existing Vision
/// preference/model and all other AI settings remain intact.
fn setup_voice(
    dir:&std::path::Path, model:SpeechModel,
    updates:&Arc<Mutex<JobUpdates>>, cancel:&AtomicBool, waker:&Option<rune::Waker>,
)->Completion {
    let cancelled=|| cancel.load(Ordering::Relaxed);
    let result=(|| -> Result<(),String> {
        if cancelled() { return Err("Local Whisper setup cancelled.".into()); }
        let current=dewpoint_ai::status_in(dir);
        if current.speech_model!=model { return Err("Selected speech tier changed; retry Enable Hands-Free.".into()); }
        if !current.feature_ready(Feature::Speech) {
            let mut progress=|p:&InstallProgress| {
                lock_updates(updates).progress=Some(p.clone());
                if let Some(wake)=waker { wake(); }
            };
            dewpoint_ai::store::install_speech_model_in(dir,model,&mut progress,&cancelled)
                .map_err(|e|format!("Cannot prepare selected Whisper speech model: {e}"))?;
        }
        if cancelled() { return Err("Local Whisper setup cancelled.".into()); }
        // Start checks exact installed content and retains file guards. Do not
        // hash every model twice for the same explicit Enable request.
        let current=dewpoint_ai::status_in(dir);
        if current.speech_model!=model || !current.feature_ready(Feature::Speech) {
            return Err("Selected Whisper tier changed or is incomplete; retry Enable Hands-Free.".into());
        }
        if !current.feature_available(Feature::Speech) {
            dewpoint_ai::store::set_feature_enabled_in(dir,Feature::Speech,true)?;
        }
        if cancelled() { return Err("Local Whisper setup cancelled.".into()); }
        Ok(())
    })();
    let status=dewpoint_ai::status_in(dir);
    let notice=match result {
        Ok(()) if status.speech_model==model && status.feature_available(Feature::Speech) =>
            Notice::success(format!("{} ready. Speech provider prepared; verifies installed content before microphone start.",model.label())),
        Ok(())=>Notice::failure("Selected Whisper model was not enabled and ready after setup."),
        Err(err)=>Notice::failure(err),
    };
    Completion { notice,status,reply:None,transcript:None }
}
fn install(
    dir: &std::path::Path,
    feature: Option<Feature>,
    model: Option<SpeechModel>,
    vision: Option<VisionModel>,
    backend: Option<VisionBackend>,
    updates: &Mutex<JobUpdates>,
    cancel: &AtomicBool,
    waker: &Option<rune::Waker>,
) -> Notice {
    let mut progress = |p: &InstallProgress| {
        lock_updates(updates).progress = Some(p.clone());
        if let Some(wake) = waker {
            wake();
        }
    };
    let cancelled = || cancel.load(Ordering::Relaxed);
    let result = if let Some(model) = model { dewpoint_ai::store::install_speech_model_in(dir, model, &mut progress, &cancelled) } else if let Some(model) = vision { dewpoint_ai::store::install_vision_model_in(dir, model, &mut progress, &cancelled) } else if let Some(backend) = backend { dewpoint_ai::store::install_vision_backend_in(dir, backend, &mut progress, &cancelled) } else if let Some(feature) = feature { dewpoint_ai::store::install_feature_in(dir, feature, &mut progress, &cancelled) } else { dewpoint_ai::install_in(dir, &mut progress, &cancelled) };
    match result {
        Ok(report) => Notice::success(format!(
            "{} component(s) installed; {} already present.",
            report.installed.len(),
            report.skipped.len()
        )),
        Err(InstallError::Cancelled) => {
            Notice::success("Installation cancelled; verified components already placed are kept.")
        }
        Err(err) => Notice::failure(format!("Install failed: {err}")),
    }
}

fn copy(value: impl Into<String>, size: f32, weight: f32, color: u32) -> El {
    label(value, size, weight, color).wrap_anywhere().min_w(0.)
}
fn button(p: crate::palette::Palette, key: &'static str, title: &'static str, enabled: bool) -> El {
    let primary = matches!(key, "ai-install-speech" | "ai-toggle-speech" | "ai-record-voice" | "ai-record-finish");
    crate::settings_nav::control_surface(
        el().key(key).role("button").label(title).focusable(enabled)
            .disabled(!enabled).aria_disabled(!enabled).px(11.).h(32.).center()
            .child(label(title, 12., 550., if enabled { TEXT } else { DIM })),
        p, primary, enabled,
    )
}
fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024. * 1024.))
}

/// Admission is intentionally false for preview, simulator, muted recognizers,
/// unknown releases, pending control, and Auto microphone (review recording requires an exact manual choice).
pub(crate) fn push_to_talk(s:&mut State,held:bool,enabled:bool){
    if !held {
        if s.experience.ptt {
            if let Some(ai)=&mut s.ai {
                if enabled {ai.finish_recording_now();} else {ai.cancel_recording();}
            }
        }
        return;
    }
    let Some(endpoint)=available_endpoint(s) else{
        s.experience.note="Shortcut unavailable. Stop live voice and select a microphone first.".into();
        return
    };
    if let Some(ai)=s.ai_service().filter(|ai|!ai.busy()&&ai.speech_ready()){
        ai.request_recording(endpoint);
        s.experience.ptt=ai.capture_pending();
    }else{s.experience.note="Install local speech and finish pending AI jobs first.".into();}
}
fn recording_endpoint(s: &State) -> Option<String> {
    if s.page!=6 {return None;}
    available_endpoint(s)
}
fn available_endpoint(s:&State)->Option<String>{
    if !s.can_live_services() || s.bridge.service_pending() || s.service_ui.control_pending() { return None; }
    let host = s.service_ui.status.as_ref()?;
    if host.closing || !matches!(host.voice, crate::service_lifecycle::Phase::Off) || host.voice_status.is_some() { return None; }
    let snapshot = s.bridge.snapshot();
    let input = snapshot.settings.voice_input.as_ref()?;
    (!input.id.trim().is_empty()).then(|| input.id.clone())
}

pub(crate) fn view(p: crate::palette::Palette, s: &State) -> El {
    let Some(service) = &s.ai else {
        return copy(
            "AI setup unavailable in preview and simulator.",
            11.,
            400.,
            MUTED,
        );
    };
    let status = &service.status;
    let state_text = match status.state {
        InstallState::NotInstalled => "Not installed",
        InstallState::Partial => "Partial installation",
        InstallState::Installed => "Components installed",
    };
    let mut card = col().key("local-ai").gap(10.).w_full().min_w(0.)
        .child(copy("Speech models", 16., 650., TEXT))
        .child(copy(format!("{} · {} · {}", state_text, status.speech_model.label(), status.speech_acceleration.label()), 12., 550., p.secondary))
        .child(copy("Whisper runs locally. Enable Hands-Free to start listening.", 11.5, 400., MUTED));
    if s.local_whisper_voice_owned() {
        return card.child(copy("Stop Hands-Free and verify microphone release before changing models.", 11.5, 550., MUTED).role("status").key("local-ai-live-voice-lock"));
    }
    if let Some(notice) = &service.notice {
        card = card.child(
            copy(
                &notice.text,
                11.,
                450.,
                if notice.failed { 0xffbd71 } else { TEXT },
            )
            .role("status"),
        );
    }
    if let Some(job) = &service.running {
        if let Some(progress) = &service.progress {
            card = card.child(
                copy(
                    format!(
                        "{}: {}% ({} of {})",
                        progress.phase.as_str(),
                        progress.percent(),
                        mib(progress.overall_done),
                        mib(progress.overall_total)
                    ),
                    11.,
                    450.,
                    TEXT,
                )
                .role("status"),
            );
        } else {
            card = card.child(copy(job.kind.pending_label(), 11., 450., TEXT).role("status"));
        }
        if matches!(job.kind, JobKind::InstallFeature(_) | JobKind::InstallSpeechModel(_) | JobKind::InstallVisionModel(_) | JobKind::InstallVisionBackend(_) | JobKind::VoiceAutoSetup { .. }) {
            let cancelling = service.cancelling();
            card = card.child(
                button(
                    p,
                    "ai-cancel",
                    if cancelling {
                        "Cancelling…"
                    } else {
                        "Cancel install"
                    },
                    !cancelling,
                )
                .on_press(|s: &mut State| s.request_ai_cancel()),
            );
        } else if matches!(job.kind, JobKind::Ask | JobKind::Transcribe | JobKind::RecordSpeech) {
            if job.kind == JobKind::RecordSpeech && service.finish_recording.is_some() {
                let finishing = service.finishing_recording();
                card = card.child(button(p, "ai-record-finish", if finishing {"Transcribing..."} else {"Finish recording now"},
                    !finishing && !service.cancelling()).on_press(|s:&mut State| {
                        if let Some(ai) = s.ai_service() { ai.finish_recording_now(); }
                    }));
            }
            card = card.child(
                button(p, "ai-ask-cancel", "Cancel request", !service.cancelling()).on_press(
                    |s: &mut State| {
                        if let Some(ai) = s.ai_service() {
                            ai.cancel_ask();
                        }
                    },
                ),
            );
        }
    } else if service.confirm_uninstall {
        card = card.child(copy("Remove local AI models, runtimes and configuration? Other settings and history stay intact.", 11., 500., TEXT))
            .child(row().gap(6.).flex_wrap()
                .child(button(p, "ai-confirm-uninstall", "Remove local AI", true).fill(ca(0xf87171,0.14)).border(1.,ca(0xf87171,0.34)).on_press(|s: &mut State| s.request_ai_uninstall()))
                .child(button(p, "ai-keep", "Keep files", true).on_press(|s: &mut State| if let Some(ai) = s.ai_service() { ai.cancel_uninstall(); })));
    } else {
        let mode = if status.vision_enabled && status.speech_enabled { "Speech + Vision" } else if status.speech_enabled { "Speech only" } else { "Off" };
        card = card.child(copy(format!("AI mode: {mode}"), 12., 600., TEXT));
        if !service.speech_ready() {
            card = card.child(copy("Install and enable Speech, or set up Hands-Free.",11.,500.,MUTED));
        }

        let mut vision = col().w_full().min_w(0.).gap(7.);
        for feature in [Feature::Speech, Feature::Vision] {
            let mut feature_card = col().w_full().min_w(0.).gap(10.)
                .padding(12.).radius(9.).fill(ca(0xffffff, 0.035))
                .border(1.,ca(0xffffff,0.09));
            let ready = status.feature_ready(feature);
            let requested = status.feature_enabled(feature);
            let available = status.feature_available(feature);
            let (install_key, toggle_key) = match feature { Feature::Speech => ("ai-install-speech", "ai-toggle-speech"), Feature::Vision => ("ai-install-vision", "ai-toggle-vision") };
            let model = match feature { Feature::Speech => status.speech_model.label(), Feature::Vision => status.vision_model.label() };
            feature_card = feature_card
                .child(copy(feature.label(), 14., 650., TEXT))
                .child(copy(if available { "Ready" } else if requested && ready && feature == Feature::Vision { "Speech unavailable" } else if requested { "Missing files" } else if ready { "Installed, off" } else { "Not installed" },12.,550.,TEXT))
                .child(copy(format!("{model} | {} download / {} installed", mib(status.feature_download_bytes(feature)), mib(status.feature_disk_bytes(feature))), 11., 450., MUTED));
            if !ready {
                feature_card = feature_card.child(button(p, install_key, if requested { "Repair selected components" } else { "Install selected components" }, true).on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_install_feature(feature); }));
            }
            let eligible = requested || (ready && (feature == Feature::Speech || status.feature_available(Feature::Speech)));
            feature_card = feature_card.child(button(p, toggle_key, if requested { "Turn off" } else { "Enable for local requests" }, eligible).checked(requested)
                .on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_feature_enabled(feature); }));
            if feature == Feature::Speech {
                feature_card = feature_card.child(crate::settings_nav::separator()).child(copy("Speech processing", 15., 650., TEXT));
                let mut hardware = row().w_full().min_w(0.).gap(4.).flex_wrap().padding(3.).radius(9.).fill(ca(0x000000,0.18));
                for preference in SpeechAcceleration::ALL {
                    let key = match preference {
                        SpeechAcceleration::Auto => "ai-speech-hardware-auto",
                        SpeechAcceleration::Cpu => "ai-speech-hardware-cpu",
                        SpeechAcceleration::Gpu => "ai-speech-hardware-gpu",
                    };
                    let selected = status.speech_acceleration == preference;
                    hardware = hardware.child(button(p, key, preference.label(), !selected).checked(selected)
                        .fill(ca(0xffffff,if selected {0.16} else {0.05})).border(1.,ca(0xffffff,if selected {0.25} else {0.08}))
                        .on_press(move |s: &mut State| if let Some(ai)=s.ai_service() { ai.request_speech_acceleration(preference); }));
                }
                feature_card = feature_card.child(hardware)
                    .child(copy("Auto uses a verified GPU when available. Files and replies use CPU.", 12.5, 400., MUTED));
                feature_card = feature_card.child(crate::settings_nav::separator()).child(copy("Recognition quality", 15., 650., TEXT));
                for tier in SpeechModel::ALL {
                    let (install_key, select_key) = match tier {
                        SpeechModel::TinyFast => ("ai-tier-install-tiny", "ai-tier-select-tiny"),
                        SpeechModel::BaseBalanced => ("ai-tier-install-base", "ai-tier-select-base"),
                        SpeechModel::SmallAccuracy => ("ai-tier-install-small", "ai-tier-select-small"),
                    };
                    let installed = status.speech_model_ready(tier);
                    let selected = tier == status.speech_model;
                    let recommendation = match tier {
                        SpeechModel::BaseBalanced => " (recommended)",
                        SpeechModel::TinyFast => " (smaller, faster)",
                        SpeechModel::SmallAccuracy => " (accuracy-focused; slower on CPU)",
                    };
                    let choice = if installed {
                        button(p, select_key, if selected { "Selected" } else { "Select" }, !selected).checked(selected)
                            .on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_select_speech_model(tier); })
                    } else {
                        button(p, install_key, "Install", true).on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_install_speech_model(tier); })
                    };
                    feature_card = feature_card.child(row().w_full().min_w(0.).gap(8.).center_y().flex_wrap()
                        .child(col().grow(1.).min_w(0.).gap(2.)
                            .child(copy(format!("{}{}", tier.label(), recommendation), 12., 550., TEXT))
                            .child(copy(if installed { "Installed".to_owned() } else { format!("{} remaining", mib(status.speech_model_missing_bytes(tier))) }, 11., 400., MUTED)))
                        .child(choice));
                }
                feature_card = feature_card.child(copy("Select a model after installing it.", 12.5, 400., MUTED));
            } else {
                feature_card = feature_card.child(crate::settings_nav::separator()).child(copy("Vision quality (experimental)", 13., 650., TEXT));
                for tier in VisionModel::ALL {
                    let (install_key, select_key) = match tier {
                        VisionModel::CompactExperimental => ("ai-vision-install-compact", "ai-vision-select-compact"),
                        VisionModel::DetailedExperimental => ("ai-vision-install-detailed", "ai-vision-select-detailed"),
                    };
                    let installed = status.vision_model_ready(tier);
                    let selected = tier == status.vision_model;
                    feature_card = feature_card.child(copy(format!("{} | {}", tier.label(), if installed { "Installed".to_owned() } else { format!("{} remaining", mib(status.vision_model_missing_bytes(tier))) }), 11., 450., TEXT));
                    if installed {
                        feature_card = feature_card.child(button(p, select_key, if selected { "Selected" } else { "Select tier" }, !selected).checked(selected).on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_select_vision_model(tier); }));
                    } else {
                        feature_card = feature_card.child(button(p, install_key, "Install this tier", true).on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_install_vision_model(tier); }));
                    }
                }
                feature_card = feature_card.child(crate::settings_nav::separator()).child(copy("Vision runtime", 13., 650., TEXT));
                for backend in VisionBackend::ALL {
                    let (install_key, select_key) = match backend {
                        VisionBackend::Cpu => ("ai-vision-runtime-install-cpu", "ai-vision-runtime-select-cpu"),
                        VisionBackend::Vulkan => ("ai-vision-runtime-install-vulkan", "ai-vision-runtime-select-vulkan"),
                    };
                    let installed = status.vision_backend_ready(backend);
                    let selected = status.vision_backend == backend;
                    feature_card = feature_card.child(copy(format!("{} | {}", backend.label(), if installed { "Files present".to_owned() } else { format!("{} remaining", mib(status.vision_backend_missing_bytes(backend))) }), 11., 450., TEXT));
                    if installed {
                        feature_card = feature_card.child(button(p, select_key, if selected { "Selected" } else { "Select runtime" }, !selected).checked(selected).on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_select_vision_backend(backend); }));
                        if backend == VisionBackend::Vulkan {
                            feature_card = feature_card.child(button(p, install_key, "Verify / repair Vulkan runtime", true).on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_install_vision_backend(backend); }));
                        }
                    } else {
                        feature_card = feature_card.child(button(p, install_key, "Install runtime only", true).on_press(move |s: &mut State| if let Some(ai) = s.ai_service() { ai.request_install_vision_backend(backend); }));
                    }
                }
                feature_card = feature_card.child(copy("Vulkan checks memory and GPU placement per request. Select CPU manually if needed.", 11., 400., MUTED));
                feature_card = feature_card.child(copy("Compact failed an accuracy test. Detailed (~1.59 GiB) is untested. Install and enable separately.", 11., 400., MUTED));
            }
            if feature == Feature::Speech {
                card = card.child(feature_card);
            } else {
                vision = vision.child(feature_card);
            }
        }
        vision = vision.child(copy("Disabling Speech also disables Vision. Neither starts capture.", 11., 400., MUTED));
        if status.enabled {
            card = card
                .child(copy(
                    "Legacy AI preference enabled. Assistant runs on request.",
                    11.,
                    400.,
                    0xffbd71,
                ))
                .child(
                    button(p, "ai-disable-preference", "Clear old AI preference", true)
                        .on_press(|s: &mut State| s.toggle_ai_enabled()),
                );
        }
        if status.feature_available(Feature::Vision) {
            let count = service.prompt.text.trim().chars().count();
            let limit = dewpoint_ai::vision::MAX_PROMPT_CHARS;
            let over_limit = count > limit;
            vision = vision.child(copy("Image questions", 15., 600., TEXT))
                .child(copy("Optional PNG or 24-bit BMP · Used only for this request. Check answers before applying HUD changes.", 11., 400., MUTED))
                .child(crate::text_fields::multiline(&service.prompt, TextStyle::new(12., 400.))
                    .key("ai-prompt").label("Local assistant prompt").max_len(500).w_full().h(64.).radius(8.)
                    .fill(p.inset_surface()).border(1., ca(p.primary, 0.2)).focus_border(crate::c(p.primary)).color(crate::c(TEXT))
                    .on_edit_opt(|s: &mut State| s.ai_service().filter(|ai| !ai.busy() && ai.status.feature_available(Feature::Vision)).map(|ai| &mut ai.prompt))
                    .on_input_change(|s: &mut State, _| if let Some(ai) = s.ai_service() { ai.reply = None; ai.notice = None; ai.discard_hud_caption(); }))
                .child(button(p, "ai-image-choose", "Choose local image", true).on_press(|_: &mut State, tx: &mut Tx| {
                    let options = rune::FileDialogOptions { title: "Choose a local image".into(), ..Default::default() }.filter("PNG or 24-bit BMP", &["png", "bmp"]);
                    tx.open_file(options, |s: &mut State, result, _| {
                        let Some(ai) = s.ai_service().filter(|ai| !ai.busy() && !ai.confirm_uninstall && ai.status.feature_available(Feature::Vision)) else { return; };
                        match result {
                            Ok(Some(path)) => ai.choose_image_for_request(path),
                            Ok(None) => {},
                            Err(err) => ai.notice = Some(Notice::failure(format!("Could not choose image: {err}"))),
                        }
                    });
                }))
                .child(copy(
                    if over_limit { format!("{count} / {limit} · Shorten to send") } else { format!("{count} / {limit}") },
                    11., 400., if over_limit { 0xffbd71 } else { MUTED },
                ).key("ai-prompt-budget"))
                .child(button(p, "ai-ask", "Ask locally", dewpoint_ai::vision::validate_prompt(&service.prompt.text).is_ok())
                    .on_press(|s: &mut State| if let Some(ai) = s.ai_service() { ai.request_ask(); }));
            if let Some(image) = &service.selected_image {
                vision = vision.child(copy(format!("Selected image: {}", image.file_name().and_then(|f| f.to_str()).unwrap_or("image")), 11., 450., TEXT))
                    .child(button(p, "ai-image-clear", "Remove image", true).on_press(|s: &mut State| if let Some(ai) = s.ai_service() { ai.selected_image = None; }));
            }
            if speech_review_admitted(s) {
                if let Some(text) = service.speech_review.as_ref() {
                    vision = vision.child(copy(format!("Recorded question (unverified): {text}"), 11., 450., TEXT).role("status"))
                        .child(copy(if text.trim().chars().count() > dewpoint_ai::vision::MAX_PROMPT_CHARS {
                            "Over 240 characters. Record a shorter question."
                        } else if service.selected_image.is_none() {
                            "Choose a local image to ask this recorded question."
                        } else {
                            "Use recording with image · No commands"
                        }, 11., 400., MUTED))
                        .child(button(p, "ai-ask-transcript-image", "Ask selected image with transcript", service.transcript_image_eligible()).on_press(|state: &mut State| {
                            if !speech_review_admitted(state) { return; }
                            if let Some(ai) = state.ai_service() { ai.request_transcript_image(); }
                        }));
                }
            }
            if let Some(reply) = &service.reply {
                vision = vision.child(
                    copy(
                        format!("Model reply (not an executed action): {}", reply.text),
                        12.,
                        450.,
                        TEXT,
                    )
                    .role("status"),
                );
                if let Some(proposal) = reply.proposal {
                    vision = vision
                        .child(copy(proposal.description(), 11., 450., TEXT))
                        .child(
                            button(p, "ai-apply-hud", "Apply HUD suggestion", true).on_press(
                                |s: &mut State, tx: &mut Tx| {
                                    // Taking the proposal makes it one-shot; no model action is automatically dispatched.
                                    let proposal = s
                                        .ai_service()
                                        .and_then(|ai| ai.reply.as_mut()?.proposal.take());
                                    if let Some(proposal) = proposal {
                                        let feedback = proposal.apply(s, tx);
                                        if let Some(ai) = s.ai_service() {
                                            ai.notice = Some(Notice::success(feedback));
                                        }
                                    }
                                },
                            ),
                        );
                }
            }
        }

        if service.reply.is_some() {
            // A completed reply or pending HUD suggestion should never disappear
            // into a collapsed settings section.
            card = card.child(vision);
        } else {
            card = card.child(crate::settings_nav::disclosure(p, s, "ai-vision", "Vision (optional)",
                if status.vision_enabled { "Enabled for explicit image requests" } else { "Off · install and enable only if needed" }, || vision));
        }
        let mut practice = col().w_full().min_w(0.).gap(7.);
        if service.speech_ready() {
            let endpoint = recording_endpoint(s);
            practice = practice.child(copy("Practice voice & transcribe", 11., 600., MUTED))
                .child(copy("Record or import PCM16 WAV (up to 60s). Practice runs no device commands.", 11., 400., MUTED))
                .child(button(p, "ai-transcribe-wav", "Transcribe WAV locally", true)
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        if !s.ai_service().is_some_and(|ai| !ai.busy() && !ai.confirm_uninstall && ai.speech_ready()) { return; }
                        let mut options = rune::FileDialogOptions::new().filter("PCM WAV", &["wav"]).add_to_recent(false);
                        options.title = "Choose a WAV to transcribe locally".into();
                        tx.open_file(options, |state: &mut State, result, _| {
                            if let Some(ai) = state.ai_service() {
                                if ai.busy() || ai.confirm_uninstall || !ai.speech_ready() { return; }
                                match result {
                                    Ok(Some(path)) => ai.request_transcribe(path),
                                    Ok(None) => {},
                                    Err(error) => ai.notice = Some(Notice::failure(format!("WAV picker failed: {error}"))),
                                }
                            }
                        });
                    }))
                .child(button(p, "ai-record-voice", "Practice voice · record up to 8 seconds", endpoint.is_some())
                    .on_press(|state: &mut State| {
                        let Some(endpoint) = recording_endpoint(state) else { return; };
                        if let Some(ai) = state.ai_service() { ai.request_recording(endpoint); }
                    }))
                .child(copy(if endpoint.is_some() { "Click Record, speak, then Finish recording now to transcribe sooner. Cancel or leave Settings to discard." } else { "To record with AI: select a microphone in Voice Control, then Stop microphone. Muting alone does not release the recognizer." }, 11., 400., MUTED));
        }
        if let Some(text)=&service.speech_review {
            let prefs = speech_review_prefs(s);
            // Explicit recordings permit page/HUD requests without the wake
            // word, because applying them still needs a separate click. Use the
            // same review result here so the feedback never contradicts Apply.
            let feedback = SpeechUiIntent::parse(text, &prefs).map(SpeechUiIntent::description)
                .unwrap_or_else(|| dewpoint_voice::preview_request(text, &prefs));
            practice=practice.child(copy(format!("Practice only · {feedback}"),12.,500.,TEXT).key("practice-result"));
        }
        if service.speech_ready() && speech_review_admitted(s) {
            if let Some((text,intent)) = service.speech_review.as_ref().and_then(|text| {
                Some((text, SpeechUiIntent::parse(text, &speech_review_prefs(s))?))
            }) {
                practice = practice.child(copy(format!("Unverified recording: {text}"),12.,400.,TEXT).role("status"))
                    .child(copy(format!("Recognized UI request (not applied): {}",intent.description()),11.,500.,MUTED))
                    .child(button(p,"ai-speech-apply-ui","Apply recognized UI command",true).on_press(move |state:&mut State,tx:&mut Tx| {
                        if !speech_review_admitted(state) { return; }
                        let prefs = speech_review_prefs(state);
                        let Some(ai)=state.ai_service().filter(|ai| !ai.busy() && ai.speech_ready()) else { return; };
                        // Recompute exact intent with current wake preferences and consume once.
                        if ai.speech_review.as_deref().and_then(|text| SpeechUiIntent::parse(text, &prefs)) != Some(intent) { return; }
                        ai.speech_review=None;
                        let feedback=intent.apply(state,tx);
                        if let Some(ai)=state.ai_service() { ai.notice=Some(Notice::success(feedback)); }
                    }))
                    .child(button(p,"ai-speech-dismiss-ui","Dismiss",true).on_press(|state:&mut State| {
                        if let Some(ai)=state.ai_service() { ai.speech_review=None; }
                    }));
            } else if let Some(text) = &service.speech_review {
                practice = practice.child(copy(format!("Unverified recording: {text}"),12.,400.,TEXT).role("status"))
                    .child(copy("Nothing can be applied from this recording. Try “Open HUD”. Only page and HUD requests are allowed here.",11.,400.,MUTED))
                    .child(button(p,"ai-speech-dismiss-ui","Dismiss",true).on_press(|state:&mut State| {
                        if let Some(ai)=state.ai_service() { ai.speech_review=None; }
                    }));
            }
        }

        if !service.speech_ready() {
            practice = practice.child(copy("Install and enable speech above to unlock practice and WAV transcription.", 11., 400., MUTED));
        }
        if service.speech_review.is_some() {
            card = card.child(practice);
        } else {
            card = card.child(crate::settings_nav::disclosure(p, s, "ai-practice", "Practice & transcription",
                if service.speech_ready() { "Test your voice without controlling a device" } else { "Install and enable speech to begin" }, || practice));
        }
        let mut buttons = row().gap(6.).flex_wrap();
        if status.state != InstallState::NotInstalled {
            buttons = buttons.child(
                button(p, "ai-uninstall", "Uninstall", true)
                    .on_press(|s: &mut State| s.request_ai_uninstall()),
            );
        }
        buttons = buttons.child(button(p, "ai-refresh", "Refresh", true).on_press(
            |s: &mut State| {
                if let Some(ai) = s.ai_service() {
                    ai.request_refresh();
                }
            },
        ));

        card = card.child(crate::settings_nav::disclosure(p, s, "ai-files", "Downloaded files",
            format!("{} cached components · {} installed", status.ok_count, mib(status.installed_bytes)),
            || col().w_full().min_w(0.).gap(6.)
                .child(copy(format!("{} remaining in the selected speech and vision bundle ({} total)", mib(status.missing_bytes), mib(status.download_bytes_total)), 11., 400., MUTED))
                .child(buttons)));
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view;
    use std::{path::PathBuf, sync::mpsc, time::Duration};

    fn fixture(state: InstallState) -> Status {
        // Synthetic snapshot; no environment lookup or actual AI directory.
        Status {
            dir: PathBuf::from("synthetic-ai-fixture-never-opened"),
            state,
            enabled: false,
            speech_enabled: state == InstallState::Installed,
            vision_enabled: state == InstallState::Installed,
            speech_model: SpeechModel::TinyFast,
            speech_acceleration: SpeechAcceleration::Auto,
            vision_model: VisionModel::CompactExperimental,
            vision_backend: VisionBackend::Cpu,
            components: dewpoint_ai::catalog::COMPONENTS.iter().map(|c| dewpoint_ai::store::ComponentStatus { id:c.id, label:c.label, ok:state == InstallState::Installed, detail:"fixture".into(), download_bytes:c.size }).collect(),
            download_bytes_total: 359_335_858,
            missing_bytes: if state == InstallState::Installed {
                0
            } else {
                359_335_858
            },
            installed_bytes: if state == InstallState::Installed {
                375_194_635
            } else {
                0
            },
            ok_count: 0,
        }
    }
    impl AiService {
        /// Pure UI integration fixture: setup succeeded for a synthetic Tiny
        /// model snapshot. No file, worker or microphone activity is invoked.
        pub(crate) fn voice_setup_fixture() -> (Self,u64) {
            let mut service=Self::new(fixture(InstallState::Installed),None);
            service.voice_setup_seq=1;
            service.voice_setup_result=Some((1,Ok(SpeechModel::TinyFast)));
            (service,1)
        }
    }

    #[test]
    #[ignore = "Requires DEWPOINT_TEST_WHISPER_DIR pointing to an isolated disposable copy of verified Tiny speech assets"]
    fn actual_voice_auto_setup_reuses_copied_tiny_fixture_without_download() {
        use dewpoint_ai::store::{load_config_in,save_config_in};
        let path=std::env::var_os("DEWPOINT_TEST_WHISPER_DIR").expect("isolated copied fixture");
        let dir=std::fs::canonicalize(PathBuf::from(path)).expect("existing isolated fixture");
        if let Some(local)=std::env::var_os("LOCALAPPDATA") {
            let installed=PathBuf::from(local).join("Dewpoint").join("ai");
            if let Ok(installed)=std::fs::canonicalize(installed) {
                assert!(!dir.starts_with(installed),"never use the actual installed AI data");
            }
        }
        // The copied assets must already be ready before any preference write;
        // this test is not a network installer.
        let initial=dewpoint_ai::status_in(&dir);
        assert_eq!(initial.speech_model,SpeechModel::TinyFast);
        assert!(initial.feature_ready(Feature::Speech));
        let mut config=load_config_in(&dir);
        config.speech_enabled=false;
        config.vision_enabled=false;
        save_config_in(&dir,&config).expect("disable speech in disposable fixture");
        let disabled=dewpoint_ai::status_in(&dir);
        assert!(!disabled.feature_available(Feature::Speech));
        assert!(disabled.feature_ready(Feature::Speech));
        let updates=Arc::new(Mutex::new(JobUpdates::default()));
        let result=setup_voice(&dir,SpeechModel::TinyFast,&updates,&AtomicBool::new(false),&None);
        assert!(!result.notice.failed,"{}",result.notice.text);
        assert_eq!(result.status.speech_model,SpeechModel::TinyFast);
        assert!(result.status.feature_available(Feature::Speech));
        assert!(!result.status.vision_enabled);
        assert!(lock_updates(&updates).progress.is_none(),"already-ready assets must not enter installer/download");
        let stored=load_config_in(&dir);
        assert!(stored.speech_enabled);
        assert!(!stored.vision_enabled);
        assert_eq!(stored.speech_model,SpeechModel::TinyFast);
    }

    fn auto_setup_done(status:Status)->Completion {
        Completion { notice:Notice::success("fixture setup"),status,reply:None,transcript:None }
    }
    #[test]
    fn auto_setup_preserves_selected_speech_tier_and_returns_exact_one_shot_receipt() {
        let mut original=fixture(InstallState::NotInstalled);
        original.speech_model=SpeechModel::BaseBalanced;
        let mut service=AiService::new(original,None);
        let (release,wait)=mpsc::channel();
        let (entered,started)=mpsc::channel();
        let ticket=service.request_voice_auto_setup_with(move |dir,model,updates,_,_|{
            assert_eq!(dir,std::path::Path::new("synthetic-ai-fixture-never-opened"));
            assert_eq!(model,SpeechModel::BaseBalanced);
            lock_updates(updates).progress=Some(InstallProgress {
                component_index:1,component_count:2,component_id:"fixture",label:"fixture",
                phase:dewpoint_ai::InstallPhase::Downloading,component_done:3,component_total:10,overall_done:3,overall_total:20
            });
            entered.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(2)).unwrap();
            let mut result=fixture(InstallState::Partial);
            result.speech_model=model;
            result.speech_enabled=true;
            result.vision_enabled=false;
            result.components=dewpoint_ai::catalog::all_components().map(|c|dewpoint_ai::store::ComponentStatus { id:c.id,label:c.label,ok:false,detail:"fixture".into(),download_bytes:c.size }).collect();
            for c in &mut result.components {
                c.ok=model.required_ids().contains(&c.id);
            }
            auto_setup_done(result)
        }).unwrap();
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(service.poll());
        assert_eq!(service.voice_auto_setup_progress(ticket).unwrap().percent(),15);
        assert!(service.voice_auto_setup_progress(ticket+1).is_none());
        assert!(service.take_voice_auto_setup_result(ticket).is_none());
        assert!(service.request_voice_auto_setup_with(|_,_,_,_,_|panic!("concurrent setup admitted")).is_err());
        service.cancel_voice_auto_setup(ticket+1);
        release.send(()).unwrap();
        complete(&mut service);
        assert!(!service.status.feature_available(Feature::Vision));
        assert_eq!(service.take_voice_auto_setup_result(ticket+1),None);
        assert_eq!(service.take_voice_auto_setup_result(ticket),Some(Ok(SpeechModel::BaseBalanced)));
        assert_eq!(service.take_voice_auto_setup_result(ticket),None);
        assert!(!service.capture_pending());
    }

    #[test]
    fn cancelled_or_superseded_setup_never_returns_success() {
        let mut service=AiService::new(fixture(InstallState::Installed),None);
        let (release,wait)=mpsc::channel();
        let ticket=service.request_voice_auto_setup_with(move |_,_,_,cancel,_|{
            wait.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cancel.load(Ordering::Relaxed));
            auto_setup_done(fixture(InstallState::Installed))
        }).unwrap();
        service.cancel_voice_auto_setup(ticket);
        release.send(()).unwrap();
        complete(&mut service);
        assert!(matches!(service.take_voice_auto_setup_result(ticket),Some(Err(_))));
        let fresh=service.request_voice_auto_setup_with(|_,_,_,_,_|auto_setup_done(fixture(InstallState::Installed))).unwrap();
        complete(&mut service);
        service.cancel_voice_auto_setup(fresh);
        assert!(matches!(service.take_voice_auto_setup_result(fresh),Some(Err(_))));
        let fresh=service.request_voice_auto_setup_with(|_,_,_,_,_|auto_setup_done(fixture(InstallState::Installed))).unwrap();
        complete(&mut service);
        service.spawn_job(JobKind::Refresh,|_,_,_|auto_setup_done(fixture(InstallState::Installed)));
        assert!(matches!(service.take_voice_auto_setup_result(fresh),Some(Err(_))));
        complete(&mut service);
    }

    #[test]
    fn auto_setup_rejects_false_ready_or_changed_tier() {
        let mut service=AiService::new(fixture(InstallState::NotInstalled),None);
        let ticket=service.request_voice_auto_setup_with(|_,_,_,_,_|auto_setup_done(fixture(InstallState::NotInstalled))).unwrap();
        complete(&mut service);
        assert!(matches!(service.take_voice_auto_setup_result(ticket),Some(Err(_))));
        let ticket=service.request_voice_auto_setup_with(|_,_,_,_,_| {
            let mut new=fixture(InstallState::Installed);
            new.speech_model=SpeechModel::SmallAccuracy;
            auto_setup_done(new)
        }).unwrap();
        complete(&mut service);
        assert!(matches!(service.take_voice_auto_setup_result(ticket),Some(Err(_))));
    }
    #[test]
    fn explicit_finish_wakes_fake_recording_and_does_not_apply_commands() {
        let mut service = AiService::new(fixture(InstallState::Installed), None);
        service.request_recording_checked_with(|_, finish, cancel| {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !finish.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                assert!(std::time::Instant::now() < deadline, "Finish was never delivered");
                std::thread::yield_now();
            }
            Ok("open appearance".into())
        }, |_| fixture(InstallState::Installed));
        assert!(service.capture_pending());
        assert!(!service.finishing_recording());
        service.finish_recording_now();
        assert!(service.finishing_recording());
        complete(&mut service);
        assert!(!service.capture_pending());
        assert!(!service.finishing_recording());
        assert_eq!(service.speech_review.as_deref(), Some("open appearance"));
        assert!(service.reply.is_none());
    }

    #[test]
    fn fake_local_recording_is_transcript_only_and_feature_gated() {
        let mut service = AiService::new(fixture(InstallState::Installed), None);
        service.request_speech_checked_with(
            JobKind::RecordSpeech,
            |_, _| Ok("Dewpoint, start session.".into()),
            |_| fixture(InstallState::Installed),
        );
        assert!(service.capture_pending());
        complete(&mut service);
        assert!(!service.capture_pending());
        assert!(service.reply.is_none(), "no proposal, AI command, or auto-dispatch from any transcript");
        assert!(service.notice.as_ref().unwrap().text.contains("Unverified transcript (not a command): Dewpoint, start session."));
        assert_eq!(service.take_hud_caption(),Some(HudCaptionEvent::Transcript("Dewpoint, start session.".into())));
        assert_eq!(service.take_hud_caption(),None,"caption event not replayed");

        service.status.speech_enabled = false;
        service.request_speech_checked_with(JobKind::RecordSpeech, |_, _| panic!("disabled capture"), |_| panic!("disabled status"));
        assert!(!service.busy());

        service.status.speech_enabled = true;
        service.request_speech_checked_with(JobKind::RecordSpeech, |_, _| panic!("removed feature capture"), |_| {
            let mut status = fixture(InstallState::Installed);
            status.speech_enabled = false;
            status
        });
        complete(&mut service);
        assert!(service.notice.as_ref().unwrap().failed);
    }

    #[test]
    fn cancelling_fake_recording_discards_even_completed_transcript() {
        let mut service = AiService::new(fixture(InstallState::Installed), None);
        service.request_speech_checked_with(
            JobKind::RecordSpeech,
            |_, cancel| {
                while !cancel.load(Ordering::Relaxed) { std::thread::yield_now(); }
                Ok("never publish this recording".into())
            },
            |_| fixture(InstallState::Installed),
        );
        service.cancel_recording();
        complete(&mut service);
        assert!(service.reply.is_none());
        assert_eq!(service.notice.as_ref().unwrap().text, "Local speech request cancelled.");
        assert_eq!(service.take_hud_caption(),Some(HudCaptionEvent::Clear));
        assert_eq!(service.take_hud_caption(),None);
    }

    fn complete(service: &mut AiService) {
        // Test-double worker is bounded by its synthetic body; app never waits.
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !service.running.as_ref().unwrap()._worker.is_finished() {
            assert!(
                std::time::Instant::now() < deadline,
                "fixture worker timed out"
            );
            std::thread::yield_now();
        }
        assert!(service.poll());
    }

    #[test]
    fn terminal_outcome_clears_progress_and_allows_retry_without_real_store() {
        let mut service = AiService::new(fixture(InstallState::NotInstalled), None);
        let (released, barrier) = mpsc::channel();
        let (progress_ready, progress_observed) = mpsc::channel();
        service.spawn_job(JobKind::InstallFeature(Feature::Speech), move |updates, cancel, _| {
            lock_updates(updates).progress = Some(InstallProgress {
                component_index: 1,
                component_count: 2,
                component_id: "fixture",
                label: "fixture",
                phase: dewpoint_ai::InstallPhase::Downloading,
                component_done: 2,
                component_total: 10,
                overall_done: 2,
                overall_total: 20,
            });
            progress_ready.send(()).unwrap();
            barrier.recv_timeout(Duration::from_secs(2)).unwrap();
            assert!(cancel.load(Ordering::Relaxed));
            Completion {
                notice: Notice::failure("fixture transfer cancelled"),
                status: fixture(InstallState::Partial),
                reply: None,
                transcript:None,
            }
        });
        assert!(service.busy()); // No initial progress required for admission.
        service.spawn_job(JobKind::Uninstall, |_, _, _| panic!("second job admitted"));
        assert_eq!(service.running.as_ref().unwrap().kind, JobKind::InstallFeature(Feature::Speech));
        progress_observed
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert!(service.poll());
        assert_eq!(service.install_progress().unwrap().percent(), 10);
        service.cancel_install();
        assert!(service.cancelling());
        released.send(()).unwrap();
        complete(&mut service);
        assert!(!service.busy());
        assert!(service.install_progress().is_none());
        assert_eq!(service.status.state, InstallState::Partial);
        assert!(service.notice.as_ref().unwrap().failed);
        service.spawn_job(JobKind::InstallFeature(Feature::Speech), |_, _, _| Completion {
            notice: Notice::success("fixture repaired"),
            status: fixture(InstallState::Installed),
            reply: None,
            transcript:None,
        });
        complete(&mut service);
        assert!(!service.busy());
        assert!(!service.notice.as_ref().unwrap().failed);
        assert_eq!(service.status.state, InstallState::Installed);
    }

    #[test]
    fn settings_requires_second_uninstall_click_and_never_offers_fake_activation() {
        let mut state = State::default();
        state.page(6);
        state.experience.section=Some(crate::settings_nav::VOICE);
        state.ai = Some(AiService::new(fixture(InstallState::Installed), None));
        let mut rt = rune::Runtime::new(state, view, (1440., 1800.), rune::Env::new(true, 1.));
        rt.frame(0.0);
        rt.click("voice-tab-ai");
        rt.frame(0.);
        assert!(rt.find("local-ai").is_some());
        assert!(rt.find("ai-enable").is_none());
        assert!(rt.find("ai-install").is_none());
        assert!(rt.find("ai-uninstall").is_none());
        rt.click("settings-disclosure-ai-files");
        rt.frame(0.);
        rt.click("ai-uninstall");
        rt.frame(0.0);
        assert!(rt.state.ai.as_ref().unwrap().confirm_uninstall);
        assert!(!rt.state.ai.as_ref().unwrap().busy());
        assert!(rt.find("ai-confirm-uninstall").is_some());
        rt.click("ai-keep");
        rt.frame(0.0);
        assert!(!rt.state.ai.as_ref().unwrap().confirm_uninstall);
        assert!(!rt.state.ai.as_ref().unwrap().busy());
    }

    #[test]
    fn local_ai_file_management_is_reachable_at_normal_window_sizes() {
        for size in [(1180., 760.), (1440., 900.)] {
            let mut state = State::default();
            state.page(6);
        state.experience.section=Some(crate::settings_nav::VOICE);
            state.ai = Some(AiService::new(fixture(InstallState::Installed), None));
            let mut rt = rune::Runtime::new(state, view, size, rune::Env::new(true, 1.));
            rt.frame(0.0);
            rt.click("voice-tab-ai");
            rt.frame(0.);
            let (_, y) = rt.find("settings-disclosure-ai-files").expect("management disclosure mounted");
            let offset = (y - size.1 * 0.5).max(0.);
            rt.update(move |_, tx| tx.scroll_to_instant("settings-page", 0., offset));
            rt.frame(0.);
            rt.click("settings-disclosure-ai-files");
            rt.frame(0.);
            let (_, y) = rt.find("ai-uninstall").expect("management control mounted");
            // Scroll the actual settings viewport to the visible management row,
            // not directly invoke handlers or bypass the hit-testing clip.
            let offset = (y - size.1 * 0.5).max(0.);
            rt.update(move |_, tx| tx.scroll_to_instant("settings-page", 0., offset));
            rt.frame(0.0);
            rt.click("ai-uninstall");
            rt.frame(0.0);
            assert!(rt.state.ai.as_ref().unwrap().confirm_uninstall);
            assert!(!rt.state.ai.as_ref().unwrap().busy());
            assert!(rt.find("ai-confirm-uninstall").is_some());
            rt.click("ai-keep");
            rt.frame(0.0);
            assert!(!rt.state.ai.as_ref().unwrap().confirm_uninstall);
            assert!(!rt.state.ai.as_ref().unwrap().busy());
        }
    }

    #[test]
    fn assistant_only_runs_installed_and_never_proposes_physical_actions() {
        let mut service = AiService::new(fixture(InstallState::NotInstalled), None);
        service.prompt = TextEdit::new("start a dab");
        service.request_ask_with(
            |_, _, _| panic!("uninstalled inference"),
            |_| panic!("uninstalled status check"),
        );
        assert!(!service.busy());
        service.status = fixture(InstallState::Installed);
        service.request_ask_with(
            |_, prompt, _| {
                assert_eq!(prompt, "start a dab");
                Ok(dewpoint_ai::AiResult {
                    reply: "Suggestion only".into(),
                    actions: vec![dewpoint_ai::AiAction::StartDab {
                        duration_s: Some(5),
                    }],
                })
            },
            |_| fixture(InstallState::Installed),
        );
        complete(&mut service);
        assert!(service.reply.as_ref().unwrap().proposal.is_none());
        assert_eq!(service.take_hud_caption(),Some(HudCaptionEvent::Reply("Suggestion only".into())));
        assert_eq!(service.take_hud_caption(),None);
        service.prompt = TextEdit::new("move hud bottom left");
        service.request_ask_with(
            |_, _, _| {
                Ok(dewpoint_ai::AiResult {
                    reply: "Here's a placement".into(),
                    actions: vec![dewpoint_ai::AiAction::Boost],
                })
            },
            |_| fixture(InstallState::Installed),
        );
        complete(&mut service);
        assert_eq!(
            service.reply.as_ref().unwrap().proposal,
            Some(HudSuggestion::Anchor(dewpoint_ai::HudAnchor::BottomLeft))
        );
    }

    #[test]
    fn typed_prompt_admission_never_silently_truncates_or_consumes_image() {
        let mut service = AiService::new(fixture(InstallState::Installed), None);
        let image = PathBuf::from("synthetic-selected-image-never-opened.bmp");
        service.choose_image_for_request(image.clone());
        let at_limit = "x".repeat(dewpoint_ai::vision::MAX_PROMPT_CHARS);
        service.prompt = TextEdit::new(format!("{at_limit}y"));
        service.request_ask_with(
            |_, _, _| panic!("oversize prompt dispatched"),
            |_| panic!("oversize prompt touched store"),
        );
        assert!(!service.busy());
        assert!(service.notice.as_ref().is_some_and(|n| n.failed && n.text.contains("1-240")));
        assert_eq!(service.selected_image.as_ref(), Some(&image));
        service.prompt = TextEdit::new(&at_limit);
        service.request_ask_with(
            move |_, prompt, _| {
                assert_eq!(prompt, at_limit);
                Ok(dewpoint_ai::AiResult { reply: "Observation only".into(), actions: vec![] })
            },
            |_| fixture(InstallState::Installed),
        );
        complete(&mut service);
        assert!(service.reply.is_some());
        assert!(service.selected_image.is_none());
    }

    #[test]
    fn selected_image_never_proposes_even_deterministic_hud_actions() {
        let mut service = AiService::new(fixture(InstallState::Installed), None);
        service.prompt = TextEdit::new("move hud bottom left");
        service.selected_image = Some(PathBuf::from("synthetic-selected-image-never-opened.bmp"));
        service.request_ask_with(
            |_, _, _| Ok(dewpoint_ai::AiResult { reply: "Observation only".into(), actions: vec![] }),
            |_| fixture(InstallState::Installed),
        );
        complete(&mut service);
        assert!(service.reply.as_ref().unwrap().proposal.is_none());
    }

    #[test]
    fn explicit_recorded_image_question_consumes_both_once_without_actions() {
        let mut service = AiService::new(fixture(InstallState::Installed), None);
        let image = PathBuf::from("synthetic-selected-image-never-opened.bmp");
        service.choose_image_for_request(image.clone());
        service.request_speech_checked_with(JobKind::RecordSpeech, |_, _| Ok("Move HUD 2 pixels left".into()), |_| fixture(InstallState::Installed));
        complete(&mut service);
        assert_eq!(service.speech_review.as_deref(), Some("Move HUD 2 pixels left"));
        assert!(service.transcript_image_eligible());
        let expected_image = image.clone();
        service.request_transcript_image_with(move |_, text, image, _| {
            assert_eq!(text, "Move HUD 2 pixels left");
            assert_eq!(image, expected_image.as_path());
            Ok(dewpoint_ai::AiResult { reply: "Image observation".into(), actions: vec![dewpoint_ai::AiAction::Boost] })
        }, |_| fixture(InstallState::Installed));
        complete(&mut service);
        assert!(service.reply.as_ref().unwrap().proposal.is_none());
        assert!(service.speech_review.is_none() && service.selected_image.is_none());
        service.request_transcript_image_with(|_, _, _, _| panic!("repeat inference"), |_| panic!("repeat status"));
        assert!(!service.busy());
        // Choosing a file after successful PTT also preserves that recording.
        service.request_speech_checked_with(JobKind::RecordSpeech, |_, _| Ok("What is visible?".into()), |_| fixture(InstallState::Installed));
        complete(&mut service);
        service.choose_image_for_request(image);
        assert!(service.transcript_image_eligible());
        service.status.vision_enabled = false;
        service.request_transcript_image_with(|_, _, _, _| panic!("vision disabled"), |_| panic!("disabled status"));
        assert!(!service.busy());
        service.status.vision_enabled = true;
        service.speech_review = Some("a".repeat(241));
        assert!(!service.transcript_image_eligible());
        service.speech_review = Some("What is visible?".into());
        service.discard_hud_caption();
        assert!(!service.transcript_image_eligible());
    }

    #[test]
    fn speech_only_never_admits_vision_backend() {
        let mut status = fixture(InstallState::Partial);
        status.speech_enabled = true;
        for component in &mut status.components { component.ok = Feature::Speech.ids().contains(&component.id); }
        let mut service = AiService::new(status, None);
        assert!(service.status.feature_available(Feature::Speech));
        service.prompt = TextEdit::new("look at this");
        service.request_ask_with(|_, _, _| panic!("vision inference in speech-only mode"), |_| panic!("vision worker admitted"));
        assert!(!service.busy());
    }

    #[test]
    fn cancelled_assistant_reply_is_discarded_before_publication() {
        let mut service = AiService::new(fixture(InstallState::Installed), None);
        service.prompt = TextEdit::new("move hud left");
        let (release, wait) = mpsc::channel();
        let (entered, started) = mpsc::channel();
        service.request_ask_with(
            move |_, _, _| {
                entered.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(2)).unwrap();
                Ok(dewpoint_ai::AiResult {
                    reply: "Cancelled stale suggestion".into(),
                    actions: vec![dewpoint_ai::AiAction::HudMove { dx: -20, dy: 0 }],
                })
            },
            |_| fixture(InstallState::Installed),
        );
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        service.cancel_ask();
        release.send(()).unwrap();
        complete(&mut service);
        assert!(service.reply.is_none());
        assert!(!service.busy());
        assert_eq!(service.take_hud_caption(),Some(HudCaptionEvent::Clear));
        assert_eq!(service.take_hud_caption(),None);
    }
    #[test]
    fn explicit_speech_ui_review_is_strict_and_local() {
        use dewpoint_voice::HudPosition;
        let prefs = dewpoint_voice::VoicePrefs::default();
        let custom = dewpoint_voice::VoicePrefs { wake_word: "opal assistant".into(), ..Default::default() };
        assert_eq!(SpeechUiIntent::parse("Puffco, move the HUD to the top center", &prefs), Some(SpeechUiIntent::Move(HudPosition::TopCenter)));
        assert_eq!(SpeechUiIntent::parse("opal assistant move hud 2 pixels left", &custom), Some(SpeechUiIntent::Nudge(-2,0)));
        assert_eq!(SpeechUiIntent::parse("Puffco take me home", &prefs), Some(SpeechUiIntent::Page(0)));
        assert_eq!(SpeechUiIntent::parse("Puffco could you open setings", &prefs), Some(SpeechUiIntent::Page(6)));
        assert_eq!(SpeechUiIntent::parse("Carta take me home", &prefs), None);
        assert_eq!(SpeechUiIntent::parse("open appearance", &prefs), Some(SpeechUiIntent::Page(7)));
        for rejected in ["start session", "stop session", "boost", "set temperature to 500", "mute microphone", "move HUD top left and start session", "move hud 0 pixels left", "unrelated conversation"] {
            assert_eq!(SpeechUiIntent::parse(rejected, &prefs),None,"{rejected}");
        }
        let mut service=AiService::new(fixture(InstallState::Installed),None);
        service.request_speech_checked_with(JobKind::RecordSpeech,|_,_|Ok("move hud to the top center".into()),|_|fixture(InstallState::Installed));
        complete(&mut service);
        assert_eq!(service.speech_review.as_deref(),Some("move hud to the top center"));
        service.discard_hud_caption();
        assert!(service.speech_review.is_none());
        service.request_speech_checked_with(JobKind::Transcribe,|_,_|Ok("move hud to the top center".into()),|_|fixture(InstallState::Installed));
        complete(&mut service);
        assert!(service.speech_review.is_none(),"WAV files are never command proposals");
    }
    #[test]
    fn navigation_discards_late_caption_but_keeps_explicit_result_card() {
        let mut service=AiService::new(fixture(InstallState::Installed),None);
        let (release,wait)=mpsc::channel();
        let (entered,started)=mpsc::channel();
        service.request_speech_checked_with(JobKind::Transcribe,move|_,_|{
            entered.send(()).unwrap();wait.recv_timeout(Duration::from_secs(2)).unwrap();
            Ok("Explicit WAV result".into())
        },|_|fixture(InstallState::Installed));
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        service.discard_hud_caption();
        assert_eq!(service.take_hud_caption(),Some(HudCaptionEvent::Clear));
        release.send(()).unwrap();complete(&mut service);
        assert!(service.notice.as_ref().unwrap().text.contains("Explicit WAV result"));
        assert!(service.reply.is_none());
        assert_eq!(service.take_hud_caption(),None,"late completion must not open a stale HUD caption");
    }
    #[test]
    fn one_shot_caption_event_reaches_shared_hud_state_without_action() {
        let mut state=State::default();
        let mut service=AiService::new(fixture(InstallState::Installed),None);
        service.request_speech_checked_with(JobKind::Transcribe,|_,_|Ok("start session now".into()),|_|fixture(InstallState::Installed));
        complete(&mut service);
        state.apply_ai_hud_caption(service.take_hud_caption().unwrap());
        let now=std::time::Instant::now();
        let line=state.hud_subtitle.current(now).unwrap();
        assert_eq!(line.kind,crate::hud_native::HudSubtitleKind::AiTranscript);
        assert_eq!(line.text,"start session now");
        assert_eq!(state.bridge.pending_count(),0);
        assert!(state.hud_subtitle.current(now+crate::hud_native::HUD_SUBTITLE_HOLD).is_none());
        state.apply_ai_hud_caption(HudCaptionEvent::Reply("Read-only assistance".into()));
        assert_eq!(state.hud_subtitle.current(std::time::Instant::now()).unwrap().kind,crate::hud_native::HudSubtitleKind::AiReply);
        state.apply_ai_hud_caption(HudCaptionEvent::Clear);
        assert!(state.hud_subtitle.current(std::time::Instant::now()).is_none());
        assert_eq!(state.bridge.pending_count(),0);
    }
    #[test]
    fn refine_161_ai_search() {
        for query in ["files","downloaded files","uninstall","installed files","downloads","model management"] {
            let mut state = State::default();
            state.page(6);
            state.ai = Some(AiService::new(fixture(InstallState::Installed),None));
            let mut rt = rune::Runtime::new(state,view,(720.,520.),rune::Env::new(true,1.));
            rt.frame(0.);
            rt.click("settings-search");
            rt.ime(rune::Ime::Commit(query.into()));
            rt.frame(0.1);
            assert!(rt.find("search-section-voice").is_some(),"{query}");
            rt.click("search-section-voice");
            rt.frame(0.4);
            let elements=rt.elements();
            let file=elements.iter().find(|e| !e.exiting && e.key.as_deref()==Some("ai-refresh"));
            assert!(file.is_some_and(|e|e.visible[3] + 1. >= e.rect[3]),"{query}");
            assert_eq!(rt.state.bridge.pending_count(),0);
        }
    }


}

#[cfg(test)]
mod local_speech_ui_tests {
    use super::*;
    #[test]
    fn preview_cannot_admit_microphone_recording() {
        assert!(recording_endpoint(&State::default()).is_none());
    }
}
