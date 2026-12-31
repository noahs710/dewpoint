//! Explicit caller-owned --live host for the existing API and voice services.
//! Construct only inside the future EngineSession owner after it has admitted
//! --live and separately approved the loopback control API/microphone/online
//! recognition choices. Preview and SimulatorOnly must never receive Engine.
//! Constructor only spawns an inert command actor: no listener, device, Store,
//! microphone or input enumeration is opened automatically. Unit tests use fake
//! driver receipts and do not construct the actual driver.
use crate::service_lifecycle::{
    ApiConfig, ApiPublication, Denied, Effect, InputReceipt, Phase, ServiceAdmission, ServiceKind,
    ServiceLifecycle, StartFailure, StopEvidence, Ticket, Transition, VoiceConfig, VoiceProvider, VoiceRoute,
};
use dewpoint_api::{ApiServer, server::ApiStopOutcome};
use dewpoint_core::{engine::Engine, snapshot::Snapshot};
use dewpoint_voice::{InputDevice, VoiceEngine, VoiceEvent, VoicePrefs, VoiceReviewDecision, VoiceReviewDecisionEvent, VoiceReviewEvent, VoiceStopEvidence, VoiceStatus};
#[cfg(test)]
use dewpoint_voice::{VoiceStartEvidence,VoiceStartMode};
use std::{
    collections::VecDeque,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{
    runtime::Handle,
    sync::{broadcast, mpsc, oneshot},
    task::JoinHandle,
};

/// A manual or already auto-resolved endpoint must still be enumerated exactly.
/// There is no Windows-default/name fallback when an endpoint vanishes.
fn resolve_local_input(saved: &str, inputs: &[InputDevice]) -> Result<String, String> {
    let valid = |d: &&InputDevice| !d.id.trim().is_empty() && d.id.len() <= 4096 && !d.id.chars().any(char::is_control);
    let mut matches = inputs.iter().filter(|d| dewpoint_voice::same_input_endpoint(&d.id,saved)).filter(valid);
    let device = matches.next().ok_or_else(|| "Selected microphone is unavailable. Choose a different microphone in Settings; no fallback was opened.".to_string())?;
    if matches.next().is_some() { return Err("Microphone identity is ambiguous; select an exact input.".into()); }
    Ok(device.id.clone())
}
async fn local_input_endpoint(saved: &str) -> Result<String, StartFailure> {
    let inputs = tokio::task::spawn_blocking(dewpoint_voice::input_devices_checked).await
        .map_err(|e| StartFailure::Absent(format!("Microphone enumeration worker failed: {e}")))?
        .map_err(|e| StartFailure::Absent(format!("Microphone enumeration failed: {e}")))?;
    resolve_local_input(saved, &inputs).map_err(StartFailure::Absent)
}
async fn resolve_auto_input_endpoint() -> Result<String, StartFailure> {
    // Bound UI startup even if an OS metadata/meter call unexpectedly stalls.
    // This blocking task never opens any audio streams or retains PCM.
    let selection = tokio::time::timeout(std::time::Duration::from_secs(4),
        tokio::task::spawn_blocking(dewpoint_voice::auto_input_endpoint_checked)).await
        .map_err(|_| StartFailure::Absent("Automatic microphone selection timed out. Select an exact input manually; no microphone was opened.".into()))?
        .map_err(|e| StartFailure::Absent(format!("Automatic microphone worker failed: {e}")))?
        .map_err(StartFailure::Absent)?;
    // Identity must survive the meter query until the one capture is opened.
    local_input_endpoint(&selection).await
}

#[cfg(test)]
#[test]
fn local_input_resolves_exact_saved_or_auto_resolved_endpoint_only() {
    fn input(id: &str, default: bool) -> InputDevice { InputDevice {id:id.into(),name:id.into(),is_default:default} }
    let inputs = vec![input("other", false),input("default", true)];
    assert_eq!(resolve_local_input("other",&inputs).unwrap(),"other");
    assert!(resolve_local_input("missing",&inputs).is_err());
    assert!(resolve_local_input("",&inputs).is_err());
    assert!(resolve_local_input("same",&[input("same",true),input("same",false)]).is_err());
    let raw="{0.0.1.00000000}.{01234567-89ab-cdef-0123-456789abcdef}";
    let legacy=format!(r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\AudioInput\TokenEnums\MMAudioIn\{raw}");
    let different="{0.0.1.00000000}.{01234567-89ab-cdef-0123-456789abcdee}";
    assert_eq!(resolve_local_input(&legacy,&[input(raw,false),input(different,true)]).unwrap(),raw);
    assert!(resolve_local_input(&legacy,&[input(different,true)]).is_err());
    let fake=format!(r"unverified\{raw}");
    assert!(resolve_local_input(&fake,&[input(raw,true)]).is_err());
    assert!(resolve_local_input(raw,&[input(raw,true),input(&legacy,false)]).is_err());
}
const REQUEST_CAPACITY: usize = 16;
const VOICE_DRAIN_CAP: usize = 64;
type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerOrigin {
    // Neither owns a production live service host. Negative admission fixtures
    // preserve the fail-closed origin checks without constructing these routes.
    #[cfg(test)]
    Preview,
    #[cfg(test)]
    SimulatorOnly,
    CallerOwnedStore,
}
/// Admission gate, not an authentication token. The caller must derive origin
/// from its actual EngineSession mode, never from UI or mutable settings.
#[derive(Debug, Clone, Copy)]
pub struct ExplicitLiveAdmission {
    permissions: ServiceAdmission,
}
impl ExplicitLiveAdmission {
    pub fn from_owner(
        origin: OwnerOrigin,
        explicit_live_flag: bool,
        permissions: ServiceAdmission,
    ) -> Result<Self, HostError> {
        if origin != OwnerOrigin::CallerOwnedStore || !explicit_live_flag {
            return Err(HostError::NotLiveOwner);
        }
        Ok(Self { permissions })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    NotLiveOwner,
    Denied(Denied),
    Protocol(String),
    WorkerClosed,
    WorkerJoin(String),
}
impl From<Denied> for HostError {
    fn from(v: Denied) -> Self {
        Self::Denied(v)
    }
}
#[derive(Debug, Clone)]
pub enum HostRequest {
    Api(Option<ApiConfig>),
    Voice(Option<VoiceConfig>),
    Mute(bool),
    /// Save and apply voice wake/phrase/HUD-offset options live without restarting the recognizer.
    VoicePrefs(VoicePrefs),
    EnumerateInputs,
    Poll,
    /// Explicit retry of unconfirmed voice stop; never restarts capture.
    RetryVoiceRelease,
}
#[derive(Debug, Clone, PartialEq)]
pub struct HostStatus {
    pub api: Phase<ApiConfig>,
    pub voice: Phase<VoiceConfig>,
    pub voice_status: Option<VoiceStatus>,
    pub voice_prefs: VoicePrefs,
    pub closing: bool,
    pub resources_verified_quiescent: bool,
}
#[derive(Debug)]
pub struct HostReply {
    pub status: HostStatus,
    pub result: Result<(), HostError>,
    pub inputs: Option<InputReceipt>,
    pub routes: Vec<VoiceRoute>,
    /// A service transition was observed but publishing its core API status failed.
    /// The caller must not silently treat this as a synchronized Snapshot.
    pub api_publication_errors: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct HostShutdown {
    pub status: HostStatus,
    pub actor_joined: bool,
    pub error: Option<HostError>,
    pub api_publication_errors: Vec<String>,
}
impl HostShutdown {
    /// Only then release the service-owned Engine clone and begin EngineSession drain/quit.
    pub fn safe_to_drain_engine(&self) -> bool {
        self.actor_joined && self.status.resources_verified_quiescent && self.error.is_none()
    }
}
struct VoiceBatch {
    generation: Ticket,
    status: VoiceStatus,
    events: Vec<VoiceEvent>,
    reviews: Vec<VoiceReviewEvent>,
    decisions: Vec<VoiceReviewDecisionEvent>,
    review_invalidated:bool,
    review_snapshot: Arc<Snapshot>,
}
/// Internal phase executor. None of these methods are exposed to UI, so a caller
/// cannot manufacture a service Effect or skip lifecycle ticket/admission checks.
trait ServiceDriver: Send + 'static {
    /// Legacy Windows coverage is isolated to an inert fake driver; the real
    /// driver and production build never declare this test capability.
    #[cfg(test)]
    fn legacy_voice_fixture(&self)->bool {false}
    fn start_api(&mut self, config: ApiConfig) -> BoxFuture<'_, Result<ApiConfig, StartFailure>>;
    fn stop_api(&mut self) -> BoxFuture<'_, StopEvidence>;
    fn start_voice(
        &mut self,
        generation: Ticket,
        config: VoiceConfig,
    ) -> BoxFuture<'_, Result<VoiceStatus, StartFailure>>;
    fn stop_voice(&mut self) -> BoxFuture<'_, StopEvidence>;
    fn mute_voice(
        &mut self,
        generation: Ticket,
        muted: bool,
    ) -> BoxFuture<'_, Result<VoiceStatus, String>>;
    fn voice_prefs(&self) -> VoicePrefs;
    fn set_voice_prefs(&mut self, prefs: VoicePrefs) -> Result<VoicePrefs, String>;
    fn inputs(&mut self) -> BoxFuture<'_, Result<Vec<InputDevice>, String>>;
    fn publish(&self, p: ApiPublication) -> BoxFuture<'_, Result<(), String>>;
    fn snapshot(&self) -> std::sync::Arc<Snapshot>;
    fn poll_voice(&mut self) -> Option<VoiceBatch>;
    fn handles_released(&self) -> bool;
}
struct VoiceOwned {
    generation: Ticket,
    engine: VoiceEngine,
    commands: Option<broadcast::Receiver<VoiceEvent>>,
    reviews: Option<broadcast::Receiver<VoiceReviewEvent>>,
    decisions: Option<broadcast::Receiver<VoiceReviewDecisionEvent>>,
    review_context_changed_at: std::time::Instant,
    stop_context_changed_at:std::time::Instant,
    active_stop_context_changed_at:std::time::Instant,
    lighting_context_changed_at:std::time::Instant,
    local: bool,
    backend_status: String,
    decoder: Option<dewpoint_rune_preview::speech_worker::Decoder>,
    last_review_snapshot: Option<Arc<Snapshot>>,
}
fn vocabulary_terms(snapshot: &Snapshot, prefs: &VoicePrefs) -> String {
    let mut terms = prefs.vocabulary.clone();
    terms.extend(prefs.aliases.keys().take(12).cloned());
    terms.extend(
        snapshot
            .profiles
            .iter()
            .take(4)
            .map(|p| p.name.chars().take(64).collect::<String>()),
    );
    // Append only navigation nouns after owner vocabulary/profile words.
    // Never add command examples or action verbs to model prompts.
    terms.extend(["accessibility", "diagnostics", "hands free", "captions", "microphone", "navigation"]
        .into_iter().map(str::to_owned));
    dewpoint_ai::speech::vocabulary_hint(terms.iter().map(String::as_str))
}
impl VoiceOwned {
    fn apply_prefs(&mut self, resolved: VoicePrefs) {
        let previous = self.engine.prefs();
        if previous == resolved { return; }
        let reset_receiver = !previous.same_recognition_options(&resolved);
        if reset_receiver { self.commands = None; self.reviews = None; self.decisions=None; self.review_context_changed_at=std::time::Instant::now(); self.stop_context_changed_at=self.review_context_changed_at; self.active_stop_context_changed_at=self.review_context_changed_at; self.lighting_context_changed_at=self.review_context_changed_at; }
        self.engine.set_prefs(resolved);
        if reset_receiver && !self.engine.is_muted() {
            self.commands = Some(self.engine.subscribe_commands());
            if self.local { self.reviews = Some(self.engine.subscribe_reviews()); self.decisions=Some(self.engine.subscribe_review_decisions()); }
        }
    }
}
/// A connection/profile/session change between host polls invalidates queued
/// review utterances. A model transcript cannot be rebound to a new target.
fn same_stop_capture_context(before:&Snapshot,after:&Snapshot)->bool {
    use dewpoint_core::engine::PhysicalDeviceScope;
    PhysicalDeviceScope::from_snapshot(before)==PhysicalDeviceScope::from_snapshot(after)
        && before.connection.status==after.connection.status
        && before.connection.device_id==after.connection.device_id
        && before.live.temp_display_epoch==after.live.temp_display_epoch
        && before.active_slot==after.active_slot
        && before.device.as_ref().map(|d|d.chamber)==after.device.as_ref().map(|d|d.chamber)
        && before.settings.emergency_cutoff==after.settings.emergency_cutoff
        && before.settings.emergency_cutoff_f==after.settings.emergency_cutoff_f
        && before.scan.scanning==after.scan.scanning
        && before.profiles==after.profiles
}
// Wake-free Stop is not carried across session boundaries. Unlike an
// ordinary physical review, live changes in target/time during a run do not
// invalidate an otherwise matching active session's Stop request.
fn same_active_stop_capture_context(before:&Snapshot,after:&Snapshot)->bool {
    same_stop_capture_context(before,after)
        && crate::service_lifecycle::active_stop_session(before)==crate::service_lifecycle::active_stop_session(after)
        && before.session.started_at==after.session.started_at
}
fn same_review_capture_context(before:&Snapshot,after:&Snapshot)->bool {
    same_stop_capture_context(before,after)
        && before.session.active==after.session.active
        && before.session.curve_run==after.session.curve_run
        && before.curve_run.is_some()==after.curve_run.is_some()
        && before.live.heating==after.live.heating
        && before.session.started_at==after.session.started_at
        && (!before.live.heating||(before.live.target_f==after.live.target_f&&before.live.total_s==after.live.total_s))
}
// Only decision-relevant stable lighting fields; animation frame/progress
// and telemetry timestamp are not context changes.
fn same_lighting_capture_context(before:&Snapshot,after:&Snapshot)->bool {
    before.led.kind==after.led.kind && before.led.color==after.led.color
        && before.lantern.kind==after.lantern.kind && before.lantern.color==after.lantern.color
        && before.led.params==after.led.params && before.led.palettes==after.led.palettes
        && before.led.capabilities==after.led.capabilities && before.lantern.active==after.lantern.active
        && before.live.lantern_on==after.live.lantern_on && before.live.state==after.live.state
        && before.live.stale==after.live.stale && before.led.active_show==after.led.active_show
        && before.led.brightness==after.led.brightness && before.led.stealth==after.led.stealth
        && before.device.as_ref().map(|d|(d.brightness,d.stealth,d.fw_api))
            ==after.device.as_ref().map(|d|(d.brightness,d.stealth,d.fw_api))
}
fn local_voice_prefs(prefs:VoicePrefs)->VoicePrefs {
    prefs.sanitized()
}
struct LiveDriver {
    engine: Engine,
    api: Option<ApiServer>,
    voice: Option<VoiceOwned>,
    voice_prefs: VoicePrefs,
}
fn voice_prefs_path() -> std::path::PathBuf {
    dewpoint_core::store::data_dir().join("voice.json")
}
impl LiveDriver {
    fn new(engine: Engine) -> Self {
        Self {
            engine,
            api: None,
            voice: None,
            voice_prefs: local_voice_prefs(VoicePrefs::load(&voice_prefs_path())),
        }
    }
}
impl ServiceDriver for LiveDriver {
    fn start_api(&mut self, config: ApiConfig) -> BoxFuture<'_, Result<ApiConfig, StartFailure>> {
        Box::pin(async move {
            if self.api.is_some() {
                return Err(StartFailure::Unconfirmed(
                    "API owner already holds a listener".into(),
                ));
            }
            let server = ApiServer::start_with_writes(self.engine.clone(), config.port, config.writes_enabled)
                .await
                .map_err(|e| StartFailure::Absent(e.to_string()))?;
            // Both mode and port are part of the local start intent. Deny a
            // mismatched listener by closing it before reporting any success.
            let actual = ApiConfig { port: server.port(), writes_enabled: server.writes_enabled() };
            if server.addr.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                || actual != config
            {
                let result = server.stop_checked().await;
                return Err(if result == ApiStopOutcome::Released {
                    StartFailure::Absent("Unexpected API binding or write policy was closed".into())
                } else {
                    StartFailure::Unconfirmed(format!("Unexpected API binding cleanup: {result:?}"))
                });
            }
            self.api = Some(server);
            Ok(actual)
        })
    }
    fn stop_api(&mut self) -> BoxFuture<'_, StopEvidence> {
        Box::pin(async move {
            let Some(server) = self.api.take() else {
                return StopEvidence::Unconfirmed(
                    "API owner has no matching listener handle".into(),
                );
            };
            match server.stop_checked().await {
                ApiStopOutcome::Released => StopEvidence::VerifiedReleased,
                other => StopEvidence::Unconfirmed(format!("API shutdown not verified: {other:?}")),
            }
        })
    }
    fn start_voice(
        &mut self,
        generation: Ticket,
        config: VoiceConfig,
    ) -> BoxFuture<'_, Result<VoiceStatus, StartFailure>> {
        Box::pin(async move {
            if self.voice.is_some() {
                return Err(StartFailure::Unconfirmed(
                    "Previous voice owner is still retained".into(),
                ));
            }
            let snap = self.engine.snapshot();
            let decoder_updates;
            let backend_status;
            let engine = match config.provider {
                // Independent hard gate: even if a legacy request somehow
                // reaches this driver, it acquires neither SAPI nor WinRT,
                // microphone capture, model resources or network access.
                VoiceProvider::Windows => return Err(StartFailure::Absent(
                    "The legacy Windows voice provider is disabled. Enable local Whisper in Settings.".into()
                )),
                VoiceProvider::LocalWhisper(model) => {
                    let saved_endpoint = config.input_id;
                    if config.online_dictation {
                        return Err(StartFailure::Absent("Online voice recognition is disabled; nothing was opened.".into()));
                    }
                    if snap.settings.voice_input.as_ref().map(|v| v.id.as_str()) != saved_endpoint.as_deref() {
                        return Err(StartFailure::Absent("Selected local voice microphone changed; nothing was opened.".into()));
                    }
                    let initial_manual = match saved_endpoint.as_deref() {
                        Some(id) => Some(local_input_endpoint(id).await?),
                        None => None,
                    };
                    let dir = dewpoint_ai::store::ai_dir();
                    let status = dewpoint_ai::status_in(&dir);
                    if !status.feature_available(dewpoint_ai::store::Feature::Speech) || status.speech_model != model {
                        return Err(StartFailure::Absent("Enable and install the selected verified Whisper speech tier before starting local voice.".into()));
                    }
                    // Verify the pinned runtime and the complete model once,
                    // before capture. Large model hashing is off both UI and
                    // asynchronous device workers; never rehash on a poll.
                    let verify_dir = dir.clone();
                    let verified_files = tokio::task::spawn_blocking(move || {
                        dewpoint_ai::store::verify_whisper_runtime_and_model(&verify_dir, model, &|| false)
                    }).await.map_err(|e| StartFailure::Absent(format!("Local speech verification worker failed: {e}")))?
                        .map_err(|e| StartFailure::Absent(format!("Local speech verification failed: {e}")))?;
                    use dewpoint_ai::speech_acceleration::{self, SpeechAcceleration};
                    use dewpoint_rune_preview::speech_worker::{Decoder, VulkanSpeechSelection};
                    let acceleration = status.speech_acceleration;
                    let current_ai = dewpoint_ai::store::load_config_in(&dir);
                    if !current_ai.speech_enabled || current_ai.speech_model != model || current_ai.speech_acceleration != acceleration {
                        return Err(StartFailure::Absent("Local speech preferences changed during model verification. Nothing was opened.".into()));
                    }
                    // Only this explicitly requested startup may run the verified
                    // GPU prewarm. The worker consumes that synthetic reply itself.
                    // Auto fallback is confined here, before microphone capture.
                    let selection = if acceleration == SpeechAcceleration::Cpu {
                        Err("CPU selected.")
                    } else {
                        speech_acceleration::qualify(&dir, model, acceleration)
                            .and_then(|e| VulkanSpeechSelection::new(model, e.adapter_key, e.reserve_bytes))
                    };
                    let cpu_decoder = || Decoder::start(&dir, model).map_err(|_| StartFailure::Absent("Could not launch the local CPU speech worker.".into()));
                    let (decoder, selected_backend) = match selection {
                        Ok(selection) => {
                            let gpu_dir = dir.clone();
                            let result = tokio::task::spawn_blocking(move || Decoder::start_vulkan_experimental(&gpu_dir, model, selection))
                                .await.map_err(|_| StartFailure::Absent("GPU initialization task failed; microphone remains off.".into()))?;
                            match result {
                                Ok(decoder) => (decoder, String::from("Local Whisper | GPU (Vulkan verified)")),
                                Err(_) if acceleration == SpeechAcceleration::Auto =>
                                    (cpu_decoder()?, String::from("Local Whisper | CPU (Auto: GPU startup or memory gate failed)")),
                                Err(_) => return Err(StartFailure::Absent("Selected GPU could not pass the verified runtime, adapter, memory or prewarm gate. Microphone remains off.".into())),
                            }
                        }
                        Err(reason) if acceleration == SpeechAcceleration::Gpu => return Err(StartFailure::Absent(format!("GPU unavailable: {reason} Microphone remains off."))),
                        Err(reason) if acceleration == SpeechAcceleration::Auto =>
                            (cpu_decoder()?, format!("Local Whisper | CPU (Auto: {reason})")),
                        Err(_) => (cpu_decoder()?, String::from("Local Whisper | CPU")),
                    };
                    backend_status = selected_backend;
                    // Check Auto consent again before sampling endpoint metadata/meter
                    // values. The selection is pinned only once, after model verification.
                    if self.engine.snapshot().settings.voice_input.as_ref().map(|v|v.id.as_str()) != saved_endpoint.as_deref() {
                        return Err(StartFailure::Absent("Microphone preference changed before selection; nothing was opened.".into()));
                    }
                    let endpoint = match initial_manual.as_deref() {
                        Some(id) => local_input_endpoint(id).await?,
                        None => resolve_auto_input_endpoint().await?,
                    };
                    let current = self.engine.snapshot();
                    let config = dewpoint_ai::store::load_config_in(&dir);
                    if initial_manual.as_ref().is_some_and(|id|!dewpoint_voice::same_input_endpoint(id,&endpoint)) || current.settings.voice_input.as_ref().map(|v| v.id.as_str()) != saved_endpoint.as_deref()
                        || !config.speech_enabled || config.speech_model != model || config.speech_acceleration != acceleration {
                        return Err(StartFailure::Absent("Selected local microphone or speech model changed during verification; nothing was opened.".into()));
                    }
                    // The resolved wake options remain device-family specific,
                    // even if the owner connected a different device while hashing.
                    let prefs = self.voice_prefs.for_family(current.device_family() == dewpoint_core::fields::DeviceFamily::Carta);
                    decoder.set_vocabulary(&vocabulary_terms(&current, &prefs));
                    decoder_updates = Some(decoder.clone());
                    use dewpoint_ai::catalog::SpeechModel;
                    let caption_mode = match model {
                        SpeechModel::TinyFast => dewpoint_voice::LocalCaptionMode::Responsive,
                        SpeechModel::BaseBalanced => dewpoint_voice::LocalCaptionMode::LongPhrases,
                        SpeechModel::SmallAccuracy => dewpoint_voice::LocalCaptionMode::FinalOnly,
                    };
                    VoiceEngine::start_local_scored_transcriber_with_captions(endpoint, prefs, caption_mode, move |pcm, rate, wake, cancel| {
                        let _held_verified_files = &verified_files;
                        // The app prevents model changes while this worker is
                        // owned. Also reject an external model/preference change
                        // rather than silently using another tier's transcript.
                        let matches_model = || {
                            let c = dewpoint_ai::store::load_config_in(&dir);
                            c.speech_enabled && c.speech_model == model && c.speech_acceleration == acceleration
                        };
                        if !matches_model() { return Err("Local speech preference changed; stop the microphone before changing its tier or backend.".into()); }
                        let text = decoder.decode(&dir, model, pcm, rate, wake, cancel)?;
                        if !matches_model() { return Err("Local speech preference changed during transcription; transcript discarded.".into()); }
                        Ok(text)
                    }).map_err(StartFailure::Absent)?
                }
            };
            let commands = engine.subscribe_commands();
            let local=config.provider.is_local();
            let reviews=local.then(||engine.subscribe_reviews());
            let decisions=local.then(||engine.subscribe_review_decisions());
            let mut status = engine.status();
            status.engine = backend_status.clone();
            self.voice = Some(VoiceOwned {
                generation,
                engine,
                commands: Some(commands),
                reviews,decisions,local,
                backend_status,
                decoder: decoder_updates,
                review_context_changed_at:std::time::Instant::now(),
                stop_context_changed_at:std::time::Instant::now(),
                active_stop_context_changed_at:std::time::Instant::now(),
                lighting_context_changed_at:std::time::Instant::now(),
                last_review_snapshot: local.then(||self.engine.snapshot()),
            });
            // Starting/Error/NoMic is honest observed state, not proof of permission or listening.
            Ok(status)
        })
    }
    fn stop_voice(&mut self) -> BoxFuture<'_, StopEvidence> {
        Box::pin(async move {
            let Some(mut owned) = self.voice.take() else {
                return StopEvidence::Unconfirmed(
                    "Voice owner has no matching worker handle".into(),
                );
            };
            // Old recognition events must never survive a stop/reconfiguration.
            owned.commands = None;
            owned.reviews = None;
            owned.decisions=None;
            let stopped = tokio::task::spawn_blocking(move || {
                let receipt = owned.engine.stop_checked();
                (owned, receipt)
            })
            .await;
            match stopped {
                Ok((owned, receipt)) if receipt.verified_released() => {
                    drop(owned);
                    StopEvidence::VerifiedReleased
                }
                Ok((owned, receipt)) => {
                    self.voice = Some(owned);
                    StopEvidence::Unconfirmed(format!(
                        "Voice release not verified: {receipt:?}; old worker retained"
                    ))
                }
                Err(error) => StopEvidence::Unconfirmed(format!("Voice stop task failed: {error}")),
            }
        })
    }
    fn mute_voice(
        &mut self,
        generation: Ticket,
        muted: bool,
    ) -> BoxFuture<'_, Result<VoiceStatus, String>> {
        Box::pin(async move {
            let owned = self.voice.as_mut().ok_or("Voice worker is unavailable")?;
            if owned.generation != generation {
                return Err("Voice worker generation changed".into());
            }
            // Reset the broadcast receiver on EVERY explicit mute/unmute. A queued
            // phrase from before mute must not become a post-unmute command.
            owned.commands = None;
            owned.reviews = None;
            owned.decisions=None;
            owned.review_context_changed_at=std::time::Instant::now();
            owned.stop_context_changed_at=owned.review_context_changed_at;
            owned.active_stop_context_changed_at=owned.review_context_changed_at;
            owned.lighting_context_changed_at=owned.review_context_changed_at;
            if !muted {
                owned.commands = Some(owned.engine.subscribe_commands());
                if owned.local { owned.reviews = Some(owned.engine.subscribe_reviews()); owned.decisions=Some(owned.engine.subscribe_review_decisions()); }
            }
            owned.engine.set_muted(muted);
            if owned.engine.is_muted() != muted {
                owned.commands = None;
                owned.reviews = None;
                owned.decisions=None;
                return Err("Voice mute request did not commit to current worker".into());
            }
            Ok(owned.engine.status()) // logical mute acceptance, not OS release proof
        })
    }
    fn voice_prefs(&self) -> VoicePrefs {
        self.voice_prefs.clone()
    }
    fn set_voice_prefs(&mut self, prefs: VoicePrefs) -> Result<VoicePrefs, String> {
        let prefs = local_voice_prefs(prefs);
        if prefs != self.voice_prefs {
            prefs
                .save(&voice_prefs_path())
                .map_err(|e| format!("Could not save voice options: {e}"))?;
            self.voice_prefs = prefs.clone();
        }
        let carta = self.engine.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta;
        if let Some(owned) = self.voice.as_mut() {
            owned.apply_prefs(prefs.for_family(carta));
        }
        Ok(prefs)
    }
    fn inputs(&mut self) -> BoxFuture<'_, Result<Vec<InputDevice>, String>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(dewpoint_voice::input_devices_checked)
                .await
                .map_err(|e| format!("Microphone enumeration worker failed: {e}"))?
        })
    }
    fn publish(&self, p: ApiPublication) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.engine.call(p.op()).await.map_err(|e| e.to_string()) })
    }
    fn snapshot(&self) -> std::sync::Arc<Snapshot> {
        self.engine.snapshot()
    }
    fn poll_voice(&mut self) -> Option<VoiceBatch> {
        let review_snapshot=self.engine.snapshot();
        let carta = review_snapshot.device_family() == dewpoint_core::fields::DeviceFamily::Carta;
        let resolved = self.voice_prefs.for_family(carta);
        let vocabulary = vocabulary_terms(&review_snapshot, &resolved);
        let owned = self.voice.as_mut()?;
        owned.apply_prefs(resolved);
        if let Some(decoder) = &owned.decoder {
            decoder.set_vocabulary(&vocabulary);
        }
        let mut status = owned.engine.status();
        status.engine = owned.backend_status.clone();
        let mut review_invalidated=false;
        if owned.local {
            if owned.last_review_snapshot.as_ref().is_none_or(|before|!same_active_stop_capture_context(before,&review_snapshot)) {
                owned.active_stop_context_changed_at=std::time::Instant::now();
            }
            if owned.last_review_snapshot.as_ref().is_none_or(|before|!same_lighting_capture_context(before,&review_snapshot)) {
                owned.lighting_context_changed_at=std::time::Instant::now();
            }
            if owned.last_review_snapshot.as_ref().is_none_or(|before|!same_review_capture_context(before,&review_snapshot)) {
                owned.review_context_changed_at=std::time::Instant::now();
                review_invalidated=true;
                // A genuine start may enter warmup while the owner's grace
                // Stop is being spoken/decoded. Preserve only this narrowly
                // typed stop across that transition, never across identity,
                // slot/chamber/profile or safety-policy changes.
                let stop_context_changed=owned.last_review_snapshot.as_ref().is_none_or(|before|!same_stop_capture_context(before,&review_snapshot));
                if stop_context_changed {
                    owned.stop_context_changed_at=owned.review_context_changed_at;
                    if owned.reviews.is_some() {owned.reviews=Some(owned.engine.subscribe_reviews());}
                }
                if owned.decisions.is_some(){owned.decisions=Some(owned.engine.subscribe_review_decisions());}
            }
            owned.last_review_snapshot=Some(review_snapshot.clone());
        }
        let mut events = Vec::new();
        let mut reviews = Vec::new();
        let mut decisions=Vec::new();
        if owned.engine.is_muted() {
            owned.commands = None;
            owned.reviews = None;
            owned.decisions=None;
        }
        if let Some(rx) = owned.commands.as_mut() {
            for _ in 0..VOICE_DRAIN_CAP {
                match rx.try_recv() {
                    Ok(event) => events.push(event),
                    Err(
                        broadcast::error::TryRecvError::Empty
                        | broadcast::error::TryRecvError::Closed,
                    ) => break,
                    // Never route an ambiguous sequence after lag. Replace receiver
                    // on next poll with fresh events; no historical commands replay.
                    Err(broadcast::error::TryRecvError::Lagged(_)) => {
                        events.clear();
                        owned.commands = Some(owned.engine.subscribe_commands());
                        // Cross-channel ordering is unknown after a command lag.
                        // Discard any queued (separate) local manual reviews too.
                        if owned.local { owned.reviews=Some(owned.engine.subscribe_reviews()); owned.decisions=Some(owned.engine.subscribe_review_decisions()); review_invalidated=true; }
                        break;
                    }
                }
            }
        }
        if let Some(rx)=owned.reviews.as_mut() {
            for _ in 0..VOICE_DRAIN_CAP {
                match rx.try_recv() {
                    Ok(review)=>reviews.push(review),
                    Err(broadcast::error::TryRecvError::Empty|broadcast::error::TryRecvError::Closed)=>break,
                    Err(broadcast::error::TryRecvError::Lagged(_))=>{
                        // Do not navigate from an ambiguous sequence.
                        reviews.clear(); review_invalidated=true;
                        owned.reviews=Some(owned.engine.subscribe_reviews());
                        owned.decisions=Some(owned.engine.subscribe_review_decisions());
                        break;
                    }
                }
            }
        }
        if let Some(rx)=owned.decisions.as_mut() {
            for _ in 0..VOICE_DRAIN_CAP {
                match rx.try_recv() {
                    Ok(decision)=>decisions.push(decision),
                    Err(broadcast::error::TryRecvError::Empty|broadcast::error::TryRecvError::Closed)=>break,
                    Err(broadcast::error::TryRecvError::Lagged(_))=>{
                        decisions.clear();review_invalidated=true;
                        owned.decisions=Some(owned.engine.subscribe_review_decisions());
                        break;
                    }
                }
            }
        }
        // A context switch during capture/inference must not rebind the old
        // utterance to the new current device. Conservative onset includes the
        // capture buffer and pre-roll; repeat if identity/readback changed.
        reviews.retain(|r| {
            let changed=match r.stop_evidence {
                VoiceStopEvidence::FollowupAfterStart=>owned.stop_context_changed_at,
                VoiceStopEvidence::ActiveSessionStop=>owned.active_stop_context_changed_at,
                _=>owned.review_context_changed_at,
            };
            r.utterance_started_at>changed && (!crate::service_lifecycle::is_absolute_voice_lighting(&r.command)
                || r.utterance_started_at>owned.lighting_context_changed_at)
        });
        decisions.retain(|r|r.utterance_started_at>owned.review_context_changed_at);
        Some(VoiceBatch {
            generation: owned.generation,
            status,
            events,
            reviews,
            decisions,review_invalidated,
            review_snapshot,
        })
    }
    fn handles_released(&self) -> bool {
        self.api.is_none() && self.voice.is_none()
    }
}
struct Coordinator<D: ServiceDriver> {
    driver: D,
    lifecycle: ServiceLifecycle,
    voice_prefs: VoicePrefs,
}
impl<D: ServiceDriver> Coordinator<D> {
    fn new(driver: D, admission: ServiceAdmission) -> Self {
        let voice_prefs = driver.voice_prefs();
        let lifecycle=ServiceLifecycle::for_explicitly_owned_host(admission);
        #[cfg(test)]
        let lifecycle={
            let mut life=lifecycle;
            if driver.legacy_voice_fixture(){life.allow_legacy_voice_fixture();}
            life
        };
        Self { driver, lifecycle, voice_prefs }
    }
    fn status(&self) -> HostStatus {
        HostStatus {
            api: self.lifecycle.phase_api().clone(),
            voice: self.lifecycle.phase_voice().clone(),
            voice_status: self.lifecycle.voice_status().cloned(),
            voice_prefs: self.voice_prefs.clone(),
            closing: self.lifecycle.is_closing(),
            resources_verified_quiescent: self.lifecycle.verified_quiescent()
                && self.driver.handles_released(),
        }
    }
    fn empty_reply(&self) -> HostReply {
        HostReply {
            status: self.status(),
            result: Ok(()),
            inputs: None,
            routes: Vec::new(),
            api_publication_errors: Vec::new(),
        }
    }
    async fn transition(
        &mut self,
        tr: Transition,
        queue: &mut VecDeque<Effect>,
        reply: &mut HostReply,
    ) -> Result<(), HostError> {
        if !tr.matched {
            return Err(HostError::Protocol(
                "Service receipt did not match the serialized request".into(),
            ));
        }
        if let Some(p) = tr.api_publication {
            if let Err(e) = self.driver.publish(p).await {
                reply.api_publication_errors.push(e);
            }
        }
        queue.extend(tr.effects);
        Ok(())
    }
    async fn effects(
        &mut self,
        effects: Vec<Effect>,
        reply: &mut HostReply,
    ) -> Result<(), HostError> {
        let mut queue = VecDeque::from(effects);
        while let Some(effect) = queue.pop_front() {
            let tr = match effect {
                Effect::StartApi { ticket, config } => {
                    let result = self.driver.start_api(config).await;
                    self.lifecycle.complete_api_start(ticket, result)?
                }
                Effect::StopApi { ticket } => {
                    let evidence = self.driver.stop_api().await;
                    self.lifecycle.complete_api_stop(ticket, evidence)?
                }
                Effect::StartVoice { ticket, config } => {
                    let result = self.driver.start_voice(ticket, config).await;
                    self.lifecycle.complete_voice_start(ticket, result)?
                }
                Effect::StopVoice { ticket } => {
                    let evidence = self.driver.stop_voice().await;
                    self.lifecycle.complete_voice_stop(ticket, evidence)?
                }
                Effect::SetVoiceMuted {
                    ticket,
                    generation,
                    muted,
                } => {
                    let result = self.driver.mute_voice(generation, muted).await;
                    self.lifecycle.complete_mute(ticket, result)?
                }
                Effect::EnumerateInputs { ticket } => {
                    let result = self.driver.inputs().await;
                    reply.inputs = Some(self.lifecycle.complete_inputs(ticket, result));
                    continue;
                }
            };
            self.transition(tr, &mut queue, reply).await?;
        }
        Ok(())
    }
    async fn request(&mut self, request: HostRequest) -> HostReply {
        let mut reply = self.empty_reply();
        if self.lifecycle.is_closing()
            && !matches!(request, HostRequest::Poll | HostRequest::RetryVoiceRelease)
        {
            reply.result = Err(HostError::Denied(Denied::Closing));
            return reply;
        }
        reply.result = match request {
            HostRequest::Api(config) => match self.lifecycle.request_api(config) {
                Ok(e) => self.effects(e, &mut reply).await,
                Err(e) => Err(e.into()),
            },
            HostRequest::Voice(cfg) => match self.lifecycle.request_voice(cfg) {
                Ok(e) => self.effects(e, &mut reply).await,
                Err(e) => Err(e.into()),
            },
            HostRequest::Mute(muted) => match self.lifecycle.request_mute(muted) {
                Ok(e) => self.effects(vec![e], &mut reply).await,
                Err(e) => Err(e.into()),
            },
            HostRequest::VoicePrefs(prefs) => match self.driver.set_voice_prefs(prefs) {
                Ok(applied) => {
                    self.voice_prefs = applied;
                    Ok(())
                }
                Err(e) => Err(HostError::Protocol(e)),
            },
            HostRequest::EnumerateInputs => match self.lifecycle.request_inputs() {
                Ok(e) => self.effects(vec![e], &mut reply).await,
                Err(e) => Err(e.into()),
            },
            HostRequest::Poll => {
                if !self.lifecycle.is_closing() {
                    if let Some(batch) = self.driver.poll_voice() {
                        self.lifecycle.observe_voice(batch.generation, batch.status);
                        let snapshot = self.driver.snapshot();
                        // Cross-channel ordering cannot be proven in a mixed
                        // batch. A confirm is admitted only if it arrives alone;
                        // an intervening recognized utterance invalidates the lease.
                        let ambiguous=batch.review_invalidated||!batch.events.is_empty()||!batch.reviews.is_empty()||batch.decisions.len()!=1;
                        let suppress_start=batch.review_invalidated||!batch.events.is_empty()||batch.reviews.len()!=1||!batch.decisions.is_empty();
                        if batch.review_invalidated { reply.routes.push(VoiceRoute::LocalStartInvalidated(batch.generation)); }
                        for event in batch.events {
                            let r = self
                                .lifecycle
                                .voice_event(batch.generation, &event, &snapshot);
                            if r != VoiceRoute::Ignored {
                                reply.routes.push(r);
                            }
                        }
                        // A start must arrive alone. Cross-channel and mixed
                        // review ordering cannot establish whether a corrective
                        // stop/cancel/other phrase followed it before UI drain.
                        for review in batch.reviews {
                            if suppress_start&&review.command==dewpoint_voice::VoiceCommand::StartSession {
                                continue;
                            }
                            let route=self.lifecycle.voice_review_event(batch.generation,&review,&batch.review_snapshot);
                            if route!=VoiceRoute::Ignored { reply.routes.push(route); }
                        }
                        for mut decision in batch.decisions {
                            if ambiguous && decision.decision==VoiceReviewDecision::ConfirmStart {decision.decision=VoiceReviewDecision::Invalidate;}
                            let route=self.lifecycle.voice_review_decision(batch.generation,&decision);
                            if route!=VoiceRoute::Ignored {reply.routes.push(route);}
                        }
                    }
                }
                Ok(())
            }
            HostRequest::RetryVoiceRelease => {
                if !matches!(self.lifecycle.phase_voice(), Phase::Unconfirmed { .. }) {
                    Err(HostError::Denied(Denied::Unavailable))
                } else {
                    match self.driver.stop_voice().await {
                        StopEvidence::VerifiedReleased => {
                            if self.lifecycle.confirm_unknown_closed(ServiceKind::Voice) {
                                Ok(())
                            } else {
                                Err(HostError::Protocol(
                                    "Voice release receipt has no matching unknown state".into(),
                                ))
                            }
                        }
                        StopEvidence::Unconfirmed(reason) => Err(HostError::Protocol(reason)),
                    }
                }
            }
        };
        reply.status = self.status();
        reply
    }
    async fn shutdown(&mut self) -> HostReply {
        let mut reply = self.empty_reply();
        reply.result = match self.lifecycle.shutdown() {
            Ok(e) => self.effects(e, &mut reply).await,
            Err(e) => Err(e.into()),
        };
        reply.status = self.status();
        reply
    }
}
enum WorkerRequest {
    Action(HostRequest, oneshot::Sender<HostReply>),
    Shutdown(oneshot::Sender<HostReply>),
}
async fn worker<D: ServiceDriver>(
    mut coordinator: Coordinator<D>,
    mut rx: mpsc::Receiver<WorkerRequest>,
    terminal: Arc<Mutex<Option<HostShutdown>>>,
    mut owner_gone: oneshot::Receiver<()>,
) {
    loop {
        // Sender-only clients are not ownership. Prioritize owner disappearance
        // over queued client requests, then best-effort stop the services.
        let command = tokio::select! {biased; _=&mut owner_gone=>break, request=rx.recv()=>match request{Some(command)=>command,None=>break}};
        match command {
            WorkerRequest::Action(action, reply) => {
                let result = coordinator.request(action).await;
                let _ = reply.send(result);
            }
            WorkerRequest::Shutdown(reply) => {
                let result = coordinator.shutdown().await;
                let done = result.status.resources_verified_quiescent && result.result.is_ok();
                if done {
                    // Persist terminal evidence even when the original request
                    // future was cancelled. It is not a join proof yet.
                    *terminal.lock().unwrap_or_else(|e| e.into_inner()) = Some(HostShutdown {
                        status: result.status.clone(),
                        actor_joined: false,
                        error: None,
                        api_publication_errors: result.api_publication_errors.clone(),
                    });
                }
                let _ = reply.send(result);
                if done {
                    return;
                }
            }
        }
    }
    // Channel owner dropped without a checked quit. Best effort only; caller
    // must not treat this as a shutdown acknowledgment or drain the runtime early.
    let _ = coordinator.shutdown().await;
}
/// Cloneable sender-only UI client. No Engine, raw service, shutdown signal,
/// permission grants or actor join handle can be acquired from a client clone.
/// Calls serialize on the owner runtime; cancellation of a reply future does
/// not cancel an already submitted effect.
#[derive(Clone)]
pub struct LiveServiceClient {
    tx: mpsc::Sender<WorkerRequest>,
    owner_alive: Arc<AtomicBool>,
}
impl std::fmt::Debug for LiveServiceClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveServiceClient")
            .field("owner_alive", &self.owner_alive.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}
impl LiveServiceClient {
    pub async fn request(&self, action: HostRequest) -> Result<HostReply, HostError> {
        if !self.owner_alive.load(Ordering::Acquire) {
            return Err(HostError::WorkerClosed);
        }
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(WorkerRequest::Action(action, tx))
            .await
            .map_err(|_| HostError::WorkerClosed)?;
        rx.await.map_err(|_| HostError::WorkerClosed)
    }
}
/// Unique service owner. Explicit checked shutdown remains here (not on the UI
/// client). Unexpected owner drop signals the worker even if clients survive;
/// best-effort shutdown is not a verified release receipt.
pub struct LiveServiceHost {
    tx: mpsc::Sender<WorkerRequest>,
    worker: Option<JoinHandle<()>>,
    terminal: Arc<Mutex<Option<HostShutdown>>>,
    owner_alive: Arc<AtomicBool>,
    owner_gone: Option<oneshot::Sender<()>>,
}
impl std::fmt::Debug for LiveServiceHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveServiceHost")
            .field("actor_retained", &self.worker.is_some())
            .finish_non_exhaustive()
    }
}
impl LiveServiceHost {
    /// Only call inside explicitly caller-owned --live EngineSession construction;
    /// never export an Engine from the simulator or from the UI bridge. Pass the
    /// owning runtime handle, so service actor is joined before owner runtime drop.
    pub fn attach_explicit_live(
        engine: Engine,
        admission: ExplicitLiveAdmission,
        runtime: &Handle,
    ) -> Self {
        Self::spawn(LiveDriver::new(engine), admission.permissions, runtime)
    }
    /// Test-only host uses the existing fake driver and captures exact requests; never
    /// instantiates a microphone, audio backend, or network listener.
    #[cfg(test)]
    pub(crate) fn attach_fake_fixture(runtime: &Handle) -> (Self, impl Fn() -> Vec<&'static str> + use<>) {
        tests::fixture_host(runtime)
    }
    fn spawn<D: ServiceDriver>(driver: D, admission: ServiceAdmission, runtime: &Handle) -> Self {
        let (tx, rx) = mpsc::channel(REQUEST_CAPACITY);
        let terminal = Arc::new(Mutex::new(None));
        let owner_alive = Arc::new(AtomicBool::new(true));
        let (owner_gone, owner_rx) = oneshot::channel();
        let worker = runtime.spawn(worker(
            Coordinator::new(driver, admission),
            rx,
            terminal.clone(),
            owner_rx,
        ));
        Self {
            tx,
            worker: Some(worker),
            terminal,
            owner_alive,
            owner_gone: Some(owner_gone),
        }
    }
    pub fn client(&self) -> LiveServiceClient {
        LiveServiceClient {
            tx: self.tx.clone(),
            owner_alive: self.owner_alive.clone(),
        }
    }
    #[cfg(test)]
    pub async fn request(&self, action: HostRequest) -> Result<HostReply, HostError> {
        self.client().request(action).await
    }
    /// If release is unconfirmed the actor remains alive (voice retains handle
    /// where available). Caller may explicitly retry voice release, never rebind.
    /// Only after `safe_to_drain_engine()` may owner disconnect/drain/quit.
    fn terminal_report(&self) -> Option<HostShutdown> {
        self.terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub async fn shutdown_checked(&mut self) -> Result<HostShutdown, HostError> {
        let mut result = if let Some(saved) = self.terminal_report() {
            saved
        } else {
            let (tx, rx) = oneshot::channel();
            let sent = self.tx.send(WorkerRequest::Shutdown(tx)).await.is_ok();
            if sent {
                match rx.await {
                    Ok(reply) => HostShutdown {
                        status: reply.status,
                        actor_joined: false,
                        error: reply.result.err(),
                        api_publication_errors: reply.api_publication_errors,
                    },
                    Err(_) => self.terminal_report().ok_or(HostError::WorkerClosed)?,
                }
            } else {
                self.terminal_report().ok_or(HostError::WorkerClosed)?
            }
        };
        if result.status.resources_verified_quiescent && result.error.is_none() {
            // Borrow the join handle instead of taking it until it completes;
            // dropping the wait future must not detach the actor.
            if let Some(worker) = self.worker.as_mut() {
                match worker.await {
                    Ok(()) => result.actor_joined = true,
                    Err(e) => result.error = Some(HostError::WorkerJoin(e.to_string())),
                };
                self.worker = None;
                self.owner_alive.store(false, Ordering::Release);
                *self.terminal.lock().unwrap_or_else(|e| e.into_inner()) = Some(result.clone());
            }
        }
        Ok(result)
    }
}
impl Drop for LiveServiceHost {
    fn drop(&mut self) {
        self.owner_alive.store(false, Ordering::Release);
        if let Some(signal) = self.owner_gone.take() {
            let _ = signal.send(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_free_vocabulary_is_bounded_and_has_no_command_examples() {
        let mut prefs = VoicePrefs::default();
        prefs.vocabulary.push("customterm".into());
        let mut snapshot = Snapshot::default();
        snapshot.profiles.clear();
        let words = vocabulary_terms(&snapshot, &prefs);
        assert!(words.starts_with("customterm "));
        assert!(words.contains("accessibility") && words.contains("diagnostics"));
        assert!(words.split_whitespace().count() <= 10);
        assert!(!words.split_whitespace().any(|w| matches!(w, "start" | "stop" | "open" | "confirm")));
        // Deliberately preserve all ten owner words when they fill the hint.
        prefs.vocabulary = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet"].into_iter().map(str::to_owned).collect();
        assert_eq!(vocabulary_terms(&snapshot, &prefs), prefs.vocabulary.join(" "));
    }
    use dewpoint_voice::{VoiceCommand, VoiceState};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct FakeState {
        events: Vec<&'static str>,
        api: bool,
        voice: bool,
        voice_muted: bool,
        voice_generation: Option<Ticket>,
        voice_fail_once: bool,
        api_fail_stop: bool,
        api_fail_publish: bool,
        published: Vec<ApiPublication>,
        voice_events: Vec<VoiceEvent>,
        voice_reviews: Vec<VoiceReviewEvent>,
        voice_decisions: Vec<VoiceReviewDecisionEvent>,
        voice_prefs: VoicePrefs,
        disable_legacy_voice_fixture:bool,
    }
    #[derive(Default, Clone)]
    struct Fake {
        inner: Arc<Mutex<FakeState>>,
    }
    fn status(state: VoiceState) -> VoiceStatus {
        VoiceStatus {
            state,
            detail: "fixture".into(),
            last_phrase: None,
            last_phrase_seq: 0,
            last_command: None,
            last_command_at: None,
            input_level: 0.0,
            engine: "fake".into(),
            partial_phrase: None,
            wake_enabled: true,
            wake_word: "dewpoint".into(),
            phrase_window_ms: 4_000,
            wake_armed: false,
            wake_armed_remaining_ms: 0,
        }
    }
    impl ServiceDriver for Fake {
        fn legacy_voice_fixture(&self)->bool {!self.inner.lock().unwrap().disable_legacy_voice_fixture}
        fn start_api(&mut self, config: ApiConfig) -> BoxFuture<'_, Result<ApiConfig, StartFailure>> {
            Box::pin(async move {
                let mut s = self.inner.lock().unwrap();
                s.events.push("api-start");
                s.api = true;
                Ok(config)
            })
        }
        fn stop_api(&mut self) -> BoxFuture<'_, StopEvidence> {
            Box::pin(async move {
                let mut s = self.inner.lock().unwrap();
                s.events.push("api-stop");
                s.api = false;
                if s.api_fail_stop {
                    StopEvidence::Unconfirmed("fixture unknown".into())
                } else {
                    StopEvidence::VerifiedReleased
                }
            })
        }
        fn start_voice(
            &mut self,
            g: Ticket,
            _: VoiceConfig,
        ) -> BoxFuture<'_, Result<VoiceStatus, StartFailure>> {
            Box::pin(async move {
                let mut s = self.inner.lock().unwrap();
                s.events.push("voice-start");
                s.voice = true;
                s.voice_muted = false;
                s.voice_generation = Some(g);
                Ok(status(VoiceState::Listening))
            })
        }
        fn stop_voice(&mut self) -> BoxFuture<'_, StopEvidence> {
            Box::pin(async move {
                let mut s = self.inner.lock().unwrap();
                s.events.push("voice-stop");
                if s.voice_fail_once {
                    s.voice_fail_once = false;
                    StopEvidence::Unconfirmed("fixture slow".into())
                } else {
                    s.voice = false;
                    s.voice_generation = None;
                    StopEvidence::VerifiedReleased
                }
            })
        }
        fn mute_voice(&mut self, _: Ticket, m: bool) -> BoxFuture<'_, Result<VoiceStatus, String>> {
            Box::pin(async move {
                let mut state = self.inner.lock().unwrap();
                state.events.push("mute");
                state.voice_muted = m;
                Ok(status(if m {
                    VoiceState::Muted
                } else {
                    VoiceState::Listening
                }))
            })
        }
        fn voice_prefs(&self) -> VoicePrefs {
            self.inner.lock().unwrap().voice_prefs.clone()
        }
        fn set_voice_prefs(&mut self, prefs: VoicePrefs) -> Result<VoicePrefs, String> {
            let mut state = self.inner.lock().unwrap();
            state.events.push("voice-prefs");
            state.voice_prefs = prefs.sanitized();
            Ok(state.voice_prefs.clone())
        }
        fn inputs(&mut self) -> BoxFuture<'_, Result<Vec<InputDevice>, String>> {
            Box::pin(async move {
                self.inner.lock().unwrap().events.push("enumerate");
                Ok(vec![])
            })
        }
        fn publish(&self, p: ApiPublication) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                let mut s = self.inner.lock().unwrap();
                s.published.push(p);
                if s.api_fail_publish { Err("fixture publication failure".into()) } else { Ok(()) }
            })
        }
        fn snapshot(&self) -> Arc<Snapshot> {
            Arc::new(Snapshot::default())
        }
        fn poll_voice(&mut self) -> Option<VoiceBatch> {
            let mut s = self.inner.lock().unwrap();
            let generation = s.voice_generation?;
            Some(VoiceBatch {
                generation,
                status: status(if s.voice_muted { VoiceState::Muted } else { VoiceState::Listening }),
                events: std::mem::take(&mut s.voice_events),
                reviews: std::mem::take(&mut s.voice_reviews),
                decisions:std::mem::take(&mut s.voice_decisions),review_invalidated:false,
                review_snapshot:Arc::new(Snapshot::default()),
            })
        }
        fn handles_released(&self) -> bool {
            let s = self.inner.lock().unwrap();
            !s.api && !s.voice
        }
    }
    pub(super) fn fixture_host(runtime: &Handle) -> (LiveServiceHost, impl Fn() -> Vec<&'static str> + use<>) {
        let driver = Fake::default();
        let observation = driver.clone();
        let host = LiveServiceHost::spawn(driver, permissions(), runtime);
        (host, move || observation.inner.lock().unwrap().events.clone())
    }
    fn permissions() -> ServiceAdmission {
        ServiceAdmission {
            loopback_control_api: true,
            microphone: true,
            online_dictation: false,
        }
    }
    fn cfg() -> VoiceConfig {
        VoiceConfig {
            input_id: None,
            online_dictation: false,
            provider: VoiceProvider::Windows,
        }
    }
    #[test]
    fn explicit_owner_gate() {
        assert!(matches!(
            ExplicitLiveAdmission::from_owner(OwnerOrigin::Preview, true, permissions()),
            Err(HostError::NotLiveOwner)
        ));
        assert!(matches!(
            ExplicitLiveAdmission::from_owner(OwnerOrigin::SimulatorOnly, true, permissions()),
            Err(HostError::NotLiveOwner)
        ));
        assert!(matches!(
            ExplicitLiveAdmission::from_owner(OwnerOrigin::CallerOwnedStore, false, permissions()),
            Err(HostError::NotLiveOwner)
        ));
        assert!(
            ExplicitLiveAdmission::from_owner(OwnerOrigin::CallerOwnedStore, true, permissions())
                .is_ok()
        );
    }
    #[tokio::test]
    async fn shutdown_reports_publication_failure_without_faking_resource_failure() {
        let fake = Fake::default();
        let mut host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        host.request(HostRequest::Api(Some(ApiConfig::read_only(8137)))).await.unwrap().result.unwrap();
        fake.inner.lock().unwrap().api_fail_publish = true;
        let report = host.shutdown_checked().await.unwrap();
        assert!(report.safe_to_drain_engine());
        assert_eq!(report.api_publication_errors.len(), 1);
        assert!(!fake.inner.lock().unwrap().api);
    }

    #[tokio::test]
    async fn inert_attach_and_ordered_rebind_shutdown() {
        let fake = Fake::default();
        let mut host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        assert!(fake.inner.lock().unwrap().events.is_empty());
        host.request(HostRequest::Api(Some(ApiConfig::read_only(8137))))
            .await
            .unwrap()
            .result
            .unwrap();
        host.request(HostRequest::Api(Some(ApiConfig::read_only(8138))))
            .await
            .unwrap()
            .result
            .unwrap();
        host.request(HostRequest::Voice(Some(cfg())))
            .await
            .unwrap()
            .result
            .unwrap();
        let report = host.shutdown_checked().await.unwrap();
        assert!(report.safe_to_drain_engine());
        let s = fake.inner.lock().unwrap();
        assert_eq!(
            s.events,
            vec![
                "api-start",
                "api-stop",
                "api-start",
                "voice-start",
                "api-stop",
                "voice-stop"
            ]
        );
        assert_eq!(
            s.published,
            vec![
                ApiPublication::Running(ApiConfig::read_only(8137)),
                ApiPublication::Stopped(ApiConfig::read_only(8137)),
                ApiPublication::Running(ApiConfig::read_only(8138)),
                ApiPublication::Stopped(ApiConfig::read_only(8138))
            ]
        );
    }
    #[tokio::test]
    async fn voice_prefs_apply_live_without_restarting_the_worker() {
        let fake = Fake::default();
        let mut host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        let started = host.request(HostRequest::Voice(Some(cfg()))).await.unwrap();
        assert_eq!(started.status.voice_prefs, VoicePrefs::default());
        let wanted = VoicePrefs {
            wake_enabled: true,
            wake_word: "dab".into(),
            phrase_window_ms: 6_500,
            hud_anchor: "bottom_left".into(),
            hud_offset: [-12, 34],
            ..VoicePrefs::default()
        };
        let reply = host.request(HostRequest::VoicePrefs(wanted.clone())).await.unwrap();
        assert!(reply.result.is_ok());
        assert_eq!(reply.status.voice_prefs, wanted);
        assert!(matches!(reply.status.voice, Phase::Running { .. }));
        let clamped = host
            .request(HostRequest::VoicePrefs(VoicePrefs { phrase_window_ms: 99_000, hud_anchor: "bogus".into(), ..wanted }))
            .await
            .unwrap();
        assert_eq!(clamped.status.voice_prefs.phrase_window_ms, 10_000);
        assert_eq!(clamped.status.voice_prefs.hud_anchor, "top_right");
        let polled = host.request(HostRequest::Poll).await.unwrap();
        assert_eq!(polled.status.voice_prefs, clamped.status.voice_prefs);
        assert_eq!(fake.inner.lock().unwrap().events.iter().filter(|e| **e == "voice-start").count(), 1);
        assert!(host.shutdown_checked().await.unwrap().safe_to_drain_engine());
    }
    #[tokio::test]
    async fn cancelled_shutdown_reply_keeps_terminal_evidence_and_join() {
        let fake = Fake::default();
        let mut host = LiveServiceHost::spawn(fake, permissions(), &Handle::current());
        host.request(HostRequest::Api(Some(ApiConfig::read_only(8137)))).await.unwrap();
        let (tx, rx) = oneshot::channel();
        host.tx.send(WorkerRequest::Shutdown(tx)).await.unwrap();
        drop(rx);
        // A second request can race actor exit; either route must recover exact
        // terminal evidence rather than treating channel closure as success.
        assert!(
            host.shutdown_checked()
                .await
                .unwrap()
                .safe_to_drain_engine()
        );
        assert!(
            host.shutdown_checked()
                .await
                .unwrap()
                .safe_to_drain_engine()
        );
    }
    #[tokio::test]
    async fn sender_clients_share_receipts_and_cannot_outlive_owner() {
        let fake = Fake::default();
        let mut host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        let a = host.client();
        let b = a.clone();
        a.request(HostRequest::Api(Some(ApiConfig::read_only(8137))))
            .await
            .unwrap()
            .result
            .unwrap();
        let r = b.request(HostRequest::Poll).await.unwrap();
        assert!(matches!(r.status.api, Phase::Running { config: ApiConfig { port: 8137, writes_enabled: false }, .. }));
        assert!(
            host.shutdown_checked()
                .await
                .unwrap()
                .safe_to_drain_engine()
        );
        assert!(matches!(
            a.request(HostRequest::Api(Some(ApiConfig::read_only(8138)))).await,
            Err(HostError::WorkerClosed)
        ));
    }
    #[tokio::test]
    async fn owner_drop_signals_best_effort_stop_despite_remaining_client() {
        let fake = Fake::default();
        let host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        let client = host.client();
        client
            .request(HostRequest::Api(Some(ApiConfig::read_only(8137))))
            .await
            .unwrap()
            .result
            .unwrap();
        client
            .request(HostRequest::Voice(Some(cfg())))
            .await
            .unwrap()
            .result
            .unwrap();
        drop(host);
        assert!(matches!(
            client.request(HostRequest::Api(Some(ApiConfig::read_only(8138)))).await,
            Err(HostError::WorkerClosed)
        ));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            if fake.handles_released() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            tokio::task::yield_now().await;
        }
        assert_eq!(
            fake.inner.lock().unwrap().events,
            vec!["api-start", "voice-start", "api-stop", "voice-stop"]
        );
        // No HostShutdown receipt exists after unexpected owner drop; this test
        // observes fake cleanup only and never labels real release verified.
    }
    #[tokio::test]
    async fn timeout_keeps_actor_and_voice_owner_until_explicit_retry() {
        let fake = Fake::default();
        fake.inner.lock().unwrap().voice_fail_once = true;
        let mut host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        host.request(HostRequest::Voice(Some(cfg()))).await.unwrap();
        let report = host.shutdown_checked().await.unwrap();
        assert!(!report.safe_to_drain_engine());
        assert!(fake.inner.lock().unwrap().voice);
        assert!(matches!(
            host.request(HostRequest::Voice(Some(cfg())))
                .await
                .unwrap()
                .result,
            Err(HostError::Denied(Denied::Closing))
        ));
        host.request(HostRequest::RetryVoiceRelease)
            .await
            .unwrap()
            .result
            .unwrap();
        assert!(
            host.shutdown_checked()
                .await
                .unwrap()
                .safe_to_drain_engine()
        );
    }
    #[tokio::test]
    async fn unknown_api_release_never_publishes_off_or_claims_safe() {
        let fake = Fake::default();
        fake.inner.lock().unwrap().api_fail_stop = true;
        let mut host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        host.request(HostRequest::Api(Some(ApiConfig::read_only(8137)))).await.unwrap();
        let report = host.shutdown_checked().await.unwrap();
        assert!(!report.safe_to_drain_engine());
        assert_eq!(
            fake.inner.lock().unwrap().published,
            vec![ApiPublication::Running(ApiConfig::read_only(8137))]
        );
    }
    #[tokio::test]
    async fn local_typed_review_channel_never_enters_normal_device_route() {
        let fake=Fake::default();
        let mut host=LiveServiceHost::spawn(fake.clone(),permissions(),&Handle::current());
        let mut local=cfg();
        local.provider=VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast);
        host.request(HostRequest::Voice(Some(local))).await.unwrap();
        let now=std::time::Instant::now();
        let typed=VoiceReviewEvent{command:VoiceCommand::StartDabTimed{duration_s:30},phrase:"Puffco, start dab for 30 seconds".into(),start_mode:VoiceStartMode::Confirm,start_evidence:VoiceStartEvidence::ReviewOnly,stop_evidence:VoiceStopEvidence::NotStop,utterance_started_at:now-std::time::Duration::from_millis(20),emitted_at:now};
        fake.inner.lock().unwrap().voice_reviews.extend([
            typed.clone(),
            VoiceReviewEvent {command:VoiceCommand::OpenHud,..typed.clone()},
            VoiceReviewEvent {emitted_at:now-std::time::Duration::from_secs(3),..typed.clone()},
        ]);
        fake.inner.lock().unwrap().voice_events.push(VoiceEvent {command:typed.command.clone(),phrase:typed.phrase.clone()});
        let reply=host.request(HostRequest::Poll).await.unwrap();
        assert_eq!(reply.routes.len(),2);
        assert!(matches!(&reply.routes[0],VoiceRoute::LocalVoiceNotApplied(_)));
        let VoiceRoute::LocalPhysicalReview(review)=&reply.routes[1] else {panic!("expected separately typed review")};
        assert_eq!(review.command,typed.command);
        assert!(review.context(&Snapshot::default(),now,0).is_err());
        assert_eq!(fake.inner.lock().unwrap().events,["voice-start"]);
        host.request(HostRequest::Mute(true)).await.unwrap();
        fake.inner.lock().unwrap().voice_reviews.push(typed);
        assert!(host.request(HostRequest::Poll).await.unwrap().routes.is_empty());
        assert!(host.shutdown_checked().await.unwrap().safe_to_drain_engine());
    }

    #[tokio::test]
    async fn local_start_decisions_are_separate_and_mixed_batches_invalidate() {
        let fake=Fake::default();
        let mut host=LiveServiceHost::spawn(fake.clone(),permissions(),&Handle::current());
        let mut config=cfg();
        config.provider=VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast);
        host.request(HostRequest::Voice(Some(config))).await.unwrap();
        let now=std::time::Instant::now();
        let decision=VoiceReviewDecisionEvent{decision:VoiceReviewDecision::ConfirmStart,phrase:"Puffco confirm start".into(),utterance_started_at:now-std::time::Duration::from_millis(20),emitted_at:now};
        fake.inner.lock().unwrap().voice_decisions.push(decision.clone());
        let r=host.request(HostRequest::Poll).await.unwrap();
        assert!(matches!(r.routes.as_slice(),[VoiceRoute::LocalStartDecision{decision:VoiceReviewDecision::ConfirmStart,..}]));
        {
            let mut f=fake.inner.lock().unwrap();
            f.voice_reviews.push(VoiceReviewEvent{command:VoiceCommand::StartSession,phrase:"Puffco start session".into(),start_mode:VoiceStartMode::Confirm,start_evidence:VoiceStartEvidence::ExactLiteral,stop_evidence:VoiceStopEvidence::NotStop,utterance_started_at:decision.utterance_started_at,emitted_at:now});
            f.voice_decisions.push(decision);
        }
        let r=host.request(HostRequest::Poll).await.unwrap();
        assert!(matches!(r.routes.as_slice(),[VoiceRoute::LocalStartDecision{decision:VoiceReviewDecision::Invalidate,..}]));
        assert_eq!(fake.inner.lock().unwrap().events,["voice-start"]);
        assert!(host.shutdown_checked().await.unwrap().safe_to_drain_engine());
    }

    #[tokio::test]
    async fn queued_start_then_grace_stop_never_briefly_dispatches_start() {
        let fake=Fake::default();
        let mut host=LiveServiceHost::spawn(fake.clone(),permissions(),&Handle::current());
        let mut config=cfg();config.provider=VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast);
        host.request(HostRequest::Voice(Some(config))).await.unwrap();
        let now=std::time::Instant::now();
        let start=VoiceReviewEvent{command:VoiceCommand::StartSession,phrase:"Puffco start dab".into(),start_mode:VoiceStartMode::Direct,
            start_evidence:VoiceStartEvidence::ExactLiteral,stop_evidence:VoiceStopEvidence::NotStop,utterance_started_at:now,emitted_at:now};
        fake.inner.lock().unwrap().voice_reviews.extend([start.clone(),VoiceReviewEvent{command:VoiceCommand::StopSession,
            phrase:"wait stop".into(),start_evidence:VoiceStartEvidence::ReviewOnly,stop_evidence:VoiceStopEvidence::FollowupAfterStart,..start}]);
        let r=host.request(HostRequest::Poll).await.unwrap();
        assert!(matches!(r.routes.as_slice(),[VoiceRoute::LocalPhysicalReview(review)] if review.is_stop_followup()));
        // Addressed Stop is preserved and the mixed Start is suppressed.
        let start=VoiceReviewEvent{command:VoiceCommand::StartSession,phrase:"Puffco start dab".into(),
            start_mode:VoiceStartMode::Direct,start_evidence:VoiceStartEvidence::ExactLiteral,
            stop_evidence:VoiceStopEvidence::NotStop,utterance_started_at:now,emitted_at:now};
        fake.inner.lock().unwrap().voice_reviews.extend([start.clone(),VoiceReviewEvent{
            command:VoiceCommand::StopSession,phrase:"Puffco stop".into(),start_evidence:VoiceStartEvidence::ReviewOnly,
            stop_evidence:VoiceStopEvidence::Addressed,..start.clone()
        }]);
        let r=host.request(HostRequest::Poll).await.unwrap();
        assert!(matches!(r.routes.as_slice(),[VoiceRoute::LocalPhysicalReview(review)] if review.command==VoiceCommand::StopSession));
        // A separate cancellation or non-command invalidation queued in this
        // same drain must not allow a momentary direct heat activation.
        for decision in [VoiceReviewDecision::CancelStart,VoiceReviewDecision::Invalidate] {
            {
                let mut f=fake.inner.lock().unwrap();
                f.voice_reviews.push(start.clone());
                f.voice_decisions.push(VoiceReviewDecisionEvent{decision,phrase:"fixture".into(),utterance_started_at:now,emitted_at:now});
            }
            let r=host.request(HostRequest::Poll).await.unwrap();
            assert!(matches!(r.routes.as_slice(),[VoiceRoute::LocalStartDecision{decision:actual,..}] if *actual==decision));
        }
        fake.inner.lock().unwrap().voice_reviews.extend([start.clone(),start]);
        assert!(host.request(HostRequest::Poll).await.unwrap().routes.is_empty(),"duplicate starts in a single batch cannot arm");
        assert_eq!(fake.inner.lock().unwrap().events,["voice-start"]);
        assert!(host.shutdown_checked().await.unwrap().safe_to_drain_engine());
    }

    #[test]
    fn optional_wake_preference_is_preserved_with_other_preferences() {
        let mut old=VoicePrefs::default();
        old.wake_enabled=false;
        old.wake_word="jarvis".into();
        old.hud_offset=[-12,34];
        old.start_mode=dewpoint_voice::VoiceStartMode::Direct;
        let applied=local_voice_prefs(old.clone());
        assert!(!applied.wake_enabled);
        assert_eq!(applied.wake_word,"jarvis");
        assert_eq!(applied.hud_offset,[-12,34]);
        assert_eq!(applied.start_mode,dewpoint_voice::VoiceStartMode::Direct);
        assert!(local_voice_prefs(VoicePrefs::default()).wake_enabled);
    }

    #[test]
    fn lighting_capture_fingerprint_detects_control_not_new_sample() {
        let mut s=Snapshot::default();
        let original=s.clone();
        s.live.updated_ms+=1;
        assert!(same_lighting_capture_context(&original,&s));
        s.led.brightness=original.led.brightness.saturating_add(1);
        if s.led.brightness==original.led.brightness {s.led.brightness=0;}
        assert!(!same_lighting_capture_context(&original,&s));
        assert!(same_stop_capture_context(&original,&s),"a lighting-only change cannot cancel an emergency stop scope");
        let mut s=original.clone();
        s.lantern.active=!s.lantern.active;
        assert!(!same_lighting_capture_context(&original,&s));
    }

    #[test]
    fn wake_free_stop_context_survives_live_targets_but_not_new_sessions() {
        use dewpoint_core::{fields::Family,snapshot::{ConnStatus,DeviceInfo}};
        let mut first=Snapshot::default();
        first.connection.status=ConnStatus::Connected;first.connection.device_id=Some("fixture".into());
        first.device=Some(DeviceInfo{family:Family::Peak,serial:"serial".into(),..Default::default()});
        first.live.temp_display_epoch=Some(1);first.live.heating=true;first.session.active=true;
        first.session.started_at=Some("session-one".into());
        let mut changed=first.clone();changed.live.target_f+=5.;changed.live.total_s+=10.;
        assert!(same_active_stop_capture_context(&first,&changed));
        assert!(!same_review_capture_context(&first,&changed));
        changed.session.started_at=Some("session-two".into());
        assert!(!same_active_stop_capture_context(&first,&changed));
        let mut idle=first.clone();idle.live.heating=false;idle.session.active=false;
        assert!(!same_active_stop_capture_context(&first,&idle));
        let mut new_device=first.clone();new_device.live.temp_display_epoch=Some(2);
        assert!(!same_active_stop_capture_context(&first,&new_device));
    }

    #[test]
    fn review_capture_context_rejects_changed_target_and_connection() {
        let mut snap=Snapshot::default();
        let before=snap.clone();
        assert!(same_review_capture_context(&before,&snap));
        snap.active_slot=Some(1);
        assert!(!same_review_capture_context(&before,&snap));
        let before=snap.clone();
        snap.live.temp_display_epoch=Some(2);
        assert!(!same_review_capture_context(&before,&snap));
        let old=snap.clone();
        snap.live.heating=true;
        assert!(same_stop_capture_context(&old,&snap));
        assert!(!same_review_capture_context(&old,&snap));
        let before=snap.clone();
        snap.live.target_f+=5.;
        assert!(!same_review_capture_context(&before,&snap));
        let before=snap.clone();snap.settings.emergency_cutoff_f-=5.;
        assert!(!same_review_capture_context(&before,&snap));
        let before=snap.clone();snap.session.active=true;
        assert!(!same_review_capture_context(&before,&snap));
    }

    #[tokio::test]
    async fn host_with_production_policy_rejects_legacy_and_online_before_driver_start() {
        let fake=Fake::default();
        fake.inner.lock().unwrap().disable_legacy_voice_fixture=true;
        let mut admission=permissions();admission.online_dictation=true;
        let mut host=LiveServiceHost::spawn(fake.clone(),admission,&Handle::current());
        let r=host.request(HostRequest::Voice(Some(cfg()))).await.unwrap();
        assert!(matches!(r.result,Err(HostError::Denied(Denied::NotAdmitted))));
        let local=VoiceConfig{provider:VoiceProvider::default(),..cfg()};
        let r=host.request(HostRequest::Voice(Some(VoiceConfig{online_dictation:true,..local.clone()}))).await.unwrap();
        assert!(matches!(r.result,Err(HostError::Denied(Denied::NotAdmitted))));
        assert!(fake.inner.lock().unwrap().events.is_empty());
        let r=host.request(HostRequest::Voice(Some(local))).await.unwrap();
        assert!(r.result.is_ok());
        fake.inner.lock().unwrap().voice_events.push(VoiceEvent{command:VoiceCommand::ReadStatus(dewpoint_voice::VoiceStatusQuery::Battery),phrase:"fixture".into()});
        let r=host.request(HostRequest::Poll).await.unwrap();
        assert_eq!(r.routes,vec![VoiceRoute::ReadStatus(dewpoint_voice::VoiceStatusQuery::Battery)]);
        assert_eq!(fake.inner.lock().unwrap().events,["voice-start"]);
        assert!(host.shutdown_checked().await.unwrap().safe_to_drain_engine());
    }

    #[tokio::test]
    async fn voice_routes_are_intents_not_engine_operations() {
        let fake = Fake::default();
        let mut host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        host.request(HostRequest::Voice(Some(cfg()))).await.unwrap();
        fake.inner.lock().unwrap().voice_events.extend([
            VoiceEvent {
                command: VoiceCommand::OpenHud,
                phrase: "fixture".into(),
            },
            VoiceEvent {
                command: VoiceCommand::StartSession,
                phrase: "fixture heat".into(),
            },
        ]);
        let reply = host.request(HostRequest::Poll).await.unwrap();
        assert_eq!(
            reply.routes,
            vec![
                VoiceRoute::OpenHud,
                VoiceRoute::OwnerReview(VoiceCommand::StartSession)
            ]
        );
        assert!(
            host.shutdown_checked()
                .await
                .unwrap()
                .safe_to_drain_engine()
        );
    }
}
