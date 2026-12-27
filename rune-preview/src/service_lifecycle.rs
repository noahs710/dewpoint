//! Pure Rune service lifecycle coordinator. No listener, microphone, Store, runtime
//! or Engine is created here. The future explicitly owned host executes Effects.
//! API and voice stop acknowledgments must distinguish returned/timeout from verified
//! resource release; the legacy stop methods cannot currently prove this distinction.
use dewpoint_core::{engine::Op, snapshot::Snapshot};
use dewpoint_voice::{HudPosition, VoiceCommand, VoiceEvent, VoiceState, VoiceStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket(u64);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceConfig {
    pub input_id: Option<String>,
    pub online_dictation: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ServiceAdmission {
    /// Separate explicit user approval of the existing loopback control API.
    pub loopback_control_api: bool,
    /// Separate explicit user approval to open the selected shared microphone.
    pub microphone: bool,
    /// Separate opt-in to online speech recognition; not inherited from settings.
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
        port: u16,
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
    Running(u16),
    Stopped(u16),
}
impl ApiPublication {
    pub fn op(self) -> Op {
        match self {
            Self::Running(port) => Op::SetApiStatus {
                running: true,
                port,
            },
            Self::Stopped(port) => Op::SetApiStatus {
                running: false,
                port,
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
    api: Lane<u16>,
    voice: Lane<VoiceConfig>,
    voice_status: Option<VoiceStatus>,
    voice_muted_requested: bool,
    pending_mute: Option<(Ticket, Ticket, bool)>,
    pending_inputs: Option<Ticket>,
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
    pub fn phase_api(&self) -> &Phase<u16> {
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
    pub fn request_api(&mut self, port: Option<u16>) -> Result<Vec<Effect>, Denied> {
        if let Some(p) = port {
            self.admit(|a| a.loopback_control_api)?;
            if p < 1024 {
                return Err(Denied::InvalidPort);
            }
        }
        if matches!(self.api.phase, Phase::Unconfirmed { .. }) {
            return Err(Denied::Unavailable);
        }
        self.api.desired = port;
        self.drive_api()
    }
    pub fn request_voice(&mut self, config: Option<VoiceConfig>) -> Result<Vec<Effect>, Denied> {
        if let Some(c) = &config {
            self.admit(|a| a.microphone && (!c.online_dictation || a.online_dictation))?;
            if c.input_id.as_ref().is_some_and(|s| {
                s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control)
            }) {
                return Err(Denied::InvalidInput);
            }
        }
        if matches!(self.voice.phase, Phase::Unconfirmed { .. }) {
            return Err(Denied::Unavailable);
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
                if let Some(port) = self.api.desired {
                    let ticket = self.ticket()?;
                    self.api.phase = Phase::Starting {
                        ticket,
                        config: port,
                    };
                    Ok(vec![Effect::StartApi { ticket, port }])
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
        result: Result<u16, StartFailure>,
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
            Ok(port) if port == config => {
                self.api.phase = Phase::Running {
                    generation: ticket,
                    config,
                };
                state.api_publication = Some(ApiPublication::Running(port));
            }
            Ok(_) => {
                self.api.desired = None;
                self.api.phase = Phase::Unconfirmed {
                    message: "Host returned a different API port; verify listener closure.".into(),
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
            ..
        } = self.voice.phase
        else {
            return VoiceRoute::Ignored;
        };
        if expected != generation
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
        plan_voice(&event.command, snap)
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
}
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceRoute {
    Ignored,
    UnknownPage,
    OpenPage(LocalPage),
    OpenHud,
    CloseHud,
    MoveHud(HudPosition),
    NudgeHud { dx: i32, dy: i32 },
    ResetHudPosition,
    /// Start the active profile now with only the session length overridden (15-120 s).
    StartDabTimed { duration_s: u32 },
    ShowScores,
    VoiceAlreadyMuteRequested,
    ExplicitUnmuteRequired,
    /// Conservatively preserve original recognized hardware/persistent-control
    /// intent. No automatic dispatch; future owner must independently approve
    /// device operations and route through the real core with current validation.
    OwnerReview(VoiceCommand),
}
fn plan_voice(cmd: &VoiceCommand, _snap: &Snapshot) -> VoiceRoute {
    use LocalPage as P;
    use VoiceCommand as V;
    match cmd {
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
        V::StartDabTimed { duration_s } => VoiceRoute::StartDabTimed { duration_s: *duration_s },
        V::ShowScores => VoiceRoute::ShowScores,
        V::Mute => VoiceRoute::VoiceAlreadyMuteRequested,
        V::Unmute => VoiceRoute::ExplicitUnmuteRequired,
        // Exhaustive: future host can keep the full command without guessing a
        // payload or performing a physical action in the UI-only adapter.
        V::StartSession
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
        ServiceLifecycle::for_explicitly_owned_host(ServiceAdmission {
            loopback_control_api: true,
            microphone: true,
            online_dictation: false,
        })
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
        }
    }
    fn event(cmd: VoiceCommand) -> VoiceEvent {
        VoiceEvent {
            command: cmd,
            phrase: "fixture".into(),
        }
    }
    #[test]
    fn inert_default_and_separate_admission() {
        let mut c = ServiceLifecycle::detached();
        assert!(c.verified_quiescent());
        assert_eq!(c.request_api(Some(8137)), Err(Denied::NotAdmitted));
        assert_eq!(c.request_voice(Some(cfg())), Err(Denied::NotAdmitted));
        assert_eq!(c.request_inputs(), Err(Denied::NotAdmitted));
        let mut c = owner();
        assert_eq!(c.request_api(Some(80)), Err(Denied::InvalidPort));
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
        let e = c.request_api(Some(8137)).unwrap();
        let t = ticket(&e[0]);
        assert!(
            !c.complete_api_start(Ticket(t.0 + 1), Ok(8137))
                .unwrap()
                .matched
        );
        assert_eq!(
            c.complete_api_start(t, Ok(8137)).unwrap().api_publication,
            Some(ApiPublication::Running(8137))
        );
        let stop = c.request_api(Some(8138)).unwrap();
        assert!(matches!(stop[0], Effect::StopApi { .. }));
        let tr = c
            .complete_api_stop(ticket(&stop[0]), StopEvidence::VerifiedReleased)
            .unwrap();
        assert_eq!(tr.api_publication, Some(ApiPublication::Stopped(8137)));
        assert!(matches!(tr.effects[0], Effect::StartApi { port: 8138, .. }));
    }
    #[test]
    fn timeout_stop_blocks_restart_no_false_off_status() {
        let mut c = owner();
        let e = c.request_api(Some(8137)).unwrap();
        c.complete_api_start(ticket(&e[0]), Ok(8137)).unwrap();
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
        assert_eq!(c.request_api(Some(8138)), Err(Denied::Unavailable));
        assert!(c.confirm_unknown_closed(ServiceKind::Api));
        assert!(c.verified_quiescent());
    }
    #[test]
    fn failure_absent_no_retry_and_wrong_port_unconfirmed() {
        let mut c = owner();
        let e = c.request_api(Some(8137)).unwrap();
        let t = c
            .complete_api_start(
                ticket(&e[0]),
                Err(StartFailure::Absent("bind conflict".into())),
            )
            .unwrap();
        assert!(t.effects.is_empty());
        assert!(c.verified_quiescent());
        let e = c.request_api(Some(8137)).unwrap();
        let t = c.complete_api_start(ticket(&e[0]), Ok(8138)).unwrap();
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
