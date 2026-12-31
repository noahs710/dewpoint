//! Pure Rune service lifecycle coordinator. No listener, microphone, Store, runtime
//! or Engine is created here. The future explicitly owned host executes Effects.
//! API and voice stop acknowledgments must distinguish returned/timeout from verified
//! resource release; the legacy stop methods cannot currently prove this distinction.
use dewpoint_core::{engine::Op, snapshot::Snapshot};
use dewpoint_voice::{HudPosition, VoiceCommand, VoiceEvent, VoiceReviewDecision, VoiceReviewDecisionEvent, VoiceReviewEvent, VoiceStartEvidence, VoiceStartMode, VoiceStopEvidence, VoiceState, VoiceStatus, VoiceStatusQuery};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket(u64);
impl Ticket { pub(crate) fn caption_generation(self) -> u64 { self.0 } }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceProvider {
    /// Legacy identifier retained for migration and negative/old fixture coverage.
    /// The production lifecycle and real microphone driver never admit it.
    #[cfg_attr(not(test),allow(dead_code))]
    Windows,
    LocalWhisper(dewpoint_ai::catalog::SpeechModel),
}
impl Default for VoiceProvider {
    fn default()->Self {Self::LocalWhisper(dewpoint_ai::catalog::SpeechModel::default())}
}
impl VoiceProvider {
    pub fn is_local(self) -> bool { matches!(self, Self::LocalWhisper(_)) }
}
/// Ephemeral listener authority. Neither port preferences, microphone setup,
/// nor remote requests may implicitly promote a read-only listener to writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiConfig {
    pub port: u16,
    pub writes_enabled: bool,
}
impl ApiConfig {
    pub const fn read_only(port: u16) -> Self { Self { port, writes_enabled: false } }
    pub const fn with_writes(port: u16) -> Self { Self { port, writes_enabled: true } }
    pub const fn mode_label(self) -> &'static str {
        if self.writes_enabled { "writes enabled" } else { "read-only" }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceConfig {
    pub input_id: Option<String>,
    pub online_dictation: bool,
    pub provider: VoiceProvider,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ServiceAdmission {
    /// Separate explicit user approval of the existing loopback control API.
    pub loopback_control_api: bool,
    /// Separate explicit user approval to open the selected shared microphone.
    pub microphone: bool,
    /// Retained legacy fixture permission; production always rejects online
    /// recognition regardless of this flag.
    pub online_dictation: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denied {
    NotAdmitted,
    Closing,
    InvalidPort,
    InvalidInput,
    Busy,
    Unavailable,
    TicketExhausted,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    StartApi {
        ticket: Ticket,
        config: ApiConfig,
    },
    StopApi {
        ticket: Ticket,
    },
    StartVoice {
        ticket: Ticket,
        config: VoiceConfig,
    },
    StopVoice {
        ticket: Ticket,
    },
    SetVoiceMuted {
        ticket: Ticket,
        generation: Ticket,
        muted: bool,
    },
    EnumerateInputs {
        ticket: Ticket,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase<C> {
    Off,
    Starting {
        ticket: Ticket,
        config: C,
    },
    Running {
        generation: Ticket,
        config: C,
    },
    Stopping {
        ticket: Ticket,
        generation: Ticket,
        config: C,
    },
    Failed {
        message: String,
    },
    /// Ownership/release could not be proved. Reopening is prohibited.
    Unconfirmed {
        message: String,
    },
}
impl<C> Default for Phase<C> {
    fn default() -> Self {
        Self::Off
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Lane<C> {
    desired: Option<C>,
    phase: Phase<C>,
}
impl<C> Default for Lane<C> {
    fn default() -> Self {
        Self {
            desired: None,
            phase: Phase::Off,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartFailure {
    Absent(String),
    Unconfirmed(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopEvidence {
    VerifiedReleased,
    Unconfirmed(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputReceipt {
    Confirmed(Vec<dewpoint_voice::InputDevice>),
    Failed(String),
    Ignored,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiPublication {
    Running(ApiConfig),
    Stopped(ApiConfig),
}
impl ApiPublication {
    pub fn op(self) -> Op {
        match self {
            Self::Running(config) => Op::SetApiStatus {
                running: true,
                port: config.port,
            },
            Self::Stopped(config) => Op::SetApiStatus {
                running: false,
                port: config.port,
            },
        }
    }
}
#[derive(Debug, Default)]
pub struct Transition {
    pub matched: bool,
    pub effects: Vec<Effect>,
    pub api_publication: Option<ApiPublication>,
}
#[derive(Debug, Default)]
pub struct ServiceLifecycle {
    admission: Option<ServiceAdmission>,
    closing: bool,
    next: u64,
    api: Lane<ApiConfig>,
    voice: Lane<VoiceConfig>,
    voice_status: Option<VoiceStatus>,
    voice_muted_requested: bool,
    pending_mute: Option<(Ticket, Ticket, bool)>,
    pending_inputs: Option<Ticket>,
    #[cfg(test)]
    legacy_voice_fixture:bool,
}
impl ServiceLifecycle {
    /// Default and detached construction can neither open nor enumerate a service.
    #[cfg(test)]
    pub fn detached() -> Self {
        Self::default()
    }
    /// Called only by the future owned host after approval. Constructor is inert.
    pub fn for_explicitly_owned_host(admission: ServiceAdmission) -> Self {
        Self {
            admission: Some(admission),
            ..Self::default()
        }
    }
    /// Existing fake Windows lifecycle tests exercise resource state without
    /// opening a microphone. Only those explicit fixtures opt into the old
    /// paths. This capability is absent from production binaries.
    #[cfg(test)]
    pub(crate) fn allow_legacy_voice_fixture(&mut self) {self.legacy_voice_fixture=true;}
    fn legacy_provider_allowed(&self)->bool {
        #[cfg(test)] {self.legacy_voice_fixture}
        #[cfg(not(test))] {false}
    }
    pub fn phase_api(&self) -> &Phase<ApiConfig> {
        &self.api.phase
    }
    pub fn phase_voice(&self) -> &Phase<VoiceConfig> {
        &self.voice.phase
    }
    pub fn voice_status(&self) -> Option<&VoiceStatus> {
        self.voice_status.as_ref()
    }
    pub fn is_closing(&self) -> bool {
        self.closing
    }
    #[cfg(test)]
    pub fn voice_muted_requested(&self) -> bool {
        self.voice_muted_requested
    }
    fn ticket(&mut self) -> Result<Ticket, Denied> {
        self.next = self.next.checked_add(1).ok_or(Denied::TicketExhausted)?;
        Ok(Ticket(self.next))
    }
    fn admit(&self, f: impl FnOnce(ServiceAdmission) -> bool) -> Result<(), Denied> {
        if self.closing {
            return Err(Denied::Closing);
        }
        if self.admission.is_some_and(f) {
            Ok(())
        } else {
            Err(Denied::NotAdmitted)
        }
    }
    /// Explicit API change only. Persisted `settings.api_enabled` is not admission.
    pub fn request_api(&mut self, config: Option<ApiConfig>) -> Result<Vec<Effect>, Denied> {
        if let Some(wanted) = config {
            self.admit(|a| a.loopback_control_api)?;
            if wanted.port < 1024 {
                return Err(Denied::InvalidPort);
            }
            // A new write-enabled listener is a distinct deliberate start,
            // never a rebind or an automatic completion after a prior mode.
            // Keep read-only rebind behavior for existing callers only.
            if matches!(&self.api.phase,
                Phase::Starting { config, .. } | Phase::Running { config, .. } | Phase::Stopping { config, .. }
                    if config.writes_enabled || wanted.writes_enabled)
                || self.api.desired.is_some_and(|desired| desired.writes_enabled)
            {
                return Err(Denied::Busy);
            }
        }
        if matches!(self.api.phase, Phase::Unconfirmed { .. }) {
            return Err(Denied::Unavailable);
        }
        self.api.desired = config;
        self.drive_api()
    }
    pub fn request_voice(&mut self, config: Option<VoiceConfig>) -> Result<Vec<Effect>, Denied> {
        if let Some(c) = &config {
            self.admit(|a| a.microphone && (!c.online_dictation || a.online_dictation))?;
            if !c.provider.is_local() && !self.legacy_provider_allowed() {return Err(Denied::NotAdmitted);}
            if c.online_dictation && (c.provider.is_local() || !self.legacy_provider_allowed()) {return Err(Denied::NotAdmitted);}
            if c.input_id.as_ref().is_some_and(|s| {
                s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control)
            }) {
                return Err(Denied::InvalidInput);
            }
        }
        if matches!(self.voice.phase, Phase::Unconfirmed { .. }) {
            return Err(Denied::Unavailable);
        }
        if let Some(c) = &config {
            // The Windows reconfiguration path remains reachable only by
            // explicit fake fixtures. A local switch waits for verified
            // stop; never reopen, migrate, or change local model while active.
            if c.provider.is_local()
                && (!matches!(self.voice.phase, Phase::Off) || self.voice.desired.is_some())
            {
                return Err(Denied::Busy);
            }
            if self.voice.desired.as_ref().is_some_and(|current| {
                current.provider != c.provider || current.provider.is_local()
            }) {
                return Err(Denied::Busy);
            }
            if matches!(&self.voice.phase,
                Phase::Starting { config, .. } | Phase::Running { config, .. } | Phase::Stopping { config, .. }
                    if config.provider != c.provider || config.provider.is_local())
            {
                return Err(Denied::Busy);
            }
        } else if matches!(self.voice.phase, Phase::Failed { .. }) {
            // No resource was acquired in a Failed (Absent) start. Explicit
            // reset returns to Off, which permits a later deliberate local start.
            self.voice.phase = Phase::Off;
        }
        // A fresh explicit enable may start the microphone. Editing the selected
        // input/dictation while muted must not reopen it; retain the mute intent.
        if config.is_some() && self.voice.desired.is_none() {
            self.voice_muted_requested = false;
        }
        self.voice.desired = config;
        if self.voice.desired.is_none() {
            self.voice_muted_requested = true;
        }
        self.drive_voice()
    }
    fn drive_api(&mut self) -> Result<Vec<Effect>, Denied> {
        match self.api.phase.clone() {
            Phase::Off | Phase::Failed { .. } => {
                if let Some(config) = self.api.desired {
                    let ticket = self.ticket()?;
                    self.api.phase = Phase::Starting { ticket, config };
                    Ok(vec![Effect::StartApi { ticket, config }])
                } else {
                    Ok(vec![])
                }
            }
            Phase::Running { generation, config } if self.api.desired != Some(config) => {
                let ticket = self.ticket()?;
                self.api.phase = Phase::Stopping {
                    ticket,
                    generation,
                    config,
                };
                Ok(vec![Effect::StopApi { ticket }])
            }
            _ => Ok(vec![]),
        }
    }
    fn drive_voice(&mut self) -> Result<Vec<Effect>, Denied> {
        if self.pending_mute.is_some() {
            return Ok(vec![]);
        }
        match self.voice.phase.clone() {
            Phase::Off | Phase::Failed { .. } => {
                if self.voice_muted_requested {
                    return Ok(vec![]);
                }
                if let Some(config) = self.voice.desired.clone() {
                    let ticket = self.ticket()?;
                    self.voice.phase = Phase::Starting {
                        ticket,
                        config: config.clone(),
                    };
                    self.voice_status = None;
                    Ok(vec![Effect::StartVoice { ticket, config }])
                } else {
                    Ok(vec![])
                }
            }
            Phase::Running { generation, config }
                if self.voice.desired.as_ref() != Some(&config) =>
            {
                let ticket = self.ticket()?;
                self.voice.phase = Phase::Stopping {
                    ticket,
                    generation,
                    config,
                };
                Ok(vec![Effect::StopVoice { ticket }])
            }
            _ => Ok(vec![]),
        }
    }
    pub fn complete_api_start(
        &mut self,
        ticket: Ticket,
        result: Result<ApiConfig, StartFailure>,
    ) -> Result<Transition, Denied> {
        let Phase::Starting {
            ticket: expected,
            config,
        } = self.api.phase
        else {
            return Ok(Transition::default());
        };
        if ticket != expected {
            return Ok(Transition::default());
        }
        let mut state = Transition {
            matched: true,
            ..Default::default()
        };
        match result {
            Ok(actual) if actual == config => {
                self.api.phase = Phase::Running {
                    generation: ticket,
                    config,
                };
                state.api_publication = Some(ApiPublication::Running(config));
            }
            Ok(_) => {
                self.api.desired = None;
                self.api.phase = Phase::Unconfirmed {
                    message: "Host returned a different API port or write policy; verify listener closure.".into(),
                };
            }
            Err(StartFailure::Absent(message)) => {
                self.api.desired = None;
                self.api.phase = Phase::Failed { message };
                state.api_publication = Some(ApiPublication::Stopped(config));
            }
            Err(StartFailure::Unconfirmed(message)) => {
                self.api.desired = None;
                self.api.phase = Phase::Unconfirmed { message };
            }
        }
        state.effects = self.drive_api()?;
        Ok(state)
    }
    pub fn complete_api_stop(
        &mut self,
        ticket: Ticket,
        evidence: StopEvidence,
    ) -> Result<Transition, Denied> {
        let Phase::Stopping {
            ticket: expected,
            config,
            ..
        } = self.api.phase
        else {
            return Ok(Transition::default());
        };
        if ticket != expected {
            return Ok(Transition::default());
        }
        let mut state = Transition {
            matched: true,
            ..Default::default()
        };
        match evidence {
            StopEvidence::VerifiedReleased => {
                self.api.phase = Phase::Off;
                state.api_publication = Some(ApiPublication::Stopped(config));
            }
            StopEvidence::Unconfirmed(message) => {
                self.api.desired = None;
                self.api.phase = Phase::Unconfirmed { message };
            }
        }
        state.effects = self.drive_api()?;
        Ok(state)
    }
    pub fn complete_voice_start(
        &mut self,
        ticket: Ticket,
        result: Result<VoiceStatus, StartFailure>,
    ) -> Result<Transition, Denied> {
        let Phase::Starting {
            ticket: expected,
            config,
        } = self.voice.phase.clone()
        else {
            return Ok(Transition::default());
        };
        if ticket != expected {
            return Ok(Transition::default());
        }
        match result {
            Ok(status) => {
                self.voice_muted_requested |= status.state == VoiceState::Muted;
                self.voice_status = Some(status);
                self.voice.phase = Phase::Running {
                    generation: ticket,
                    config,
                };
            }
            Err(StartFailure::Absent(message)) => {
                self.voice.desired = None;
                self.voice.phase = Phase::Failed { message };
                self.voice_status = None;
            }
            Err(StartFailure::Unconfirmed(message)) => {
                self.voice.desired = None;
                self.voice.phase = Phase::Unconfirmed { message };
                self.voice_status = None;
            }
        }
        Ok(Transition {
            matched: true,
            effects: self.drive_voice()?,
            api_publication: None,
        })
    }
    pub fn complete_voice_stop(
        &mut self,
        ticket: Ticket,
        evidence: StopEvidence,
    ) -> Result<Transition, Denied> {
        let Phase::Stopping {
            ticket: expected, ..
        } = self.voice.phase
        else {
            return Ok(Transition::default());
        };
        if ticket != expected {
            return Ok(Transition::default());
        }
        self.voice_status = None;
        match evidence {
            StopEvidence::VerifiedReleased => self.voice.phase = Phase::Off,
            StopEvidence::Unconfirmed(message) => {
                self.voice_muted_requested = true;
                self.voice.desired = None;
                self.voice.phase = Phase::Unconfirmed { message };
            }
        }
        Ok(Transition {
            matched: true,
            effects: self.drive_voice()?,
            api_publication: None,
        })
    }
    /// A status from a retired worker generation cannot revive a stopped UI.
    pub fn observe_voice(&mut self, generation: Ticket, status: VoiceStatus) -> bool {
        if !matches!(self.voice.phase,Phase::Running{generation:expected,..} if generation==expected)
        {
            return false;
        }
        if status.state == VoiceState::Muted {
            self.voice_muted_requested = true;
        }
        self.voice_status = Some(status);
        true
    }
    pub fn request_mute(&mut self, muted: bool) -> Result<Effect, Denied> {
        if !muted {
            self.admit(|a| a.microphone)?;
        }
        if self.pending_mute.is_some() {
            return Err(Denied::Busy);
        }
        if !muted
            && self.voice_muted_requested
            && self.voice.desired.is_some()
            && matches!(self.voice.phase, Phase::Off)
        {
            // The selected input changed while muted and the previous worker is
            // verified closed. Only this explicit Unmute may start the new input.
            self.voice_muted_requested = false;
            return self
                .drive_voice()?
                .into_iter()
                .next()
                .ok_or(Denied::Unavailable);
        }
        let Phase::Running { generation, config } = &self.voice.phase else {
            return Err(Denied::Unavailable);
        };
        if self.voice.desired.as_ref() != Some(config) {
            return Err(Denied::Unavailable);
        }
        let generation = *generation;
        let ticket = self.ticket()?;
        self.voice_muted_requested = muted;
        self.pending_mute = Some((ticket, generation, muted));
        Ok(Effect::SetVoiceMuted {
            ticket,
            generation,
            muted,
        })
    }
    pub fn complete_mute(
        &mut self,
        ticket: Ticket,
        result: Result<VoiceStatus, String>,
    ) -> Result<Transition, Denied> {
        let Some((expected, generation, muted)) = self.pending_mute else {
            return Ok(Transition::default());
        };
        if ticket != expected {
            return Ok(Transition::default());
        }
        self.pending_mute = None;
        match result {
            Ok(status) => {
                self.voice_muted_requested = self.closing
                    || self.voice.desired.is_none()
                    || muted
                    || status.state == VoiceState::Muted;
                self.observe_voice(generation, status);
            }
            Err(_) => {
                self.voice_muted_requested = true;
                self.voice.desired = None;
            }
        }
        Ok(Transition {
            matched: true,
            effects: self.drive_voice()?,
            api_publication: None,
        })
    }
    /// Input enumeration is explicit and doesn't open a recognizer.
    pub fn request_inputs(&mut self) -> Result<Effect, Denied> {
        self.admit(|a| a.microphone)?;
        if self.pending_inputs.is_some() {
            return Err(Denied::Busy);
        }
        let ticket = self.ticket()?;
        self.pending_inputs = Some(ticket);
        Ok(Effect::EnumerateInputs { ticket })
    }
    pub fn complete_inputs(
        &mut self,
        ticket: Ticket,
        result: Result<Vec<dewpoint_voice::InputDevice>, String>,
    ) -> InputReceipt {
        if self.pending_inputs != Some(ticket) {
            return InputReceipt::Ignored;
        }
        self.pending_inputs = None;
        if self.closing {
            return InputReceipt::Ignored;
        }
        match result {
            Ok(v) => InputReceipt::Confirmed(v),
            Err(e) => InputReceipt::Failed(e),
        }
    }
    /// Closing disables routing immediately and sequences stop behind an in-flight
    /// start/mute. The owner must keep polling receipts and retain runtime ownership
    /// until quiescent or explicitly report an unconfirmed shutdown.
    pub fn shutdown(&mut self) -> Result<Vec<Effect>, Denied> {
        self.closing = true;
        self.api.desired = None;
        self.voice.desired = None;
        self.voice_muted_requested = true;
        let mut out = self.drive_api()?;
        out.extend(self.drive_voice()?);
        Ok(out)
    }
    pub fn verified_quiescent(&self) -> bool {
        matches!(self.api.phase, Phase::Off | Phase::Failed { .. })
            && matches!(self.voice.phase, Phase::Off | Phase::Failed { .. })
            && self.pending_mute.is_none()
            && self.pending_inputs.is_none()
    }
    /// Owner must supply independent proof the unknown resource is gone. This never
    /// retries automatically: a fresh explicit request is required to open again.
    pub fn confirm_unknown_closed(&mut self, kind: ServiceKind) -> bool {
        match kind {
            #[cfg(test)]
            ServiceKind::Api if matches!(self.api.phase, Phase::Unconfirmed { .. }) => {
                self.api.phase = Phase::Off;
                true
            }
            ServiceKind::Voice if matches!(self.voice.phase, Phase::Unconfirmed { .. }) => {
                self.voice.phase = Phase::Off;
                self.voice_status = None;
                true
            }
            _ => false,
        }
    }
    /// Routes only fresh accepted events from the currently active worker.
    pub fn voice_event(
        &mut self,
        generation: Ticket,
        event: &VoiceEvent,
        snap: &Snapshot,
    ) -> VoiceRoute {
        let Phase::Running {
            generation: expected,
            ref config,
        } = self.voice.phase
        else {
            return VoiceRoute::Ignored;
        };
        if expected != generation
            || (!config.provider.is_local()&&!self.legacy_provider_allowed())
            || self.closing
            || self.voice_muted_requested
            || self.pending_mute.is_some()
            || self
                .voice_status
                .as_ref()
                .is_none_or(|s| s.state != VoiceState::Listening)
        {
            return VoiceRoute::Ignored;
        }
        if matches!(event.command, VoiceCommand::Mute) {
            self.voice_muted_requested = true;
            return VoiceRoute::VoiceAlreadyMuteRequested;
        }
        let route = plan_voice(&event.command, snap);
        if config.provider.is_local() && matches!(&route, VoiceRoute::OwnerReview(_) | VoiceRoute::StartDabTimed { .. }) {
            // Defense in depth: arbitrary local transcripts cannot be routed
            // into physical operations, even if a backend emits an unexpected
            // valid physical command.
            return VoiceRoute::LocalVoiceNotApplied(event.command.clone());
        }
        route
    }

    /// Separate, typed, local recognizer review channel. It cannot enter
    /// plan_voice or manufacture either Windows timed-start or an Engine Op.
    pub fn voice_review_event(&self, generation: Ticket, event: &VoiceReviewEvent, snap: &Snapshot) -> VoiceRoute {
        let Phase::Running { generation: expected, ref config } = self.voice.phase else { return VoiceRoute::Ignored; };
        if expected != generation || !config.provider.is_local() || self.closing
            || self.voice_muted_requested || self.pending_mute.is_some()
            || self.voice_status.as_ref().is_none_or(|s| s.state != VoiceState::Listening)
            || !review_is_physical(&event.command)
            || (event.stop_evidence==VoiceStopEvidence::ActiveSessionStop
                && (event.command != VoiceCommand::StopSession || !active_stop_session(snap)))
            || event.utterance_started_at>event.emitted_at
            || !review_age_valid(event.emitted_at, std::time::Instant::now())
        {
            return VoiceRoute::Ignored;
        }
        VoiceRoute::LocalPhysicalReview(LocalVoiceReview::capture(generation,event,snap,self.voice_status.as_ref().map(|v|v.wake_word.as_str())))
    }
    /// A second, separately typed exact same-wake decision is never itself an
    /// Engine operation. The UI still owns the one-use reviewed start lease.
    pub fn voice_review_decision(&self,generation:Ticket,event:&VoiceReviewDecisionEvent)->VoiceRoute {
        let Phase::Running { generation:expected,ref config }=self.voice.phase else {return VoiceRoute::Ignored;};
        if expected!=generation || !config.provider.is_local() || self.closing || self.voice_muted_requested
            || self.pending_mute.is_some() || self.voice_status.as_ref().is_none_or(|s|s.state!=VoiceState::Listening)
            || event.utterance_started_at>event.emitted_at
            || !review_age_valid(event.emitted_at,std::time::Instant::now()) {
            return VoiceRoute::Ignored;
        }
        VoiceRoute::LocalStartDecision {generation,decision:event.decision,emitted_at:event.emitted_at,utterance_started_at:event.utterance_started_at}
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceKind {
    // The real host has no API unknown-release proof path. Retain the pure
    // independent-proof admission test without exposing an unwired route.
    #[cfg(test)]
    Api,
    Voice,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalPage {
    Dashboard,
    Curves,
    Profiles,
    Lantern,
    History,
    Achievements,
    Settings,
    Appearance,
}
/// Existing Windows timed-start authorizations were formerly reconstructed
/// from whatever device happened to be current when the UI drained a reply.
/// Bind this host-observed route to one exact device and active flash profile;
/// the serialized physical-control admission remains authoritative.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedVoiceScope {
    device: dewpoint_core::engine::PhysicalDeviceScope,
    active: dewpoint_core::profile::Profile,
    chamber: dewpoint_core::fields::ChamberType,
    observed_ms: u64,
    captured: std::time::Instant,
}
impl TimedVoiceScope {
    fn capture(s: &Snapshot, observed: std::time::Instant, wall_ms: u64) -> Option<Self> {
        let device = dewpoint_core::engine::PhysicalDeviceScope::from_snapshot(s)?;
        let slot = s.active_slot?;
        let mut profiles = s.profiles.iter().filter(|p| p.slot == slot);
        let active = profiles.next()?.clone();
        let chamber = s.device.as_ref()?.chamber;
        if slot as usize >= dewpoint_core::profile::SLOT_COUNT || profiles.next().is_some()
            || s.live.stale || s.live.updated_ms == 0
            || wall_ms.checked_sub(s.live.updated_ms).is_none_or(|age| age > crate::control_intents::MAX_TELEMETRY_AGE_MS)
        {
            return None;
        }
        Some(Self { device, active, chamber, observed_ms: s.live.updated_ms, captured: observed })
    }
    pub fn matches_snapshot(&self, s: &Snapshot, now: std::time::Instant, wall_ms: u64) -> bool {
        now.checked_duration_since(self.captured).is_some_and(|age| age <= std::time::Duration::from_secs(2))
            && self.device.matches_snapshot(s)
            && !s.live.stale && s.live.updated_ms >= self.observed_ms
            && wall_ms.checked_sub(s.live.updated_ms).is_some_and(|age| age <= crate::control_intents::MAX_TELEMETRY_AGE_MS)
            && s.active_slot == Some(self.active.slot)
            && s.device.as_ref().is_some_and(|d| d.chamber == self.chamber)
            && {
                let mut p = s.profiles.iter().filter(|p| p.slot == self.active.slot);
                p.next() == Some(&self.active) && p.next().is_none()
            }
    }
}
fn wall_now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |v| v.as_millis().min(u64::MAX as u128) as u64)
}

fn review_age_valid(emitted: std::time::Instant, now: std::time::Instant) -> bool {
    now.checked_duration_since(emitted).is_some_and(|age| age <= std::time::Duration::from_secs(2))
}
pub(crate) fn is_absolute_voice_lighting(command:&VoiceCommand)->bool {
    matches!(command,VoiceCommand::LanternOn|VoiceCommand::LanternOff|VoiceCommand::LanternSelect(_)|VoiceCommand::SetBrightness(_)
        |VoiceCommand::AutoSessionGlow(_)|VoiceCommand::RunLedShow(_)|VoiceCommand::StopLedShow|VoiceCommand::SetPalette(_))
}
fn review_is_physical(command: &VoiceCommand) -> bool {
    use VoiceCommand as V;
    match command {
        V::StartSession | V::StartDabTimed { .. } | V::StartDabSpecified { .. } | V::StopSession | V::Boost
        | V::AddTemp(_) | V::AddTime(_) | V::SetTemp(_) | V::SetTime(_) | V::SelectSlot(_)
        | V::RunCurve(_) | V::StopCurve | V::LanternOn | V::LanternOff | V::LanternSelect(_)
        | V::SetBrightness(_) | V::BrightnessUp | V::BrightnessDown | V::LedSpeedUp
        | V::LedSpeedDown | V::RunLedShow(_) | V::StopLedShow | V::AutoSessionGlow(_)
        | V::SetPalette(_) | V::Scan | V::Disconnect | V::PowerOff | V::Sleep => true,
        V::HandsFree(_) | V::OpenTab(_) | V::OpenHud | V::CloseHud | V::MoveHud(_) | V::NudgeHud { .. }
        | V::ResetHudPosition | V::ShowScores | V::ReadStatus(_) | V::Mute | V::Unmute
        | V::SetTheme(_) | V::NextTheme | V::PreviousTheme | V::SetPreference { .. } | V::SetTextSize(_)
        | V::SetReplyLength(_) | V::OpenDevicePicker | V::ShowShortcuts | V::OpenCommandPalette
        | V::CloseDialog | V::ShowDailyChallenge | V::OpenLastSession | V::FilterHistory(_) => false,
    }
}
fn unique_review_profile(s: &Snapshot, slot: u8) -> Option<dewpoint_core::profile::Profile> {
    if slot as usize >= dewpoint_core::profile::SLOT_COUNT { return None; }
    let mut rows=s.profiles.iter().filter(|p|p.slot==slot);
    let p=rows.next()?.clone();
    rows.next().is_none().then_some(p)
}
/// Snapshot-bound review evidence; heat and other unsupported controls still
/// require their dedicated guarded admission. Absolute lighting may produce
/// only a separately checked scoped operation, not dispatch it.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalVoiceReview {
    pub generation: Ticket,
    pub command: VoiceCommand,
    start_mode:VoiceStartMode,
    exact_wake_start:bool,
    acknowledged_wake:Option<String>,
    stop_evidence:VoiceStopEvidence,
    emitted_at: std::time::Instant,
    device: Option<dewpoint_core::engine::PhysicalDeviceScope>,
    active: Option<TimedVoiceScope>,
    requested_profile: Option<dewpoint_core::profile::Profile>,
    lighting_basis: Option<crate::voice_lighting::VoiceLightingBasis>,
    observed_active_slot:Option<u8>,
    observed_ms: u64,
    host_fresh: bool,
    heating: bool,
    observed_active_stop_session: bool,
    session_start: Option<String>,
    target_f: f64,
    total_s: f64,
    cutoff: bool,
    cutoff_f: f64,
}
/// Stop without a verified wake is restricted to observed heating/curve state,
/// not idle, a pending start, a scan, or an unknown/unverified device. The
/// original device scope and session start identity are rechecked at dispatch.
pub(crate) fn active_stop_session(s:&Snapshot)->bool {
    dewpoint_core::engine::PhysicalDeviceScope::from_snapshot(s).is_some()
        && (s.live.heating || s.session.active || s.live.state.is_heating() || s.curve_run.is_some())
}
impl LocalVoiceReview {
    fn capture(generation: Ticket,event: &VoiceReviewEvent,s: &Snapshot,wake:Option<&str>)->Self {
        let requested_profile=if let VoiceCommand::SelectSlot(slot)=event.command {unique_review_profile(s,slot)} else {None};
        let wall=wall_now_ms();
        let lighting_basis=if is_absolute_voice_lighting(&event.command) {
            crate::voice_lighting::VoiceLightingBasis::capture(s,wall)
        } else {None};
        Self {
            generation,command:event.command.clone(),emitted_at:event.emitted_at,
            start_mode:event.start_mode,stop_evidence:event.stop_evidence,acknowledged_wake:wake.map(str::to_owned),
            exact_wake_start:event.start_evidence==VoiceStartEvidence::ExactLiteral&&(wake.is_some_and(|w|dewpoint_voice::exact_direct_start_phrase(&event.phrase,w))||dewpoint_voice::exact_direct_start_phrase(&event.phrase,"")),
            device:dewpoint_core::engine::PhysicalDeviceScope::from_snapshot(s),
            active:TimedVoiceScope::capture(s,std::time::Instant::now(),wall),
            lighting_basis,requested_profile,observed_active_slot:s.active_slot,observed_ms:s.live.updated_ms,
            host_fresh:!s.live.stale && s.live.updated_ms!=0 && wall.checked_sub(s.live.updated_ms)
                .is_some_and(|age|age<=crate::control_intents::MAX_TELEMETRY_AGE_MS),
            heating:s.live.heating,
            observed_active_stop_session:active_stop_session(s),
            session_start:s.session.started_at.clone(),target_f:s.live.target_f,total_s:s.live.total_s,
            cutoff:s.settings.emergency_cutoff,cutoff_f:s.settings.emergency_cutoff_f,
        }
    }
    #[cfg(test)]
    pub(crate) fn fixture(generation:Ticket,command:VoiceCommand,s:&Snapshot,emitted_at:std::time::Instant)->Self {
        Self::capture(generation,&VoiceReviewEvent {command,phrase:"fixture".into(),emitted_at,utterance_started_at:emitted_at,start_mode:VoiceStartMode::Confirm,start_evidence:VoiceStartEvidence::ReviewOnly,stop_evidence:VoiceStopEvidence::NotStop},s,Some("puffco"))
    }
    pub fn is_fresh(&self,now:std::time::Instant)->bool {review_age_valid(self.emitted_at,now)}
    pub fn emitted_at(&self)->std::time::Instant {self.emitted_at}
    pub(crate) fn lighting_plan(&self,ctx:crate::live_device_control_candidate::Context<'_>,
        now:std::time::Instant,wall:u64)->Result<(dewpoint_core::engine::PhysicalDeviceScope,dewpoint_core::engine::Op),String> {
        if !self.is_fresh(now) {return Err("Voice lighting request expired. Repeat it.".into());}
        self.lighting_basis.as_ref().ok_or_else(||"No fresh, verified idle lighting state was observed at recognition.".to_owned())?
            .plan(&self.command,ctx,wall).map_err(|e|e.reason())
    }
    pub fn start_mode_matches(&self,mode:VoiceStartMode,wake:&str)->bool {
        self.start_mode==mode&&self.acknowledged_wake.as_deref()==Some(wake)
    }
    pub fn permits_direct_start(&self,mode:VoiceStartMode,wake:&str)->bool {
        self.command==VoiceCommand::StartSession && mode==VoiceStartMode::Direct
            && self.start_mode_matches(mode,wake)&&self.exact_wake_start
    }
    pub fn is_stop_followup(&self)->bool {self.command==VoiceCommand::StopSession&&self.stop_evidence==VoiceStopEvidence::FollowupAfterStart}
    pub fn is_active_session_stop(&self)->bool {self.command==VoiceCommand::StopSession&&self.stop_evidence==VoiceStopEvidence::ActiveSessionStop}
    pub fn device_matches(&self,s:&Snapshot)->bool {self.device.as_ref().is_some_and(|d|d.matches_snapshot(s))}
    /// Capture an independently confirmed *normal* profile start proposal,
    /// never a timed override. The deadline starts at recognition, not drain.
    pub fn start_scope(&self,s:&Snapshot,now:std::time::Instant,wall:u64)->Option<VoiceStartScope> {
        if self.command!=VoiceCommand::StartSession || self.context(s,now,wall).is_err() || self.heating
            || self.cutoff!=s.settings.emergency_cutoff || self.cutoff_f!=s.settings.emergency_cutoff_f {return None;}
        let active=self.active.as_ref()?;
        let scope=VoiceStartScope {
            generation:self.generation,emitted_at:self.emitted_at,
            deadline:self.emitted_at.checked_add(std::time::Duration::from_secs(8))?,
            device:active.device.clone(),profile:active.active.clone(),chamber:active.chamber,
            observed_ms:active.observed_ms,cutoff:self.cutoff,cutoff_f:self.cutoff_f,session_start:self.session_start.clone(),
            device_name:s.device.as_ref()?.name.clone(),
        };
        scope.matches(s,now,wall).then_some(scope)
    }

    /// Context for a manual confirmation prompt, never approval to act.
    pub fn context(&self,s:&Snapshot,now:std::time::Instant,wall:u64)->Result<String,String> {
        use VoiceCommand as V;
        if !self.is_fresh(now) { return Err("Voice review expired. Repeat the request or use the normal controls.".into()); }
        if matches!(&self.command,V::Scan) { return Ok("Device scan is still manual.".into()); }
        if matches!(&self.command,V::PowerOff|V::Sleep) { return Err("This device command is not exposed by Dewpoint.".into()); }
        let Some(device)=&self.device else {
            return Err(if s.carta.is_some() {"CARTA controls are read-only."} else {"No verified Puffco connection was observed; connect a device first."}.into());
        };
        if !device.matches_snapshot(s) { return Err("Device connection changed. Review the current device independently.".into()); }
        let name=s.device.as_ref().map(|d|d.name.trim()).filter(|name|!name.is_empty()).unwrap_or("Connected Puffco");
        // Manual emergency Stop and disconnect remain accessible without
        // fresh heat/slot data. Do not represent stale numbers as current.
        if matches!(&self.command,V::StopSession|V::StopCurve|V::Disconnect) {
            if self.is_active_session_stop() && (!self.observed_active_stop_session || !active_stop_session(s)
                || self.session_start!=s.session.started_at) {
                return Err("No current matching active session to stop.".into());
            }
            if self.command==V::StopSession && !s.live.stale && self.session_start!=s.session.started_at {
                return Err("Current session changed; use the manual emergency Stop if needed.".into());
            }
            return Ok(format!("Device: {name}. Use the current manual Stop/Disconnect control."));
        }
        if !self.host_fresh || s.live.stale || self.observed_ms==0 || s.live.updated_ms<self.observed_ms
            || wall.checked_sub(s.live.updated_ms).is_none_or(|age|age>crate::control_intents::MAX_TELEMETRY_AGE_MS)
        {
            return Err("Waiting for fresh device readings.".into());
        }
        let needs_active=matches!(&self.command,V::StartSession|V::StartDabTimed{..}|V::StartDabSpecified{..}|V::Boost|V::AddTemp(_)|V::AddTime(_)|V::SetTemp(_)|V::SetTime(_)|V::RunCurve(_));
        if needs_active && self.active.as_ref().is_none_or(|scope|!scope.matches_snapshot(s,now,wall)) {
            return Err("Active profile or device changed, or the profile is unverified.".into());
        }
        if let V::SelectSlot(slot)=self.command {
            if self.observed_active_slot!=s.active_slot || self.requested_profile.is_none() || self.requested_profile!=unique_review_profile(s,slot) {
                return Err("Requested flash slot is missing or changed; review it directly.".into());
            }
            return Ok(format!("Device: {name}; requested slot {}. Confirm using its displayed Select control.",usize::from(slot)+1));
        }
        if needs_active && (self.heating!=s.live.heating || self.session_start!=s.session.started_at
            || (self.heating && (!self.target_f.is_finite() || !self.total_s.is_finite()
                || self.target_f!=s.live.target_f || self.total_s!=s.live.total_s)))
        {
            return Err("Session or target changed; review the current controls.".into());
        }
        if let Some(active)=self.active.as_ref().filter(|scope|scope.matches_snapshot(s,now,wall)) {
            let target=if s.live.heating {s.live.target_f} else {active.active.temp_f};
            if target.is_finite() {
                return Ok(format!("Device: {name}; active slot {}; target {:.0} F.",usize::from(active.active.slot)+1,target));
            }
        }
        Ok(format!("Device: {name}. No control has been applied."))
    }
}

/// One-use, short-lived review evidence anchored to the exact physical profile
/// observed by the first utterance. This does not contain an Engine Op and
/// cannot substitute stale observations for the normal start control's checks.
#[derive(Debug,Clone,PartialEq)]
pub struct VoiceStartScope {
    pub generation:Ticket,
    pub emitted_at:std::time::Instant,
    pub deadline:std::time::Instant,
    device:dewpoint_core::engine::PhysicalDeviceScope,
    profile:dewpoint_core::profile::Profile,
    chamber:dewpoint_core::fields::ChamberType,
    observed_ms:u64,
    cutoff:bool,
    cutoff_f:f64,
    session_start:Option<String>,
    device_name:String,
}
impl VoiceStartScope {
    pub fn matches(&self,s:&Snapshot,now:std::time::Instant,wall:u64)->bool {
        now>=self.emitted_at && now<self.deadline
            && self.device.matches_snapshot(s)
            && s.device.as_ref().is_some_and(|d|d.chamber==self.chamber)
            && s.active_slot==Some(self.profile.slot)
            && unique_review_profile(s,self.profile.slot).as_ref()==Some(&self.profile)
            && self.cutoff==s.settings.emergency_cutoff && self.cutoff_f==s.settings.emergency_cutoff_f
            && self.session_start==s.session.started_at
            && !s.scan.scanning && !s.live.heating && !s.session.active && !s.session.curve_run
            && s.curve_run.is_none() && matches!(s.live.state,dewpoint_core::fields::OpState::Idle|dewpoint_core::fields::OpState::TempSelect)
            && !s.live.stale && s.live.updated_ms>=self.observed_ms
            && wall.checked_sub(s.live.updated_ms).is_some_and(|age|age<=crate::control_intents::MAX_TELEMETRY_AGE_MS)
    }
    /// Emergency grace only: retain exact physical identity and named profile
    /// while allowing the expected start transition from idle into warmup.
    pub fn stop_grace_scope_matches(&self,s:&Snapshot,now:std::time::Instant)->bool {
        now>=self.emitted_at&&now<self.deadline&&self.device.matches_snapshot(s)
            && s.device.as_ref().is_some_and(|d|d.chamber==self.chamber)
            && s.active_slot==Some(self.profile.slot)
            && unique_review_profile(s,self.profile.slot).as_ref()==Some(&self.profile)
            && self.cutoff==s.settings.emergency_cutoff&&self.cutoff_f==s.settings.emergency_cutoff_f
    }
    pub fn prior_session_start(&self)->Option<&str> {self.session_start.as_deref()}
    pub fn summary(&self)->String {
        let name=if self.device_name.trim().is_empty() {"Connected Puffco"} else {self.device_name.trim()};
        format!("{name} · slot {} ({}) · {:.0} F · {:.0} s",usize::from(self.profile.slot)+1,self.profile.name,self.profile.temp_f,self.profile.duration_s)
    }
}
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceRoute {
    Ignored,
    UnknownPage,
    OpenPage(LocalPage),
    HandsFree(dewpoint_voice::HandsFree),
    OpenHud,
    CloseHud,
    MoveHud(HudPosition),
    NudgeHud { dx: i32, dy: i32 },
    ResetHudPosition,
    /// Start the active profile now with only the session length overridden (15-120 s).
    StartDabTimed { duration_s: u32, scope: TimedVoiceScope },
    ShowScores,
    SetTheme(String),
    NextTheme,
    PreviousTheme,
    SetPreference { option: dewpoint_voice::AppPreference, on: Option<bool> },
    SetTextSize(u8),
    SetReplyLength(u8),
    OpenDevicePicker,
    ShowShortcuts,
    OpenCommandPalette,
    CloseDialog,
    ShowDailyChallenge,
    OpenLastSession,
    FilterHistory(crate::read_views::SessionFilter),
    /// A UI-only read of the latest observed Snapshot at receipt. Never
    /// invokes a device operation, extra BLE poll or external transmission.
    ReadStatus(VoiceStatusQuery),
    VoiceAlreadyMuteRequested,
    ExplicitUnmuteRequired,
    /// Conservatively preserve original recognized hardware/persistent-control
    /// intent. No automatic dispatch; future owner must independently approve
    /// device operations and route through the real core with current validation.
    OwnerReview(VoiceCommand),
    /// A local speech model attempted to produce a non-UI route; no action.
    LocalVoiceNotApplied(VoiceCommand),
    LocalPhysicalReview(LocalVoiceReview),
    LocalStartDecision { generation:Ticket,decision:VoiceReviewDecision,emitted_at:std::time::Instant,utterance_started_at:std::time::Instant },
    LocalStartInvalidated(Ticket),
}
fn plan_voice(cmd: &VoiceCommand, snap: &Snapshot) -> VoiceRoute {
    use LocalPage as P;
    use VoiceCommand as V;
    match cmd {
        V::HandsFree(action) => VoiceRoute::HandsFree(action.clone()),
        V::OpenTab(name) => {
            let n = name.to_ascii_lowercase();
            let page = if ["dash", "control", "deck", "home"]
                .iter()
                .any(|w| n.contains(w))
            {
                Some(P::Dashboard)
            } else if n.contains("curve") {
                Some(P::Curves)
            } else if n.contains("profile") || n.contains("flash") {
                Some(P::Profiles)
            } else if ["lantern", "mood", "light"].iter().any(|w| n.contains(w)) {
                Some(P::Lantern)
            } else if n.contains("session") || n.contains("history") {
                Some(P::History)
            } else if n.contains("achievement") {
                Some(P::Achievements)
            } else if n.contains("setting") {
                Some(P::Settings)
            } else if n.contains("appearance") || n.contains("theme") {
                Some(P::Appearance)
            } else {
                None
            };
            page.map(VoiceRoute::OpenPage)
                .unwrap_or(VoiceRoute::UnknownPage)
        }
        V::OpenHud => VoiceRoute::OpenHud,
        V::CloseHud => VoiceRoute::CloseHud,
        V::MoveHud(p) => VoiceRoute::MoveHud(*p),
        V::NudgeHud { dx, dy } => VoiceRoute::NudgeHud { dx: *dx, dy: *dy },
        V::ResetHudPosition => VoiceRoute::ResetHudPosition,
        V::StartDabTimed { duration_s } => TimedVoiceScope::capture(snap, std::time::Instant::now(), wall_now_ms())
            .map(|scope| VoiceRoute::StartDabTimed {duration_s:*duration_s,scope})
            .unwrap_or_else(|| VoiceRoute::OwnerReview(cmd.clone())),
        V::ShowScores => VoiceRoute::ShowScores,
        V::SetTheme(theme) => VoiceRoute::SetTheme(theme.clone()),
        V::NextTheme => VoiceRoute::NextTheme,
        V::PreviousTheme => VoiceRoute::PreviousTheme,
        V::SetPreference { option, on } => VoiceRoute::SetPreference { option: *option, on: *on },
        V::SetTextSize(value) => VoiceRoute::SetTextSize(*value),
        V::SetReplyLength(value) => VoiceRoute::SetReplyLength(*value),
        V::OpenDevicePicker => VoiceRoute::OpenDevicePicker,
        V::ShowShortcuts => VoiceRoute::ShowShortcuts,
        V::OpenCommandPalette => VoiceRoute::OpenCommandPalette,
        V::CloseDialog => VoiceRoute::CloseDialog,
        V::ShowDailyChallenge => VoiceRoute::ShowDailyChallenge,
        V::OpenLastSession => VoiceRoute::OpenLastSession,
        V::FilterHistory(filter) => VoiceRoute::FilterHistory(match filter {
            dewpoint_voice::HistoryFilterVoice::All => crate::read_views::SessionFilter::All,
            dewpoint_voice::HistoryFilterVoice::Profiles => crate::read_views::SessionFilter::Profile,
            dewpoint_voice::HistoryFilterVoice::Curves => crate::read_views::SessionFilter::Curve,
        }),
        V::ReadStatus(query)=>VoiceRoute::ReadStatus(*query),
        V::Mute => VoiceRoute::VoiceAlreadyMuteRequested,
        V::Unmute => VoiceRoute::ExplicitUnmuteRequired,
        // Exhaustive: future host can keep the full command without guessing a
        // payload or performing a physical action in the UI-only adapter.
        V::StartSession
        | V::StartDabSpecified { .. }
        | V::StopSession
        | V::Boost
        | V::AddTemp(_)
        | V::AddTime(_)
        | V::SetTemp(_)
        | V::SetTime(_)
        | V::SelectSlot(_)
        | V::RunCurve(_)
        | V::StopCurve
        | V::LanternOn
        | V::LanternOff
        | V::LanternSelect(_)
        | V::SetBrightness(_)
        | V::BrightnessUp
        | V::BrightnessDown
        | V::LedSpeedUp
        | V::LedSpeedDown
        | V::RunLedShow(_)
        | V::StopLedShow
        | V::AutoSessionGlow(_)
        | V::SetPalette(_)
        | V::Scan
        | V::Disconnect
        | V::PowerOff
        | V::Sleep => VoiceRoute::OwnerReview(cmd.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn owner() -> ServiceLifecycle {
        let mut life=ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission {
            loopback_control_api: true,
            microphone: true,
            online_dictation: false,
        });
        life.allow_legacy_voice_fixture();
        life
    }
    fn ticket(e: &Effect) -> Ticket {
        match e {
            Effect::StartApi { ticket, .. }
            | Effect::StopApi { ticket }
            | Effect::StartVoice { ticket, .. }
            | Effect::StopVoice { ticket }
            | Effect::SetVoiceMuted { ticket, .. }
            | Effect::EnumerateInputs { ticket } => *ticket,
        }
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
    fn cfg() -> VoiceConfig {
        VoiceConfig {
            input_id: None,
            online_dictation: false,
            provider: VoiceProvider::Windows,
        }
    }
    fn event(cmd: VoiceCommand) -> VoiceEvent {
        VoiceEvent {
            command: cmd,
            phrase: "fixture".into(),
        }
    }
    #[test]
    fn windows_timed_route_carries_host_device_profile_and_expiration() {
        use dewpoint_core::{fields::{Family, ChamberType}, snapshot::{ConnStatus, DeviceInfo, Snapshot}};
        let mut s = Snapshot::default();
        let wall = wall_now_ms();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("host-fixture".into());
        s.device = Some(DeviceInfo {family:Family::Peak,chamber:ChamberType::Xl,serial:"fixture".into(),..Default::default()});
        s.active_slot = Some(0);
        s.live.temp_display_epoch = Some(1);
        s.live.updated_ms = wall;
        let command = VoiceCommand::StartDabTimed {duration_s:45};
        let VoiceRoute::StartDabTimed {scope, ..} = plan_voice(&command,&s) else { panic!("expected bound timed route") };
        let now = std::time::Instant::now();
        assert!(scope.matches_snapshot(&s,now,wall));
        let mut different = s.clone();
        different.live.temp_display_epoch=Some(2);
        assert!(!scope.matches_snapshot(&different,now,wall));
        let mut different = s.clone();
        different.active_slot=Some(1);
        assert!(!scope.matches_snapshot(&different,now,wall));
        let mut different = s.clone();
        different.profiles[0].temp_f+=5.;
        assert!(!scope.matches_snapshot(&different,now,wall));
        assert!(!scope.matches_snapshot(&s,now+std::time::Duration::from_secs(3),wall));
        s.live.stale = true;
        assert_eq!(plan_voice(&command,&s),VoiceRoute::OwnerReview(command));
    }

    #[test]
    fn local_provider_only_starts_explicitly_from_off_and_never_routes_physical_commands() {
        use dewpoint_ai::catalog::SpeechModel;
        let local = VoiceConfig {
            input_id: Some("fixture-selected-mic".into()),
            online_dictation: false,
            provider: VoiceProvider::LocalWhisper(SpeechModel::BaseBalanced),
        };
        let mut c = owner();
        assert_eq!(c.request_voice(Some(VoiceConfig {input_id:Some("".into()), ..local.clone()})), Err(Denied::InvalidInput));
        let mut default_mic = owner();
        assert!(matches!(default_mic.request_voice(Some(VoiceConfig {input_id:None, ..local.clone()})).unwrap()[0], Effect::StartVoice {..}));
        let windows = c.request_voice(Some(cfg())).unwrap();
        let g = ticket(&windows[0]);
        c.complete_voice_start(g, Ok(status(VoiceState::Listening))).unwrap();
        assert_eq!(c.request_voice(Some(local.clone())), Err(Denied::Busy));
        let stop = c.request_voice(None).unwrap();
        assert_eq!(c.request_voice(Some(local.clone())), Err(Denied::Busy));
        c.complete_voice_stop(ticket(&stop[0]), StopEvidence::VerifiedReleased).unwrap();
        let start = c.request_voice(Some(local.clone())).unwrap();
        let g = ticket(&start[0]);
        c.complete_voice_start(g, Ok(status(VoiceState::Listening))).unwrap();
        assert_eq!(c.request_voice(Some(cfg())), Err(Denied::Busy));
        assert_eq!(c.request_voice(Some(VoiceConfig {provider:VoiceProvider::LocalWhisper(SpeechModel::SmallAccuracy), ..local.clone()})), Err(Denied::Busy));
        let snap = Snapshot::default();
        assert_eq!(c.voice_event(g, &event(VoiceCommand::OpenHud), &snap), VoiceRoute::OpenHud);
        let navigation = dewpoint_voice::HandsFree::Page(3);
        assert_eq!(c.voice_event(g, &event(VoiceCommand::HandsFree(navigation.clone())), &snap),
            VoiceRoute::HandsFree(navigation));
        for command in [VoiceCommand::StartSession, VoiceCommand::StartDabTimed {duration_s:45}, VoiceCommand::SelectSlot(2), VoiceCommand::StopSession] {
            assert_eq!(c.voice_event(g,&event(command.clone()),&snap), VoiceRoute::LocalVoiceNotApplied(command));
        }
        let stop = c.request_voice(None).unwrap();
        c.complete_voice_stop(ticket(&stop[0]), StopEvidence::Unconfirmed("fixture".into())).unwrap();
        assert_eq!(c.request_voice(Some(cfg())), Err(Denied::Unavailable));
        assert_eq!(c.request_voice(Some(local)), Err(Denied::Unavailable));
    }

    #[test]
    fn direct_start_requires_captured_opt_in_and_exact_current_literal_wake() {
        let mut life=owner();
        let mut cfg=cfg();cfg.provider=VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast);
        let g=ticket(&life.request_voice(Some(cfg)).unwrap()[0]);
        let now=std::time::Instant::now();
        let base=VoiceReviewEvent{command:VoiceCommand::StartSession,phrase:"Jarvis, start a dab.".into(),
            start_mode:VoiceStartMode::Direct,start_evidence:VoiceStartEvidence::ExactLiteral,stop_evidence:VoiceStopEvidence::NotStop,
            utterance_started_at:now,emitted_at:now};
        let snap=Snapshot::default();
        let direct=LocalVoiceReview::capture(g,&base,&snap,Some("jarvis"));
        assert!(direct.permits_direct_start(VoiceStartMode::Direct,"jarvis"));
        assert!(!direct.permits_direct_start(VoiceStartMode::Confirm,"jarvis"));
        assert!(!direct.permits_direct_start(VoiceStartMode::Direct,"puffco"));
        for accepted in ["Jarvis, start a dab.","Hey Jarvis start dab.","Jarvis begin the session","Okay, Jarvis, start my session please.","Jarvis, start a new dab session now.","Jarvis, please start a dab, thanks.","Jarvis, um start a dab.","Jarvis, uh, please start session."] {
            let event=VoiceReviewEvent{phrase:accepted.into(),..base.clone()};
            assert!(LocalVoiceReview::capture(g,&event,&snap,Some("jarvis")).permits_direct_start(VoiceStartMode::Direct,"jarvis"),"{accepted}");
        }
        for rejected in ["Drivers, start a dab.","Jarvis start dab start session","Jarvis start a dab?","Jarvis start a dab for one minute","Jarvis start a dab at five fifty for two minutes","Jarvis, um uh start a dab.","Jarvis start a dab, um.","Jarvis, um start.","Jarvis, um start dab wait stop.","Jarvis, can you start a dab.","\"Jarvis start a dab.\"","Jarvis start a dab, stop.","Jarvis stop then start a dab.","Jarvis start this session."] {
            let event=VoiceReviewEvent{phrase:rejected.into(),..base.clone()};
            assert!(!LocalVoiceReview::capture(g,&event,&snap,Some("jarvis")).permits_direct_start(VoiceStartMode::Direct,"jarvis"),"{rejected}");
        }
        let timed=VoiceReviewEvent{command:VoiceCommand::StartDabSpecified{temp_f:550.0,duration_s:120},phrase:"Jarvis, start a dab at five fifty for two minutes.".into(),..base.clone()};
        assert!(!LocalVoiceReview::capture(g,&timed,&snap,Some("jarvis")).permits_direct_start(VoiceStartMode::Direct,"jarvis"));
        let confirm=VoiceReviewEvent{start_mode:VoiceStartMode::Confirm,..base.clone()};
        assert!(!LocalVoiceReview::capture(g,&confirm,&snap,Some("jarvis")).permits_direct_start(VoiceStartMode::Direct,"jarvis"));
        let repaired=VoiceReviewEvent{start_evidence:VoiceStartEvidence::ReviewOnly,..base.clone()};
        assert!(!LocalVoiceReview::capture(g,&repaired,&snap,Some("jarvis")).permits_direct_start(VoiceStartMode::Direct,"jarvis"));
        assert!(!LocalVoiceReview::capture(g,&base,&snap,Some("drivers")).permits_direct_start(VoiceStartMode::Direct,"drivers"));
    }

    #[test]
    fn typed_local_reviews_are_fresh_scoped_and_never_normal_timed_routes() {
        use dewpoint_core::{fields::{Family,ChamberType},snapshot::{ConnStatus,DeviceInfo,Snapshot}};
        let mut lifecycle=owner();
        let mut config=cfg();
        config.provider=VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast);
        let g=ticket(&lifecycle.request_voice(Some(config)).unwrap()[0]);
        lifecycle.complete_voice_start(g,Ok(status(VoiceState::Listening))).unwrap();
        let mut snap=Snapshot::default();
        snap.connection.status=ConnStatus::Connected;
        snap.connection.device_id=Some("review-test".into());
        snap.device=Some(DeviceInfo {name:"Fixture Puffco".into(),family:Family::Peak,chamber:ChamberType::Xl,serial:"review".into(),..Default::default()});
        snap.active_slot=Some(0);
        snap.live.temp_display_epoch=Some(1);
        snap.live.updated_ms=wall_now_ms();
        let now=std::time::Instant::now();
        let event=VoiceReviewEvent {command:VoiceCommand::StartDabTimed{duration_s:45},phrase:"Puffco, start dab for 45 seconds".into(),start_mode:VoiceStartMode::Confirm,start_evidence:VoiceStartEvidence::ReviewOnly,stop_evidence:VoiceStopEvidence::NotStop,utterance_started_at:now-std::time::Duration::from_millis(20),emitted_at:now-std::time::Duration::from_millis(10)};
        let VoiceRoute::LocalPhysicalReview(review)=lifecycle.voice_review_event(g,&event,&snap) else {panic!("typed review route missing")};
        assert_eq!(review.command,event.command);
        // The UI receives the route after its host scope was captured. Pin
        // that actual monotonic sample so this fixture cannot assess in the past.
        let assessed=review.active.as_ref().expect("fixture active slot").captured;
        let before_capture=assessed-std::time::Duration::from_millis(1);
        assert!(review.is_fresh(before_capture),"only the host scope is still in the future");
        assert!(review.context(&snap,before_capture,wall_now_ms()).unwrap_err().contains("profile"));
        let text=review.context(&snap,assessed,wall_now_ms()).unwrap();
        assert!(text.contains("Fixture Puffco")&&text.contains("active slot 1")&&text.contains("target"));
        assert_eq!(lifecycle.voice_event(g,&VoiceEvent{command:event.command.clone(),phrase:event.phrase.clone()},&snap),VoiceRoute::LocalVoiceNotApplied(event.command.clone()));
        assert_eq!(lifecycle.voice_review_event(Ticket(g.0+1),&event,&snap),VoiceRoute::Ignored);
        let old=VoiceReviewEvent{emitted_at:now-std::time::Duration::from_secs(3),..event.clone()};
        assert_eq!(lifecycle.voice_review_event(g,&old,&snap),VoiceRoute::Ignored);
        let ui_event=VoiceReviewEvent {command:VoiceCommand::OpenHud,..event.clone()};
        assert_eq!(lifecycle.voice_review_event(g,&ui_event,&snap),VoiceRoute::Ignored);
        let mut changed=snap.clone();
        changed.live.temp_display_epoch=Some(2);
        assert!(review.context(&changed,assessed,wall_now_ms()).unwrap_err().contains("changed"));
        let mut changed=snap.clone();
        changed.profiles[0].temp_f+=5.;
        assert!(review.context(&changed,assessed,wall_now_ms()).unwrap_err().contains("profile"));
        assert!(review.context(&snap,assessed+std::time::Duration::from_secs(3),wall_now_ms()).is_err());
        let mut stale=snap.clone();
        stale.live.stale=true;
        assert!(review.context(&stale,assessed,wall_now_ms()).unwrap_err().contains("fresh device readings"));
        let stop=VoiceReviewEvent {command:VoiceCommand::StopSession,..event.clone()};
        let VoiceRoute::LocalPhysicalReview(review)=lifecycle.voice_review_event(g,&stop,&stale) else {panic!("stop review missing")};
        assert!(review.context(&stale,std::time::Instant::now(),wall_now_ms()).is_ok(),"manual Stop remains visible on same device despite stale heat");
        lifecycle.request_mute(true).unwrap();
        assert_eq!(lifecycle.voice_review_event(g,&event,&snap),VoiceRoute::Ignored);
        let mut win=owner();
        let g=ticket(&win.request_voice(Some(cfg())).unwrap()[0]);
        win.complete_voice_start(g,Ok(status(VoiceState::Listening))).unwrap();
        assert_eq!(win.voice_review_event(g,&event,&snap),VoiceRoute::Ignored);
    }

    #[test]
    fn wake_free_stop_requires_verified_current_active_session_at_both_gates() {
        use dewpoint_core::{fields::{Family,OpState},snapshot::{ConnStatus,DeviceInfo}};
        let mut life=owner();
        let mut config=cfg();
        config.provider=VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast);
        let g=ticket(&life.request_voice(Some(config)).unwrap()[0]);
        life.complete_voice_start(g,Ok(status(VoiceState::Listening))).unwrap();
        let mut active=Snapshot::default();
        active.connection.status=ConnStatus::Connected;
        active.connection.device_id=Some("transport".into());
        active.device=Some(DeviceInfo{family:Family::Peak,serial:"fixture-serial".into(),..Default::default()});
        active.live.temp_display_epoch=Some(1);
        active.live.state=OpState::Idle;
        active.live.stale=false;active.live.heating=false;active.live.updated_ms=wall_now_ms();
        let now=std::time::Instant::now();
        let stop=VoiceReviewEvent {command:VoiceCommand::StopSession,phrase:"puff go stop".into(),start_mode:VoiceStartMode::Direct,
            start_evidence:VoiceStartEvidence::ReviewOnly,stop_evidence:VoiceStopEvidence::ActiveSessionStop,utterance_started_at:now,emitted_at:now};
        assert!(matches!(life.voice_review_event(g,&stop,&active),VoiceRoute::Ignored),"idle device must not receive wake-free stop");
        active.live.heating=true;active.session.active=true;active.session.started_at=Some("current-session".into());
        let VoiceRoute::LocalPhysicalReview(review)=life.voice_review_event(g,&stop,&active) else {panic!("active-session stop must route")};
        assert!(review.is_active_session_stop());
        assert!(review.context(&active,std::time::Instant::now(),wall_now_ms()).is_ok());
        let stale_start=VoiceReviewEvent{command:VoiceCommand::StartSession,..stop.clone()};
        assert!(matches!(life.voice_review_event(g,&stale_start,&active),VoiceRoute::Ignored),"stop evidence can never route a Start");
        let mut replacement=active.clone();replacement.live.temp_display_epoch=Some(2);
        assert!(review.context(&replacement,std::time::Instant::now(),wall_now_ms()).is_err(),"new connection cannot inherit recognition");
        let mut replacement=active.clone();replacement.session.started_at=Some("different-session".into());replacement.live.stale=true;
        assert!(review.context(&replacement,std::time::Instant::now(),wall_now_ms()).is_err(),"even with stale telemetry, a replacement session cannot inherit wake-free Stop");
        let mut ended=active.clone();ended.live.heating=false;ended.session.active=false;
        assert!(review.context(&ended,std::time::Instant::now(),wall_now_ms()).is_err(),"ended session cannot inherit Stop");
        let disconnected=Snapshot::default();
        assert!(matches!(life.voice_review_event(g,&stop,&disconnected),VoiceRoute::Ignored));
        life.request_mute(true).unwrap();
        assert!(matches!(life.voice_review_event(g,&stop,&active),VoiceRoute::Ignored));
    }

    #[test]
    fn lighting_review_captures_exact_recognized_state_once() {
        use dewpoint_core::{codec::Rgb,fields::{Family,OpState},lantern::LanternKind,
            snapshot::{ConnStatus,DeviceInfo}};
        use crate::live_device_control_candidate as gate;
        let wall=wall_now_ms();
        let mut s=Snapshot::default();
        s.connection.status=ConnStatus::Connected;
        s.connection.device_id=Some("review-fixture-transport".into());
        s.device=Some(DeviceInfo{serial:"fixture-serial".into(),family:Family::Peak,brightness:120,..Default::default()});
        s.live.state=OpState::Idle;s.live.stale=false;s.live.updated_ms=wall;s.live.temp_display_epoch=Some(1);
        s.led.brightness=120;s.led.kind=Some(LanternKind::Static);s.lantern.kind=s.led.kind;
        s.led.color=Rgb::steady(12,34,56);s.lantern.color=s.led.color;
        let t=std::time::Instant::now();
        let r=LocalVoiceReview::fixture(Ticket(1),VoiceCommand::SetBrightness(128),&s,t);
        let plan=|snap:&Snapshot,now|r.lighting_plan(gate::Context{owner:gate::Owner::ExplicitLive,closed:false,pending:0,snapshot:snap},now,wall);
        assert!(matches!(plan(&s,t),Ok((_,dewpoint_core::engine::Op::SetBrightness{value:128}))));
        let mut changed=s.clone();changed.led.brightness=121;
        assert!(plan(&changed,t).is_err());
        changed=s.clone();changed.live.temp_display_epoch=Some(2);
        assert!(plan(&changed,t).is_err());
        assert!(plan(&s,t+std::time::Duration::from_secs(3)).is_err());
        let prior=LocalVoiceReview::fixture(Ticket(1),VoiceCommand::SetBrightness(128),&Snapshot::default(),t);
        assert!(prior.lighting_plan(gate::Context{owner:gate::Owner::ExplicitLive,closed:false,pending:0,snapshot:&s},t,wall).is_err());
    }

    #[test]
    fn actual_admission_is_local_whisper_only_and_no_online_fallback() {
        let mut life=ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission {
            microphone:true,loopback_control_api:true,online_dictation:true,
        });
        assert_eq!(life.request_voice(Some(cfg())),Err(Denied::NotAdmitted));
        assert_eq!(life.request_voice(Some(VoiceConfig{online_dictation:true,..cfg()})),Err(Denied::NotAdmitted));
        assert_eq!(life.request_voice(Some(VoiceConfig{
            provider:VoiceProvider::LocalWhisper(dewpoint_ai::catalog::SpeechModel::TinyFast),online_dictation:true,..cfg()
        })),Err(Denied::NotAdmitted));
        assert!(life.verified_quiescent());
        assert!(VoiceProvider::default().is_local());
        let local=VoiceConfig{provider:VoiceProvider::default(),..cfg()};
        let effects=life.request_voice(Some(local)).unwrap();
        let g=ticket(&effects[0]);
        life.complete_voice_start(g,Ok(status(VoiceState::Listening))).unwrap();
        let snap=Snapshot::default();
        for q in [VoiceStatusQuery::Battery,VoiceStatusQuery::Temperature,VoiceStatusQuery::Session,VoiceStatusQuery::Device,VoiceStatusQuery::Profile] {
            let command=VoiceCommand::ReadStatus(q);
            assert_eq!(life.voice_event(g,&event(command.clone()),&snap),VoiceRoute::ReadStatus(q));
            assert!(!review_is_physical(&command));
        }
        assert_eq!(life.voice_event(g,&event(VoiceCommand::StartSession),&snap),VoiceRoute::LocalVoiceNotApplied(VoiceCommand::StartSession));
        let specified=VoiceCommand::StartDabSpecified {temp_f:520.,duration_s:40};
        assert!(review_is_physical(&specified));
        assert_eq!(life.voice_event(g,&event(specified.clone()),&snap),VoiceRoute::LocalVoiceNotApplied(specified));
        let stop=life.request_voice(None).unwrap();
        life.complete_voice_stop(ticket(&stop[0]),StopEvidence::VerifiedReleased).unwrap();
        assert!(life.verified_quiescent());
    }

    #[test]
    fn inert_default_and_separate_admission() {
        let mut c = ServiceLifecycle::detached();
        assert!(c.verified_quiescent());
        assert_eq!(c.request_api(Some(ApiConfig::read_only(8137))), Err(Denied::NotAdmitted));
        assert_eq!(c.request_voice(Some(cfg())), Err(Denied::NotAdmitted));
        assert_eq!(c.request_inputs(), Err(Denied::NotAdmitted));
        let mut c = owner();
        assert_eq!(c.request_api(Some(ApiConfig::read_only(80))), Err(Denied::InvalidPort));
        assert_eq!(
            c.request_voice(Some(VoiceConfig {
                online_dictation: true,
                ..cfg()
            })),
            Err(Denied::NotAdmitted)
        );
    }
    #[test]
    fn api_rebind_requires_verified_stop_and_exact_ticket() {
        let mut c = owner();
        let e = c.request_api(Some(ApiConfig::read_only(8137))).unwrap();
        let t = ticket(&e[0]);
        assert!(
            !c.complete_api_start(Ticket(t.0 + 1), Ok(ApiConfig::read_only(8137)))
                .unwrap()
                .matched
        );
        assert_eq!(
            c.complete_api_start(t, Ok(ApiConfig::read_only(8137))).unwrap().api_publication,
            Some(ApiPublication::Running(ApiConfig::read_only(8137)))
        );
        let stop = c.request_api(Some(ApiConfig::read_only(8138))).unwrap();
        assert!(matches!(stop[0], Effect::StopApi { .. }));
        let tr = c
            .complete_api_stop(ticket(&stop[0]), StopEvidence::VerifiedReleased)
            .unwrap();
        assert_eq!(tr.api_publication, Some(ApiPublication::Stopped(ApiConfig::read_only(8137))));
        assert!(matches!(tr.effects[0], Effect::StartApi { config: ApiConfig { port: 8138, writes_enabled: false }, .. }));
    }
    #[test]
    fn api_write_policy_requires_fresh_explicit_start_and_exact_receipt() {
        let ro = ApiConfig::read_only(8137);
        let rw = ApiConfig::with_writes(8137);
        let mut lifecycle = owner();
        let effects = lifecycle.request_api(Some(ro)).unwrap();
        let start = ticket(&effects[0]);
        assert_eq!(lifecycle.request_api(Some(rw)), Err(Denied::Busy));
        let stale = lifecycle.complete_api_start(Ticket(start.0 + 1), Ok(rw)).unwrap();
        assert!(!stale.matched && stale.api_publication.is_none());
        assert_eq!(lifecycle.complete_api_start(start, Ok(ro)).unwrap().api_publication,
            Some(ApiPublication::Running(ro)));
        assert_eq!(lifecycle.request_api(Some(rw)), Err(Denied::Busy));
        let stop = ticket(&lifecycle.request_api(None).unwrap()[0]);
        assert_eq!(lifecycle.request_api(Some(rw)), Err(Denied::Busy));
        let stopped = lifecycle.complete_api_stop(stop, StopEvidence::VerifiedReleased).unwrap();
        assert_eq!(stopped.api_publication, Some(ApiPublication::Stopped(ro)));
        assert!(stopped.effects.is_empty());
        let start = ticket(&lifecycle.request_api(Some(rw)).unwrap()[0]);
        assert_eq!(lifecycle.complete_api_start(start, Ok(rw)).unwrap().api_publication,
            Some(ApiPublication::Running(rw)));
        assert_eq!(lifecycle.request_api(Some(ro)), Err(Denied::Busy));
        assert_eq!(lifecycle.request_api(Some(ApiConfig::with_writes(8138))), Err(Denied::Busy));
        let stop = ticket(&lifecycle.request_api(None).unwrap()[0]);
        assert_eq!(lifecycle.request_api(Some(ro)), Err(Denied::Busy));
        let stopped = lifecycle.complete_api_stop(stop, StopEvidence::VerifiedReleased).unwrap();
        assert!(stopped.effects.is_empty());
        let start = ticket(&lifecycle.request_api(Some(ro)).unwrap()[0]);
        let wrong = lifecycle.complete_api_start(start, Ok(rw)).unwrap();
        assert!(wrong.matched && wrong.api_publication.is_none() && wrong.effects.is_empty());
        assert!(matches!(lifecycle.phase_api(), Phase::Unconfirmed { .. }));
        assert_eq!(lifecycle.request_api(Some(ro)), Err(Denied::Unavailable));
        // Same port but a write-policy mismatch in the opposite direction is
        // also not an accepted automatic read-only fallback.
        let mut lifecycle = owner();
        let start = ticket(&lifecycle.request_api(Some(rw)).unwrap()[0]);
        let wrong = lifecycle.complete_api_start(start, Ok(ro)).unwrap();
        assert!(wrong.api_publication.is_none() && wrong.effects.is_empty());
        assert!(matches!(lifecycle.phase_api(), Phase::Unconfirmed { .. }));
    }
    #[test]
    fn timeout_stop_blocks_restart_no_false_off_status() {
        let mut c = owner();
        let e = c.request_api(Some(ApiConfig::read_only(8137))).unwrap();
        c.complete_api_start(ticket(&e[0]), Ok(ApiConfig::read_only(8137))).unwrap();
        let e = c.request_api(None).unwrap();
        let t = c
            .complete_api_stop(
                ticket(&e[0]),
                StopEvidence::Unconfirmed("client still active".into()),
            )
            .unwrap();
        assert!(t.api_publication.is_none());
        assert!(t.effects.is_empty());
        assert!(!c.verified_quiescent());
        assert_eq!(c.request_api(Some(ApiConfig::read_only(8138))), Err(Denied::Unavailable));
        assert!(c.confirm_unknown_closed(ServiceKind::Api));
        assert!(c.verified_quiescent());
    }
    #[test]
    fn failure_absent_no_retry_and_wrong_port_unconfirmed() {
        let mut c = owner();
        let e = c.request_api(Some(ApiConfig::read_only(8137))).unwrap();
        let t = c
            .complete_api_start(
                ticket(&e[0]),
                Err(StartFailure::Absent("bind conflict".into())),
            )
            .unwrap();
        assert!(t.effects.is_empty());
        assert!(c.verified_quiescent());
        let e = c.request_api(Some(ApiConfig::read_only(8137))).unwrap();
        let t = c.complete_api_start(ticket(&e[0]), Ok(ApiConfig::read_only(8138))).unwrap();
        assert!(t.api_publication.is_none());
        assert!(matches!(c.phase_api(), Phase::Unconfirmed { .. }));
    }
    #[test]
    fn shutdown_during_start_stops_on_receipt() {
        let mut c = owner();
        let e = c.request_voice(Some(cfg())).unwrap();
        let start = ticket(&e[0]);
        assert!(c.shutdown().unwrap().is_empty());
        let tr = c
            .complete_voice_start(start, Ok(status(VoiceState::Starting)))
            .unwrap();
        assert!(matches!(tr.effects[0], Effect::StopVoice { .. }));
        assert_eq!(
            c.voice_event(start, &event(VoiceCommand::OpenHud), &Snapshot::default()),
            VoiceRoute::Ignored
        );
        c.complete_voice_stop(ticket(&tr.effects[0]), StopEvidence::VerifiedReleased)
            .unwrap();
        assert!(c.verified_quiescent());
        assert_eq!(c.request_voice(Some(cfg())), Err(Denied::Closing));
    }
    #[test]
    fn voice_generation_mute_and_device_commands_gate() {
        let mut c = owner();
        let e = c.request_voice(Some(cfg())).unwrap();
        let g = ticket(&e[0]);
        c.complete_voice_start(g, Ok(status(VoiceState::Starting)))
            .unwrap();
        let snap = Snapshot::default();
        assert_eq!(
            c.voice_event(g, &event(VoiceCommand::OpenHud), &snap),
            VoiceRoute::Ignored
        );
        assert!(c.observe_voice(g, status(VoiceState::Listening)));
        assert_eq!(
            c.voice_event(
                g,
                &event(VoiceCommand::OpenTab("flash profiles".into())),
                &snap
            ),
            VoiceRoute::OpenPage(LocalPage::Profiles)
        );
        assert_eq!(
            c.voice_event(g, &event(VoiceCommand::StartSession), &snap),
            VoiceRoute::OwnerReview(VoiceCommand::StartSession)
        );
        assert_eq!(
            c.voice_event(Ticket(g.0 + 1), &event(VoiceCommand::OpenHud), &snap),
            VoiceRoute::Ignored
        );
        let e = c.request_mute(true).unwrap();
        c.complete_mute(ticket(&e), Ok(status(VoiceState::Muted)))
            .unwrap();
        assert_eq!(
            c.voice_event(g, &event(VoiceCommand::OpenHud), &snap),
            VoiceRoute::Ignored
        );
        let e = c.request_mute(false).unwrap();
        c.complete_mute(ticket(&e), Ok(status(VoiceState::Starting)))
            .unwrap();
        assert_eq!(
            c.voice_event(g, &event(VoiceCommand::OpenHud), &snap),
            VoiceRoute::Ignored
        );
        assert!(c.observe_voice(g, status(VoiceState::Listening)));
        assert_eq!(
            c.voice_event(g, &event(VoiceCommand::Mute), &snap),
            VoiceRoute::VoiceAlreadyMuteRequested
        );
        assert!(c.voice_muted_requested());
    }
    #[test]
    fn appearance_routes_and_hardware_review_are_explicit() {
        let snap = Snapshot::default();
        assert_eq!(plan_voice(&VoiceCommand::OpenTab("appearance".into()), &snap),
            VoiceRoute::OpenPage(LocalPage::Appearance));
        assert_eq!(plan_voice(&VoiceCommand::OpenTab("theme".into()), &snap),
            VoiceRoute::OpenPage(LocalPage::Appearance));
        assert_eq!(plan_voice(&VoiceCommand::OpenTab("unknown".into()), &snap),
            VoiceRoute::UnknownPage);
        let command = VoiceCommand::SelectSlot(2);
        assert_eq!(plan_voice(&command, &snap), VoiceRoute::OwnerReview(command));
        use dewpoint_voice::{AppPreference, HistoryFilterVoice};
        assert_eq!(plan_voice(&VoiceCommand::SetTheme("nord".into()), &snap), VoiceRoute::SetTheme("nord".into()));
        assert_eq!(plan_voice(&VoiceCommand::NextTheme, &snap), VoiceRoute::NextTheme);
        assert_eq!(plan_voice(&VoiceCommand::PreviousTheme, &snap), VoiceRoute::PreviousTheme);
        let pref = VoiceCommand::SetPreference { option: AppPreference::HighContrast, on: Some(true) };
        assert_eq!(plan_voice(&pref, &snap), VoiceRoute::SetPreference { option: AppPreference::HighContrast, on: Some(true) });
        assert_eq!(plan_voice(&VoiceCommand::SetTextSize(2), &snap), VoiceRoute::SetTextSize(2));
        assert_eq!(plan_voice(&VoiceCommand::SetReplyLength(1), &snap), VoiceRoute::SetReplyLength(1));
        assert_eq!(plan_voice(&VoiceCommand::OpenDevicePicker, &snap), VoiceRoute::OpenDevicePicker);
        assert_eq!(plan_voice(&VoiceCommand::ShowShortcuts, &snap), VoiceRoute::ShowShortcuts);
        assert_eq!(plan_voice(&VoiceCommand::OpenCommandPalette, &snap), VoiceRoute::OpenCommandPalette);
        assert_eq!(plan_voice(&VoiceCommand::CloseDialog, &snap), VoiceRoute::CloseDialog);
        assert_eq!(plan_voice(&VoiceCommand::ShowDailyChallenge, &snap), VoiceRoute::ShowDailyChallenge);
        assert_eq!(plan_voice(&VoiceCommand::OpenLastSession, &snap), VoiceRoute::OpenLastSession);
        assert_eq!(plan_voice(&VoiceCommand::FilterHistory(HistoryFilterVoice::Profiles), &snap), VoiceRoute::FilterHistory(crate::read_views::SessionFilter::Profile));
        assert_eq!(plan_voice(&VoiceCommand::FilterHistory(HistoryFilterVoice::Curves), &snap), VoiceRoute::FilterHistory(crate::read_views::SessionFilter::Curve));
        for ui in [pref, VoiceCommand::SetTheme("nord".into()), VoiceCommand::OpenDevicePicker, VoiceCommand::OpenLastSession] {
            assert!(!review_is_physical(&ui));
        }
        for light in [VoiceCommand::AutoSessionGlow(true), VoiceCommand::RunLedShow(None), VoiceCommand::StopLedShow, VoiceCommand::SetPalette("ocean".into())] {
            assert!(is_absolute_voice_lighting(&light));
            assert!(review_is_physical(&light));
        }
        assert!(review_is_physical(&VoiceCommand::BrightnessUp));
        assert!(!is_absolute_voice_lighting(&VoiceCommand::BrightnessUp));
    }

    #[test]
    fn new_microphone_waits_for_stop_confirmation_and_rejects_stale_events() {
        let mut c = owner();
        let e = c.request_voice(Some(cfg())).unwrap();
        let g = ticket(&e[0]);
        c.complete_voice_start(g, Ok(status(VoiceState::Listening)))
            .unwrap();
        let e = c
            .request_voice(Some(VoiceConfig {
                input_id: Some("fixture mic".into()),
                online_dictation: false,
                provider: VoiceProvider::Windows,
            }))
            .unwrap();
        assert!(matches!(e[0], Effect::StopVoice { .. }));
        assert!(!c.observe_voice(g, status(VoiceState::Listening)));
        let e = c
            .complete_voice_stop(ticket(&e[0]), StopEvidence::VerifiedReleased)
            .unwrap()
            .effects;
        assert!(matches!(e[0], Effect::StartVoice { .. }));
    }
    #[test]
    fn reconfigure_while_muted_waits_for_explicit_unmute() {
        let mut c = owner();
        let e = c.request_voice(Some(cfg())).unwrap();
        let g = ticket(&e[0]);
        c.complete_voice_start(g, Ok(status(VoiceState::Listening)))
            .unwrap();
        let e = c.request_mute(true).unwrap();
        c.complete_mute(ticket(&e), Ok(status(VoiceState::Muted)))
            .unwrap();
        let new = VoiceConfig {
            input_id: Some("different mic".into()),
            online_dictation: false,
            provider: VoiceProvider::Windows,
        };
        let e = c.request_voice(Some(new.clone())).unwrap();
        assert!(matches!(e[0], Effect::StopVoice { .. }));
        let tr = c
            .complete_voice_stop(ticket(&e[0]), StopEvidence::VerifiedReleased)
            .unwrap();
        assert!(tr.effects.is_empty());
        assert!(c.voice_muted_requested());
        assert!(c.verified_quiescent());
        let e = c.request_mute(false).unwrap();
        assert!(matches!(e,Effect::StartVoice{config,..} if config==new));
    }
    #[test]
    fn explicit_inputs_and_late_receipt_ignored_on_shutdown() {
        let mut c = owner();
        let e = c.request_inputs().unwrap();
        assert_eq!(c.request_inputs(), Err(Denied::Busy));
        c.shutdown().unwrap();
        assert_eq!(
            c.complete_inputs(ticket(&e), Ok(Vec::new())),
            InputReceipt::Ignored
        );
        assert!(c.verified_quiescent());
    }
}
