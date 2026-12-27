//! Explicit caller-owned --live host for the existing API and voice services.
//! Construct only inside the future EngineSession owner after it has admitted
//! --live and separately approved the loopback control API/microphone/online
//! recognition choices. Preview and SimulatorOnly must never receive Engine.
//! Constructor only spawns an inert command actor: no listener, device, Store,
//! microphone or input enumeration is opened automatically. Unit tests use fake
//! driver receipts and do not construct the actual driver.
use crate::service_lifecycle::{
    ApiPublication, Denied, Effect, InputReceipt, Phase, ServiceAdmission, ServiceKind,
    ServiceLifecycle, StartFailure, StopEvidence, Ticket, Transition, VoiceConfig, VoiceRoute,
};
use dewpoint_api::{ApiServer, server::ApiStopOutcome};
use dewpoint_core::{engine::Engine, snapshot::Snapshot};
use dewpoint_voice::{InputDevice, VoiceEngine, VoiceEvent, VoicePrefs, VoiceStatus};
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
    Api(Option<u16>),
    Voice(Option<VoiceConfig>),
    Mute(bool),
    /// Save and apply voice wake/phrase/HUD-offset options live without restarting the recognizer.
    VoicePrefs(VoicePrefs),
    EnumerateInputs,
    Poll,
    /// Explicit retry of unconfirmed voice stop; never restarts capture.
    RetryVoiceRelease,
}
#[derive(Debug, Clone)]
pub struct HostStatus {
    pub api: Phase<u16>,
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
}
/// Internal phase executor. None of these methods are exposed to UI, so a caller
/// cannot manufacture a service Effect or skip lifecycle ticket/admission checks.
trait ServiceDriver: Send + 'static {
    fn start_api(&mut self, port: u16) -> BoxFuture<'_, Result<u16, StartFailure>>;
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
            voice_prefs: VoicePrefs::load(&voice_prefs_path()),
        }
    }
}
impl ServiceDriver for LiveDriver {
    fn start_api(&mut self, port: u16) -> BoxFuture<'_, Result<u16, StartFailure>> {
        Box::pin(async move {
            if self.api.is_some() {
                return Err(StartFailure::Unconfirmed(
                    "API owner already holds a listener".into(),
                ));
            }
            let server = ApiServer::start(self.engine.clone(), port)
                .await
                .map_err(|e| StartFailure::Absent(e.to_string()))?;
            // The existing API is the entire control router, not a read-only port.
            // Admit only the exact existing IPv4 loopback binding and desired port.
            if server.addr.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
                || server.port() != port
            {
                let result = server.stop_checked().await;
                return Err(if result == ApiStopOutcome::Released {
                    StartFailure::Absent("Unexpected API binding was closed".into())
                } else {
                    StartFailure::Unconfirmed(format!("Unexpected API binding cleanup: {result:?}"))
                });
            }
            self.api = Some(server);
            Ok(port)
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
            let engine = VoiceEngine::start_with_device(config.online_dictation, config.input_id);
            let carta = self.engine.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta;
            engine.set_prefs(self.voice_prefs.for_family(carta));
            let commands = engine.subscribe_commands();
            let status = engine.status();
            self.voice = Some(VoiceOwned {
                generation,
                engine,
                commands: Some(commands),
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
            if !muted {
                owned.commands = Some(owned.engine.subscribe_commands());
            }
            owned.engine.set_muted(muted);
            if owned.engine.is_muted() != muted {
                owned.commands = None;
                return Err("Voice mute request did not commit to current worker".into());
            }
            Ok(owned.engine.status()) // logical mute acceptance, not OS release proof
        })
    }
    fn voice_prefs(&self) -> VoicePrefs {
        self.voice_prefs.clone()
    }
    fn set_voice_prefs(&mut self, prefs: VoicePrefs) -> Result<VoicePrefs, String> {
        let prefs = prefs.sanitized();
        if prefs != self.voice_prefs {
            prefs
                .save(&voice_prefs_path())
                .map_err(|e| format!("Could not save voice options: {e}"))?;
            self.voice_prefs = prefs.clone();
        }
        let carta = self.engine.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta;
        if let Some(owned) = self.voice.as_mut() {
            let resolved = prefs.for_family(carta);
            if owned.engine.prefs() != resolved {
                owned.commands = None;
                owned.engine.set_prefs(resolved);
                if !owned.engine.is_muted() { owned.commands = Some(owned.engine.subscribe_commands()); }
            }
        }
        Ok(prefs)
    }
    fn inputs(&mut self) -> BoxFuture<'_, Result<Vec<InputDevice>, String>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(dewpoint_voice::input_devices)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn publish(&self, p: ApiPublication) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.engine.call(p.op()).await.map_err(|e| e.to_string()) })
    }
    fn snapshot(&self) -> std::sync::Arc<Snapshot> {
        self.engine.snapshot()
    }
    fn poll_voice(&mut self) -> Option<VoiceBatch> {
        let carta = self.engine.snapshot().device_family() == dewpoint_core::fields::DeviceFamily::Carta;
        let resolved = self.voice_prefs.for_family(carta);
        let owned = self.voice.as_mut()?;
        if owned.engine.prefs() != resolved {
            owned.commands = None;
            owned.engine.set_prefs(resolved);
            if !owned.engine.is_muted() { owned.commands = Some(owned.engine.subscribe_commands()); }
        }
        let status = owned.engine.status();
        let mut events = Vec::new();
        if owned.engine.is_muted() {
            owned.commands = None;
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
                        break;
                    }
                }
            }
        }
        Some(VoiceBatch {
            generation: owned.generation,
            status,
            events,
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
        Self {
            driver,
            lifecycle: ServiceLifecycle::for_explicitly_owned_host(admission),
            voice_prefs,
        }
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
                Effect::StartApi { ticket, port } => {
                    let result = self.driver.start_api(port).await;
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
            HostRequest::Api(port) => match self.lifecycle.request_api(port) {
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
                        for event in batch.events {
                            let r = self
                                .lifecycle
                                .voice_event(batch.generation, &event, &snapshot);
                            if r != VoiceRoute::Ignored {
                                reply.routes.push(r);
                            }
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
        voice_prefs: VoicePrefs,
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
        fn start_api(&mut self, p: u16) -> BoxFuture<'_, Result<u16, StartFailure>> {
            Box::pin(async move {
                let mut s = self.inner.lock().unwrap();
                s.events.push("api-start");
                s.api = true;
                Ok(p)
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
        host.request(HostRequest::Api(Some(8137))).await.unwrap().result.unwrap();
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
        host.request(HostRequest::Api(Some(8137)))
            .await
            .unwrap()
            .result
            .unwrap();
        host.request(HostRequest::Api(Some(8138)))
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
                ApiPublication::Running(8137),
                ApiPublication::Stopped(8137),
                ApiPublication::Running(8138),
                ApiPublication::Stopped(8138)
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
        host.request(HostRequest::Api(Some(8137))).await.unwrap();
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
        a.request(HostRequest::Api(Some(8137)))
            .await
            .unwrap()
            .result
            .unwrap();
        let r = b.request(HostRequest::Poll).await.unwrap();
        assert!(matches!(r.status.api, Phase::Running { config: 8137, .. }));
        assert!(
            host.shutdown_checked()
                .await
                .unwrap()
                .safe_to_drain_engine()
        );
        assert!(matches!(
            a.request(HostRequest::Api(Some(8138))).await,
            Err(HostError::WorkerClosed)
        ));
    }
    #[tokio::test]
    async fn owner_drop_signals_best_effort_stop_despite_remaining_client() {
        let fake = Fake::default();
        let host = LiveServiceHost::spawn(fake.clone(), permissions(), &Handle::current());
        let client = host.client();
        client
            .request(HostRequest::Api(Some(8137)))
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
            client.request(HostRequest::Api(Some(8138))).await,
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
        host.request(HostRequest::Api(Some(8137))).await.unwrap();
        let report = host.shutdown_checked().await.unwrap();
        assert!(!report.safe_to_drain_engine());
        assert_eq!(
            fake.inner.lock().unwrap().published,
            vec![ApiPublication::Running(8137)]
        );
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
