//! Toolkit-independent Rune adapter for the existing Dewpoint engine.
//! Preview is the default and never creates a runtime, Store or BLE session.
//! Live attachment borrows an already-owned Engine; no startup scan is issued.
//! Only explicit UI action handlers should call dispatch. Rendering, polling and
//! navigation must never dispatch operations. All actual validation stays in core.
use dewpoint_core::{
    display_temp::DisplayTemperatureState,
    engine::{
        CurveRunScope, Engine, HistoryClearEvidence, HistoryScope, Op, PhysicalControlScope,
        PhysicalDeviceScope, friendly_error,
    },
    snapshot::Snapshot,
};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    sync::{Arc, Mutex, mpsc},
    time::Instant,
};
use tokio::{
    runtime::Handle,
    sync::{Notify, oneshot},
};

const NORMAL_PENDING_LIMIT: usize = 32;

fn remembered_startup_admitted(mode: BridgeMode, pending: usize, snapshot: &Snapshot, expected_id: &str) -> bool {
    mode == BridgeMode::Attached && pending == 0
        && !expected_id.trim().is_empty()
        && snapshot.settings.startup_device.as_ref().map(|d| d.id.as_str()) == Some(expected_id)
        && snapshot.connection.status == dewpoint_core::snapshot::ConnStatus::Disconnected
        && snapshot.device.is_none() && snapshot.carta.is_none() && !snapshot.scan.scanning
}

/// Unique within one bridge instance. Exhaustion fails instead of wrapping.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ActionId(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BridgeMode {
    Preview,
    Attached,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActionOutcome {
    /// Dry-run receipt only: no snapshot mutation, hardware, file or simulated
    /// session action actually occurred.
    PreviewRecorded,
    /// Engine::call returned Ok. The core published its accepted snapshot before
    /// replying; this does not imply a long-running operation is finished.
    EngineAccepted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionResult {
    pub id: ActionId,
    pub outcome: Result<ActionOutcome, String>,
}

/// Volatile, in-memory receipt evidence. The snapshot is read immediately
/// after this bridge receives the successful Engine::call acknowledgment and
/// before its next ordinary action; a concurrent reserved Stop may already be submitted. The engine publishes its accepted
/// snapshot before replying, but another independent client or core telemetry
/// update may publish a newer snapshot before this read. This is therefore an
/// observed post-ack snapshot, not an atomic transaction/version receipt.
/// Preview and all failed/unknown outcomes deliberately have no snapshot.
#[derive(Clone, Debug)]
pub struct ActionEvidence {
    pub result: ActionResult,
    pub snapshot_after_ack: Option<Arc<Snapshot>>,
    /// Display-only baseline captured by the worker for this exact session receipt.
    pub(crate) session_observation: Option<SessionObservation>,
    /// Presentation-only identity of the exact completed device request.
    pub(crate) device_action: Option<(PendingDevice, Option<u64>)>,
    /// Exact host enqueue-to-successful-call-return timing; this is not device actuation proof.
    pub(crate) command_ack: Option<CommandAckTiming>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SessionObservation {
    pub command: PendingDevice,
    pub epoch: Option<u64>,
    pub sequence: u64,
}

impl SessionObservation {
    fn after_ack(command: PendingDevice, before_epoch: Option<u64>, snapshot: &Snapshot,
        display: DisplayTemperatureState) -> Self {
        let epoch = before_epoch.filter(|epoch| {
            Some(*epoch) == snapshot.live.temp_display_epoch
                && Some(*epoch) == display.epoch()
                && snapshot.connection.status == dewpoint_core::snapshot::ConnStatus::Connected
                && snapshot.carta.is_none()
        });
        Self { command, epoch, sequence: snapshot.live.temp_display_sequence.unwrap_or(0)
            .max(display.sequence().unwrap_or(0)) }
    }
}

impl ActionEvidence {
    fn without_snapshot(result: ActionResult) -> Self {
        Self {
            result,
            snapshot_after_ack: None,
            session_observation: None,
            device_action: None,
            command_ack: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchError {
    AutomaticStartupForbidden,
    PhysicalScopeRequiresOwnedLive,
    Busy,
    DuplicateControl,
    StopPending,
    Closed,
    SequenceExhausted,
}

impl fmt::Display for DispatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::AutomaticStartupForbidden => {
                "Startup auto-scan is disabled in the Rune bridge; use an explicit Scan instead."
            }
            Self::PhysicalScopeRequiresOwnedLive => {
                "Physical scoped operation requires an explicitly owned live engine."
            }
            Self::Busy => "Too many pending actions; wait for the current operations.",
            Self::DuplicateControl => "This control action is already pending.",
            Self::StopPending => "Wait for the pending Stop before requesting another session control.",
            Self::Closed => "The engine action bridge is closed.",
            Self::SequenceExhausted => "The bridge action sequence is exhausted.",
        };
        f.write_str(msg)
    }
}
impl std::error::Error for DispatchError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PendingKind {
    Normal,
    Device(PendingDevice),
    Stop,
    Disconnect,
}

/// Display-only description retained from an admitted operation, never
/// permission to run it or evidence that any device state changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PendingDevice {
    SelectSlot(u8), SaveSlot(u8), Start, StartTimed, Stop, Boost,
    Temp(bool), Time(bool), ApplyTarget, MoodStart, MoodStop,
    MoodColor, MoodParams, Brightness, Stealth, ShowStart, ShowStop,
}
impl PendingDevice {
    fn from_op(op: &Op) -> Option<Self> {
        Some(match op {
            Op::SelectSlot { slot } => Self::SelectSlot(*slot),
            Op::SaveProfile { profile } | Op::SaveProfileIfCurrent { profile, .. } => Self::SaveSlot(profile.slot),
            Op::Start { .. } => Self::Start,
            Op::StartTimed { .. } => Self::StartTimed,
            Op::Stop | Op::StopCurve => Self::Stop,
            Op::Boost => Self::Boost,
            Op::AddTemp { delta_f } => Self::Temp(*delta_f > 0.0),
            Op::AddTime { delta_s } => Self::Time(*delta_s > 0.0),
            Op::QuickTemp { .. } => Self::ApplyTarget,
            Op::LanternStart { .. } | Op::LanternStartWith { .. } => Self::MoodStart,
            Op::LanternStop => Self::MoodStop,
            Op::LanternSelect { .. } => Self::MoodColor,
            Op::SetLedParams { .. } => Self::MoodParams,
            Op::SetBrightness { .. } => Self::Brightness,
            Op::SetStealth { .. } => Self::Stealth,
            Op::RunLedShow { .. } => Self::ShowStart,
            Op::StopLedShow => Self::ShowStop,
            _ => return None,
        })
    }
    pub(crate) fn caption(self) -> String {
        match self {
            Self::SelectSlot(slot) => return format!("Selecting flash slot {}", slot + 1),
            Self::SaveSlot(slot) => return format!("Saving flash slot {}", slot + 1),
            Self::Start => "Starting session", Self::StartTimed => "Starting session with custom length", Self::Stop => "Stopping session",
            Self::Boost => "Applying boost",
            Self::Temp(true) => "Increasing session temperature",
            Self::Temp(false) => "Decreasing session temperature",
            Self::Time(true) => "Increasing session time",
            Self::Time(false) => "Decreasing session time",
            Self::ApplyTarget => "Applying target setpoint",
            Self::MoodStart => "Starting mood light", Self::MoodStop => "Stopping mood light",
            Self::MoodColor => "Applying mood color", Self::MoodParams => "Applying mood tuning",
            Self::Brightness => "Applying brightness", Self::Stealth => "Applying stealth",
            Self::ShowStart => "Starting light show", Self::ShowStop => "Stopping light show",
        }.into()
    }
}

impl PendingKind {
    fn for_op(op: &Op) -> Self {
        match op {
            Op::Stop | Op::StopCurve => Self::Stop,
            Op::Disconnect | Op::DisconnectCarta { .. } => Self::Disconnect,
            _ => PendingDevice::from_op(op).map(Self::Device).unwrap_or(Self::Normal),
        }
    }
}

enum Scope {
    Device(PhysicalDeviceScope),
    Control(PhysicalControlScope),
    History(HistoryScope),
    Curve(CurveRunScope),
}

/// Accepted, bounded presentation-only timing; no transport ID, serial, name,
/// payload or acknowledgment error is written to this record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommandAckTiming {
    pub(crate) epoch: u64,
    pub(crate) action: PendingDevice,
    pub(crate) elapsed_ms: u64,
}

const MAX_ACK_MS: u64 = 300_000;

/// In-flight-only identity used to discard timings that cross links. It is
/// never stored in the timing history or exposed to the diagnostic view.
struct PendingAckTiming {
    connection: PhysicalDeviceScope,
    epoch: u64,
    action: PendingDevice,
    enqueued: Instant,
}

impl PendingAckTiming {
    fn for_request(
        op: &Op,
        scope: Option<&Scope>,
        snapshot: &Snapshot,
        enqueued: Instant,
    ) -> Option<Self> {
        let action = PendingDevice::from_op(op)?;
        let connection = PhysicalDeviceScope::from_snapshot(snapshot)?;
        match scope {
            Some(Scope::Device(bound)) if bound == &connection => {}
            // A successful control-scoped call proves the inner device scope;
            // the observed connection is independently compared before/after.
            Some(Scope::Control(_)) => {}
            _ => return None,
        }
        let epoch = snapshot.live.temp_display_epoch?;
        Some(Self { connection, epoch, action, enqueued })
    }

    fn matches(&self, snapshot: &Snapshot, epoch: Option<u64>) -> bool {
        epoch == Some(self.epoch) && self.connection.matches_snapshot(snapshot)
    }

    fn accepted(self, at: Instant, snapshot: &Snapshot, epoch: Option<u64>) -> Option<CommandAckTiming> {
        if !self.matches(snapshot, epoch) {
            return None;
        }
        let elapsed_ms = u64::try_from(at.checked_duration_since(self.enqueued)?.as_millis()).ok()?;
        (elapsed_ms <= MAX_ACK_MS).then_some(CommandAckTiming {
            epoch: self.epoch, action: self.action, elapsed_ms,
        })
    }
}

/// A Stop supersedes earlier not-yet-submitted heat-intent requests on the
/// same observed link. Profile edits, navigation, teardown and other ordinary
/// work retain their FIFO order. Never reissue a cancelled request.
fn interrupted_by_stop(op: &Op) -> bool {
    matches!(op, Op::Start { .. } | Op::StartTimed { .. } | Op::RunCurve { .. }
        | Op::Boost | Op::AddTemp { .. } | Op::AddTime { .. })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RequestOwner {
    Physical(PhysicalDeviceScope),
    Demo {
        epoch: u64,
        transport: Option<String>,
        serial: String,
        family: dewpoint_core::fields::Family,
    },
}

impl RequestOwner {
    fn from_snapshot(snapshot: &Snapshot) -> Option<Self> {
        if let Some(device) = PhysicalDeviceScope::from_snapshot(snapshot) {
            return Some(Self::Physical(device));
        }
        if snapshot.connection.status != dewpoint_core::snapshot::ConnStatus::Connected
            || snapshot.carta.is_some() {
            return None;
        }
        let device = snapshot.device.as_ref().filter(|device| device.is_demo)?;
        Some(Self::Demo {
            epoch: snapshot.live.temp_display_epoch.filter(|e| *e != 0)?,
            transport: snapshot.connection.device_id.clone(),
            serial: device.serial.clone(),
            family: device.family,
        })
    }

    fn capture(scope: Option<&Scope>, snapshot: &Snapshot) -> Option<Self> {
        match scope {
            Some(Scope::Device(device)) => Some(Self::Physical(device.clone())),
            Some(Scope::Control(control)) => Some(Self::Physical(control.device_scope().clone())),
            Some(Scope::Curve(curve)) => Some(Self::Physical(curve.device_scope().clone())),
            Some(Scope::History(_)) => None,
            None => Self::from_snapshot(snapshot),
        }
    }

    fn matches_snapshot(&self, snapshot: &Snapshot) -> bool {
        Self::from_snapshot(snapshot).as_ref() == Some(self)
    }
}

struct Request {
    id: ActionId,
    op: Op,
    scope: Option<Scope>,
    timing: Option<PendingAckTiming>,
    owner: Option<RequestOwner>,
}

impl Request {
    fn requires_owner(&self) -> bool {
        matches!(self.op, Op::Stop | Op::StopCurve) || interrupted_by_stop(&self.op)
    }
}

#[derive(Default)]
struct MailboxState {
    normal: VecDeque<Request>,
    urgent_stop: Option<Request>,
    closed: bool,
}

/// A single consumer, bounded mailbox with one dedicated Stop slot. Pop and
/// Stop admission/cancellation share the same short synchronous lock: once
/// Stop is admitted, a queued same-owner heat operation cannot be popped and
/// submitted afterwards. An operation already popped remains in flight.
#[derive(Default)]
struct RequestMailbox {
    state: Mutex<MailboxState>,
    wake: Notify,
    urgent_wake: Notify,
}

impl RequestMailbox {
    fn submit(&self, request: Request) -> Result<Vec<ActionId>, DispatchError> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.closed {
            return Err(DispatchError::Closed);
        }
        let urgent = matches!(request.op, Op::Stop | Op::StopCurve);
        let cancelled = if urgent {
            if state.urgent_stop.is_some() {
                return Err(DispatchError::DuplicateControl);
            }
            let mut cancelled = Vec::new();
            state.normal.retain(|queued| {
                let superseded = interrupted_by_stop(&queued.op)
                    && request.owner.is_some() && queued.owner == request.owner;
                if superseded {
                    cancelled.push(queued.id);
                }
                !superseded
            });
            state.urgent_stop = Some(request);
            cancelled
        } else {
            // Keep one extra normal FIFO slot for explicit Disconnect. The
            // bridge's pending-count gate includes the in-flight request.
            if state.normal.len() >= NORMAL_PENDING_LIMIT + 1 {
                return Err(DispatchError::Busy);
            }
            state.normal.push_back(request);
            Vec::new()
        };
        drop(state);
        self.wake.notify_one();
        if urgent { self.urgent_wake.notify_one(); }
        Ok(cancelled)
    }

    async fn next(&self) -> Option<Request> {
        loop {
            let notified = self.wake.notified();
            {
                let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                if state.closed {
                    return None;
                }
                if let Some(request) = state.urgent_stop.take().or_else(|| state.normal.pop_front()) {
                    return Some(request);
                }
            }
            notified.await;
        }
    }

    async fn next_urgent(&self) -> Option<Request> {
        loop {
            let notified = self.urgent_wake.notified();
            {
                let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                if state.closed { return None; }
                if let Some(request) = state.urgent_stop.take() { return Some(request); }
            }
            notified.await;
        }
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.closed = true;
        state.normal.clear();
        state.urgent_stop = None;
        drop(state);
        self.wake.notify_one();
        self.urgent_wake.notify_one();
    }
}

/// Also closes the shared mailbox if the worker unwinds or its runtime dies.
struct MailboxWorker(Arc<RequestMailbox>);
impl Drop for MailboxWorker {
    fn drop(&mut self) {
        self.0.close();
    }
}

struct Attached {
    engine: Engine,
    requests: Arc<RequestMailbox>,
    completions: mpsc::Receiver<ActionEvidence>,
    cancelled: VecDeque<ActionEvidence>,
    stop: Option<oneshot::Sender<()>>,
    completion_wake: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
}

enum Backend {
    Preview {
        snapshot: Arc<Snapshot>,
        completions: VecDeque<ActionEvidence>,
    },
    Attached(Attached),
}

/// A UI-thread-owned adapter; methods do not wait on Bluetooth or engine I/O.
///
/// An attached engine and runtime remain owned by the caller. The owner must
/// request Disconnect and await its acknowledgment before dropping the engine
/// or runtime. Dropping just this bridge cancels queued-but-unsubmitted actions;
/// an in-flight Engine::call cannot be retracted and no automatic operation is
/// introduced on detach. The caller may attach a replacement bridge to the
/// same engine only after accounting for an already in-flight call.
pub struct CoreBridge {
    backend: Backend,
    next_id: u64,
    pending: BTreeMap<ActionId, PendingKind>,
    closed: bool,
}

impl fmt::Debug for CoreBridge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoreBridge")
            .field("mode", &self.mode())
            .field("pending", &self.pending.len())
            .field("closed", &self.closed)
            .finish_non_exhaustive()
    }
}

impl Default for CoreBridge {
    fn default() -> Self {
        Self::preview()
    }
}

async fn execute_request(worker_engine: &Engine, request: Request) -> ActionEvidence {
    // The normal mailbox is ordered and Stop has a reserved route.
    // The core serializes wire operations; Stop may enqueue through its
    // dedicated lane while an ordinary bridge call awaits acknowledgment.
    // An already-popped call cannot be retracted here. Recheck the exact captured owner before
    // handing any heat/Stop intent to the core's own admission.
    // Capture the serialized call's own connection epoch, not a UI snapshot
    // which can lag the display stream or a later queued command.
    let device_action = PendingDevice::from_op(&request.op);
    let session_command = device_action.filter(|command|
        matches!(command, PendingDevice::Start | PendingDevice::StartTimed | PendingDevice::Stop));
    let before_epoch = device_action.and_then(|_| worker_engine.display_temperature_state().epoch());
    let needs_owner = request.requires_owner();
    let timing = request.timing.filter(|pending| pending.matches(
        &worker_engine.snapshot(), before_epoch));
    let accepted = if needs_owner
        && !request.owner.as_ref().is_some_and(|owner| owner.matches_snapshot(&worker_engine.snapshot()))
    {
        Err(dewpoint_core::error::CoreError::Invalid(
            "Session control cancelled because the captured device changed or is unavailable. Nothing was submitted.".into()))
    } else {
        match request.scope {
            Some(Scope::Device(scope)) => worker_engine.call_scoped(scope, request.op).await,
            Some(Scope::Control(scope)) => worker_engine.call_control_scoped(scope, request.op).await,
            Some(Scope::History(scope)) => worker_engine.call_history_scoped(scope, request.op).await,
            Some(Scope::Curve(scope)) => worker_engine.call_curve_scoped(scope, request.op).await,
            None => worker_engine.call(request.op).await,
        }
    };
    // Capture the return instant before snapshot/UI work; queue time is
    // intentionally included, observation/rendering after ack is not.
    let acknowledged_at = Instant::now();
    let (outcome, snapshot_after_ack) = match accepted {
        Ok(()) => (
            Ok(ActionOutcome::EngineAccepted),
            Some(worker_engine.snapshot()),
        ),
        Err(e) => (Err(friendly_error(&e)), None),
    };
    // A sample already present at acknowledgment may predate the command
    // (a poll can run before Engine::call is handled). Require a newer pair.
    let session_observation = session_command.zip(snapshot_after_ack.as_deref())
        .map(|(command, snapshot)| SessionObservation::after_ack(command, before_epoch,
            snapshot, worker_engine.display_temperature_state()));
    let command_ack = timing.zip(snapshot_after_ack.as_deref())
        .and_then(|(pending, snapshot)| pending.accepted(
            acknowledged_at, snapshot, worker_engine.display_temperature_state().epoch()));
    ActionEvidence {
        result: ActionResult { id: request.id, outcome },
        snapshot_after_ack,
        session_observation,
        device_action: device_action.map(|action| (action, before_epoch)),
        command_ack,
    }
}

impl CoreBridge {
    /// Inert preview. Uses only synthetic/default data, never the user's store.
    pub fn preview() -> Self {
        Self::preview_with_snapshot(Snapshot::default())
    }

    /// Caller's explicitly provided fixture, not a real connection or safety state.
    pub fn preview_with_snapshot(snapshot: Snapshot) -> Self {
        Self {
            backend: Backend::Preview {
                snapshot: Arc::new(snapshot),
                completions: VecDeque::new(),
            },
            next_id: 1,
            pending: BTreeMap::new(),
            closed: false,
        }
    }

    /// Attach to an engine already created by the application owner. Merely
    /// attaching does not execute any operation or inspect private StoreData.
    pub fn attach(engine: Engine, runtime: &Handle) -> Self {
        let requests = Arc::new(RequestMailbox::default());
        let mailbox = MailboxWorker(requests.clone());
        let (completed, completions) = mpsc::channel::<ActionEvidence>();
        let (stop_tx, mut stop_rx) = oneshot::channel();
        let worker_engine = engine.clone();
        let completion_wake: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>> =
            Arc::new(Mutex::new(None));
        let worker_wake = completion_wake.clone();
        runtime.spawn(async move {
            let emit = |result| {
                if completed.send(result).is_err() { return false; }
                // Rejection doesn't necessarily publish a new snapshot.
                let callback = worker_wake.lock().unwrap_or_else(|p| p.into_inner()).clone();
                if let Some(callback) = callback { callback(); }
                true
            };
            'worker: loop {
                // Check stop before taking a queued request so close does not
                // accidentally drain queued actions after UI teardown.
                let request = tokio::select! {
                    biased;
                    _ = &mut stop_rx => break,
                    request = mailbox.0.next() => match request {
                        Some(request) => request,
                        None => break,
                    },
                };
                let urgent = matches!(request.op, Op::Stop | Op::StopCurve);
                let ordinary = execute_request(&worker_engine, request);
                // An urgent request selected while the ordinary call waits
                // goes straight to the core's reserved lane, rather than
                // waiting behind external HTTP/WS queue traffic. Poll the
                // already-popped normal future first: if it enqueues a heat
                // control, the subsequent Stop can supersede it in core.
                if urgent {
                    if !emit(ordinary.await) { break; }
                    continue;
                }
                tokio::pin!(ordinary);
                loop {
                    tokio::select! {
                        biased;
                        result = &mut ordinary => {
                            if !emit(result) { break 'worker; }
                            break;
                        }
                        _ = &mut stop_rx => {
                            let _ = emit(ordinary.await);
                            break 'worker;
                        }
                        next = mailbox.0.next_urgent() => {
                            let Some(request) = next else {
                                let _ = emit(ordinary.await);
                                break 'worker;
                            };
                            let stop = execute_request(&worker_engine, request);
                            tokio::pin!(stop);
                            tokio::select! {
                                biased;
                                // If both acknowledgments are ready, preserve
                                // actor order so an old Start cannot supersede
                                // the newer Stop's observation in presentation.
                                result = &mut ordinary => {
                                    if !emit(result) { break 'worker; }
                                    if !emit(stop.await) { break 'worker; }
                                    break;
                                }
                                result = &mut stop => {
                                    if !emit(result) {
                                        let _ = ordinary.await;
                                        break 'worker;
                                    }
                                    // The ordinary receipt may still be behind
                                    // other core work. Stay available for a
                                    // subsequent explicit Stop while it waits.
                                }
                            }
                        }
                    }
                }
            }
        });
        Self {
            backend: Backend::Attached(Attached {
                engine,
                requests,
                completions,
                cancelled: VecDeque::new(),
                stop: Some(stop_tx),
                completion_wake,
            }),
            next_id: 1,
            pending: BTreeMap::new(),
            closed: false,
        }
    }

    /// Read-only subscriptions for owner-scoped UI wake registration. Never expose Engine itself.
    pub(crate) fn watch_subscriptions(
        &self,
    ) -> Option<(
        tokio::sync::watch::Receiver<Arc<Snapshot>>,
        tokio::sync::watch::Receiver<DisplayTemperatureState>,
    )> {
        match &self.backend {
            Backend::Preview { .. } => None,
            Backend::Attached(a) => Some((
                a.engine.subscribe(),
                a.engine.subscribe_display_temperature(),
            )),
        }
    }
    pub(crate) fn set_completion_wake(&mut self, callback: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Backend::Attached(a) = &self.backend {
            *a.completion_wake.lock().unwrap_or_else(|p| p.into_inner()) = callback;
        }
    }
    pub fn mode(&self) -> BridgeMode {
        match self.backend {
            Backend::Preview { .. } => BridgeMode::Preview,
            Backend::Attached(_) => BridgeMode::Attached,
        }
    }

    /// Authoritative current snapshot. Do not copy it into an optimistic UI
    /// model or treat a dry-run fixture as connected hardware.
    pub(crate) fn owned_store_copy(&self) -> Option<dewpoint_core::store::StoreData> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => Some(a.engine.store_data()),
            _ => None,
        }
    }
    pub(crate) fn update_store_recovery_clear(&self) -> Option<bool> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => Some(a.engine.update_store_recovery_clear()),
            _ => None,
        }
    }
    pub(crate) fn update_store_durable(&self) -> Option<bool> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => Some(a.engine.update_store_durable()),
            _ => None,
        }
    }
    pub(crate) fn session_index(&self) -> Vec<dewpoint_core::session::SessionIndex> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => a.engine.session_index(),
            _ => Vec::new(),
        }
    }
    pub(crate) fn owned_session_detail(
        &self,
        id: &str,
    ) -> Option<dewpoint_core::session::SessionRecord> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => a.engine.session_detail(id),
            _ => None,
        }
    }
    pub fn snapshot(&self) -> Arc<Snapshot> {
        match &self.backend {
            Backend::Preview { snapshot, .. } => Arc::clone(snapshot),
            Backend::Attached(attached) => attached.engine.snapshot(),
        }
    }

    /// Display-only accepted temperature stream from core. A real UI should call
    /// DisplayTemperatureState::visible with the actual Snapshot epoch, sequence,
    /// connected status and monotonic time. No derived heater/target state here.
    pub fn temperature_display(&self) -> DisplayTemperatureState {
        match &self.backend {
            Backend::Preview { .. } => DisplayTemperatureState::default(),
            Backend::Attached(attached) => attached.engine.display_temperature_state(),
        }
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    /// Monotonic admitted-action sequence, used only to invalidate a pending
    /// voice confirmation if any intervening UI operation was queued.
    pub(crate) fn action_revision(&self)->u64 { self.next_id }
    pub(crate) fn pending_device(&self) -> Option<(ActionId, PendingDevice)> {
        // A pending Stop stays visible even while an earlier in-flight action
        // finishes. Priority admission is not proof of physical completion.
        if let Some((&id, _)) = self.pending.iter().find(|(_, k)| **k == PendingKind::Stop) {
            return Some((id, PendingDevice::Stop));
        }
        self.pending.iter().find_map(|(&id, kind)| match kind {
            PendingKind::Device(action) => Some((id, *action)),
            _ => None,
        })
    }
    #[cfg(test)]
    pub fn is_pending(&self, id: ActionId) -> bool {
        self.pending.contains_key(&id)
    }
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Explicit user action only. Preserves normal FIFO order, with Stop
    /// prioritised over queued controls, and correlates actual core
    /// acknowledgment/errors. Existing engine owns validation and side
    /// effects, including read-only Carta rejection. Dry run records but never
    /// pretends to have applied an operation. StartupScan is intentionally not
    /// dispatchable: it can automatically connect a remembered device.
    pub fn dispatch(&mut self, op: Op) -> Result<ActionId, DispatchError> {
        self.dispatch_inner(op, None)
    }
    pub fn dispatch_scoped(
        &mut self,
        scope: PhysicalDeviceScope,
        op: Op,
    ) -> Result<ActionId, DispatchError> {
        if self.mode() != BridgeMode::Attached {
            return Err(DispatchError::PhysicalScopeRequiresOwnedLive);
        }
        self.dispatch_inner(op, Some(Scope::Device(scope)))
    }
    pub(crate) fn dispatch_control_scoped(
        &mut self,
        scope: PhysicalControlScope,
        op: Op,
    ) -> Result<ActionId, DispatchError> {
        if self.mode() != BridgeMode::Attached {
            return Err(DispatchError::PhysicalScopeRequiresOwnedLive);
        }
        self.dispatch_inner(op, Some(Scope::Control(scope)))
    }
    pub(crate) fn dispatch_curve_scoped(
        &mut self,
        scope: CurveRunScope,
        op: Op,
    ) -> Result<ActionId, DispatchError> {
        if self.mode() != BridgeMode::Attached {
            return Err(DispatchError::PhysicalScopeRequiresOwnedLive);
        }
        self.dispatch_inner(op, Some(Scope::Curve(scope)))
    }
    pub(crate) fn capture_curve_run(
        &self,
        displayed: &Snapshot,
        curve: &dewpoint_core::curve::Curve,
    ) -> Result<CurveRunScope, String> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => a
                .engine
                .curve_run_scope(displayed, curve)
                .map_err(|e| e.to_string()),
            _ => Err("No attached curve owner".into()),
        }
    }
    pub(crate) fn dispatch_history_scoped(
        &mut self,
        scope: HistoryScope,
        op: Op,
    ) -> Result<ActionId, DispatchError> {
        if self.mode() != BridgeMode::Attached {
            return Err(DispatchError::PhysicalScopeRequiresOwnedLive);
        }
        self.dispatch_inner(op, Some(Scope::History(scope)))
    }
    pub(crate) fn history_delete_scope(
        &self,
        displayed: &dewpoint_core::session::SessionRecord,
    ) -> Result<HistoryScope, String> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => a
                .engine
                .history_delete_scope(displayed)
                .map_err(|e| e.to_string()),
            _ => Err("No attached history owner".into()),
        }
    }
    pub(crate) fn history_clear_evidence(&self) -> Result<HistoryClearEvidence, String> {
        match &self.backend {
            Backend::Attached(a) if !self.closed => {
                a.engine.history_clear_evidence().map_err(|e| e.to_string())
            }
            _ => Err("No attached history owner".into()),
        }
    }
    fn dispatch_inner(&mut self, op: Op, scope: Option<Scope>) -> Result<ActionId, DispatchError> {
        if self.closed {
            return Err(DispatchError::Closed);
        }
        if matches!(&op, Op::StartupScan | Op::StartupScanFor { .. }) {
            return Err(DispatchError::AutomaticStartupForbidden);
        }
        if matches!(&op, Op::SaveProfileIfCurrent { .. }) && !matches!(&scope, Some(Scope::Device(_))) {
            return Err(DispatchError::PhysicalScopeRequiresOwnedLive);
        }
        self.dispatch_admitted(op, scope)
    }

    /// Called solely by a one-shot explicit, persistent EngineSession owner.
    /// Generic dispatch stays forbidden, including Preview and fixture paths.
    pub(crate) fn dispatch_initial_remembered_scan(&mut self, expected_id: &str) -> Result<ActionId, DispatchError> {
        let snapshot = self.snapshot();
        if !remembered_startup_admitted(self.mode(), self.pending_count(), &snapshot, expected_id) {
            return Err(DispatchError::AutomaticStartupForbidden);
        }
        // The expected ID travels into the serialized core owner, which must
        // recheck it at execution and again after scan completion.
        self.dispatch_admitted(Op::StartupScanFor { expected_id: expected_id.to_owned() }, None)
    }

    fn dispatch_admitted(&mut self, op: Op, scope: Option<Scope>) -> Result<ActionId, DispatchError> {
        if self.closed {
            return Err(DispatchError::Closed);
        }
        let kind = PendingKind::for_op(&op);
        // Keep backpressure bounded. Stop is reserved and chosen before queued
        // normal requests; Disconnect retains one extra FIFO slot so the owner
        // can still close. New heating intents wait for the pending Stop receipt.
        if interrupted_by_stop(&op) && self.pending.values().any(|kind| *kind == PendingKind::Stop) {
            return Err(DispatchError::StopPending);
        }
        if matches!(kind, PendingKind::Normal | PendingKind::Device(_)) {
            if self.pending.len() >= NORMAL_PENDING_LIMIT {
                return Err(DispatchError::Busy);
            }
        } else if self.pending.values().any(|pending| *pending == kind) {
            return Err(DispatchError::DuplicateControl);
        }
        let id = ActionId(self.next_id);
        let next = self
            .next_id
            .checked_add(1)
            .ok_or(DispatchError::SequenceExhausted)?;
        match &mut self.backend {
            Backend::Preview { completions, .. } => {
                completions.push_back(ActionEvidence::without_snapshot(ActionResult {
                    id,
                    outcome: Ok(ActionOutcome::PreviewRecorded),
                }));
            }
            Backend::Attached(attached) => {
                let timing = if matches!(&scope, Some(Scope::Device(_) | Scope::Control(_)))
                    && PendingDevice::from_op(&op).is_some()
                {
                    // The Instant is captured at the enqueue boundary, not
                    // at click, engine start, completion polling or repaint.
                    PendingAckTiming::for_request(&op, scope.as_ref(),
                        &attached.engine.snapshot(), Instant::now())
                } else { None };
                let snapshot = attached.engine.snapshot();
                let owner = if matches!(op, Op::Stop | Op::StopCurve) || interrupted_by_stop(&op) {
                    let captured = RequestOwner::capture(scope.as_ref(), &snapshot)
                        .ok_or(DispatchError::PhysicalScopeRequiresOwnedLive)?;
                    // Physical controls are admitted only by the operation-
                    // specific core scope; never derive a broader scope here.
                    if matches!(captured, RequestOwner::Physical(_)) && scope.is_none() {
                        return Err(DispatchError::PhysicalScopeRequiresOwnedLive);
                    }
                    Some(captured)
                } else {
                    None
                };
                match attached.requests.submit(Request { id, op, scope, timing, owner }) {
                    Ok(cancelled) => attached.cancelled.extend(cancelled.into_iter().map(|id|
                        ActionEvidence::without_snapshot(ActionResult {
                            id,
                            outcome: Err("Session control superseded by Stop before engine submission. Nothing was submitted.".into()),
                        }))),
                    Err(err) => {
                        if err == DispatchError::Closed {
                            self.closed = true;
                        }
                        return Err(err);
                    }
                }

            }
        }
        self.next_id = next;
        self.pending.insert(id, kind);
        Ok(id)
    }

    /// Request app-owned disconnect explicitly (not automatically on Drop).
    /// Wait for its ActionResult before dropping an engine/runtime you own.
    pub fn request_disconnect(&mut self) -> Result<ActionId, DispatchError> {
        self.dispatch(Op::Disconnect)
    }

    /// Backwards-compatible, nonblocking UI poll. Consumes the same receipts
    /// as poll_evidence, intentionally discarding snapshot evidence. Callers
    /// must choose one poll method per receipt; there is only one drain.
    pub fn poll_completions(&mut self) -> Vec<ActionResult> {
        self.poll_evidence().into_iter().map(|e| e.result).collect()
    }

    /// Nonblocking UI-frame poll with observed post-ack snapshots for successful
    /// actual engine actions. Every admitted action has one receipt; errors
    /// and broken-worker unknown outcomes carry no snapshot evidence.
    pub fn poll_evidence(&mut self) -> Vec<ActionEvidence> {
        let mut out = Vec::new();
        match &mut self.backend {
            Backend::Preview { completions, .. } => out.extend(completions.drain(..)),
            Backend::Attached(attached) => {
                out.extend(attached.cancelled.drain(..));
                loop {
                    match attached.completions.try_recv() {
                        Ok(result) => out.push(result),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            self.closed = true;
                            break;
                        }
                    }
                }
            },
        }
        for evidence in &out {
            self.pending.remove(&evidence.result.id);
        }
        if self.closed {
            out.extend(std::mem::take(&mut self.pending).into_keys().map(|id| {
                ActionEvidence::without_snapshot(ActionResult {
                    id, outcome: Err("Action bridge closed before engine acknowledgment; outcome unknown. Check the current snapshot before retrying.".into()),
                })
            }));
        }
        out
    }
}

impl Drop for CoreBridge {
    fn drop(&mut self) {
        if let Backend::Attached(attached) = &mut self.backend {
            if let Some(stop) = attached.stop.take() {
                let _ = stop.send(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn remembered_startup_admission_requires_exact_saved_id_and_idle_attached_owner() {
        let mut s = dewpoint_core::snapshot::Snapshot::default();
        s.settings.startup_device = Some(dewpoint_core::store::StartupDevice {
            id: "fixture-exact-id".into(), name: "Fixture".into(),
        });
        let permit = |mode, pending, snap: &dewpoint_core::snapshot::Snapshot, id|
            super::remembered_startup_admitted(mode, pending, snap, id);
        assert!(permit(super::BridgeMode::Attached, 0, &s, "fixture-exact-id"));
        assert!(!permit(super::BridgeMode::Attached, 0, &s, "fixture-other"));
        assert!(!permit(super::BridgeMode::Preview, 0, &s, "fixture-exact-id"));
        assert!(!permit(super::BridgeMode::Attached, 1, &s, "fixture-exact-id"));
        assert!(!permit(super::BridgeMode::Attached, 0, &s, ""));
        let mut preview = super::CoreBridge::preview_with_snapshot(s.clone());
        assert_eq!(preview.dispatch(Op::StartupScanFor { expected_id: "fixture-exact-id".into() }),
            Err(super::DispatchError::AutomaticStartupForbidden));
        assert_eq!(preview.pending_count(), 0);
        s.scan.scanning = true;
        assert!(!permit(super::BridgeMode::Attached, 0, &s, "fixture-exact-id"));
        s.scan.scanning = false;
        s.connection.status = dewpoint_core::snapshot::ConnStatus::Connecting;
        assert!(!permit(super::BridgeMode::Attached, 0, &s, "fixture-exact-id"));
    }
    use super::*;
    use dewpoint_core::{engine::SettingsPatch, store::Store};
    use std::time::Duration;

    #[test]
    fn command_ack_timing_is_monotonic_scoped_and_drops_invalid_observations() {
        let mut s = Snapshot::default();
        s.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
        s.connection.device_id = Some("fixture transport".into());
        s.device = Some(dewpoint_core::snapshot::DeviceInfo {
            serial: "fixture serial".into(), ..Default::default()
        });
        s.live.temp_display_epoch = Some(4);
        let bound = PhysicalDeviceScope::from_snapshot(&s).unwrap();
        let scope = Scope::Device(bound);
        let op = Op::SelectSlot { slot: 1 };
        let t = Instant::now();
        let timing = || PendingAckTiming::for_request(&op, Some(&scope), &s, t).unwrap();
        assert_eq!(timing().accepted(t + Duration::from_millis(71), &s, Some(4)),
            Some(CommandAckTiming { epoch: 4, action: PendingDevice::SelectSlot(1), elapsed_ms: 71 }));
        assert!(timing().accepted(t - Duration::from_millis(1), &s, Some(4)).is_none());
        assert!(timing().accepted(t + Duration::from_millis(MAX_ACK_MS + 1), &s, Some(4)).is_none());
        assert!(timing().accepted(t, &s, Some(5)).is_none());
        let mut changed = s.clone();
        changed.device.as_mut().unwrap().serial = "another fixture".into();
        assert!(!timing().matches(&changed, Some(4)));
        assert!(timing().accepted(t, &changed, Some(4)).is_none());
        assert!(PendingAckTiming::for_request(&op, Some(&scope), &changed, t).is_none());
        assert!(PendingAckTiming::for_request(&op, None, &s, t).is_none());
        assert!(PendingAckTiming::for_request(&Op::Scan, Some(&scope), &s, t).is_none());
    }

    #[test]
    fn conditional_profile_save_requires_device_scope_and_retains_pending_feedback() {
        let mut bridge = CoreBridge::preview();
        let profile = dewpoint_core::profile::Profile::default_slot(2);
        let op = Op::SaveProfileIfCurrent { profile: profile.clone(), expected: profile };
        assert_eq!(PendingDevice::from_op(&op), Some(PendingDevice::SaveSlot(2)));
        assert_eq!(bridge.dispatch(op), Err(DispatchError::PhysicalScopeRequiresOwnedLive));
        assert_eq!(bridge.pending_count(), 0);
        assert!(bridge.poll_completions().is_empty());
    }

    #[test]
    fn device_pending_feedback_tracks_exact_admitted_action_and_receipt() {
        let mut bridge = CoreBridge::preview();
        let select = bridge.dispatch(Op::SelectSlot { slot: 2 }).unwrap();
        assert_eq!(bridge.pending_device(), Some((select, PendingDevice::SelectSlot(2))));
        assert_eq!(PendingDevice::SelectSlot(2).caption(), "Selecting flash slot 3");
        let stop = bridge.dispatch(Op::Stop).unwrap();
        assert_eq!(bridge.pending_device(), Some((stop, PendingDevice::Stop)));
        assert_eq!(bridge.pending_count(), 2);
        assert_eq!(bridge.dispatch(Op::Stop), Err(DispatchError::DuplicateControl));
        let receipts = bridge.poll_evidence();
        assert_eq!(receipts.iter().map(|v|v.result.id).collect::<Vec<_>>(), vec![select, stop]);
        assert!(receipts.iter().all(|v| v.result.outcome == Ok(ActionOutcome::PreviewRecorded)));
        assert!(bridge.pending_device().is_none());
        assert_eq!(bridge.snapshot().active_slot, None);
    }

    #[test]
    fn preview_receipts_do_not_mutate_or_claim_hardware() {
        let mut bridge = CoreBridge::preview();
        let before = bridge.snapshot();
        let first = bridge.dispatch(Op::Scan).unwrap();
        let second = bridge.request_disconnect().unwrap();
        assert_eq!(bridge.mode(), BridgeMode::Preview);
        assert!(Arc::ptr_eq(&before, &bridge.snapshot()));
        assert!(bridge.temperature_display().epoch().is_none());
        assert_eq!(bridge.pending_count(), 2);
        assert_eq!(
            bridge.poll_completions(),
            [
                ActionResult {
                    id: first,
                    outcome: Ok(ActionOutcome::PreviewRecorded)
                },
                ActionResult {
                    id: second,
                    outcome: Ok(ActionOutcome::PreviewRecorded)
                },
            ]
        );
        assert!(!bridge.is_pending(first));
        assert!(bridge.poll_completions().is_empty());
    }

    #[test]
    fn startup_disabled_and_no_action_id_reuse() {
        let mut bridge = CoreBridge::preview();
        assert_eq!(
            bridge.dispatch(Op::StartupScan),
            Err(DispatchError::AutomaticStartupForbidden)
        );
        assert_eq!(bridge.dispatch(Op::Scan), Ok(ActionId(1)));
        bridge.next_id = u64::MAX;
        assert_eq!(
            bridge.dispatch(Op::Scan),
            Err(DispatchError::SequenceExhausted)
        );
        assert_eq!(bridge.pending_count(), 1);
    }

    #[test]
    fn bounded_normal_queue_reserves_distinct_stop_and_disconnect() {
        let mut bridge = CoreBridge::preview();
        for _ in 0..NORMAL_PENDING_LIMIT {
            bridge.dispatch(Op::Scan).unwrap();
        }
        assert_eq!(bridge.dispatch(Op::Scan), Err(DispatchError::Busy));
        assert!(bridge.dispatch(Op::Stop).is_ok());
        assert_eq!(
            bridge.dispatch(Op::Stop),
            Err(DispatchError::DuplicateControl)
        );
        assert!(bridge.request_disconnect().is_ok());
        assert_eq!(
            bridge.request_disconnect(),
            Err(DispatchError::DuplicateControl)
        );
        assert_eq!(bridge.poll_completions().len(), NORMAL_PENDING_LIMIT + 2);
        assert_eq!(bridge.pending_count(), 0);
        assert!(bridge.dispatch(Op::Scan).is_ok());
    }

    fn fixture_scope(epoch: u64, serial: &str) -> PhysicalDeviceScope {
        let mut snapshot = Snapshot::default();
        snapshot.connection.status = dewpoint_core::snapshot::ConnStatus::Connected;
        snapshot.connection.device_id = Some("fixture transport".into());
        snapshot.device = Some(dewpoint_core::snapshot::DeviceInfo {
            serial: serial.into(), ..Default::default()
        });
        snapshot.live.temp_display_epoch = Some(epoch);
        PhysicalDeviceScope::from_snapshot(&snapshot).unwrap()
    }

    fn control_scope(device: PhysicalDeviceScope, stop: bool) -> PhysicalControlScope {
        let guard = if stop {
            dewpoint_core::engine::PhysicalControlGuard::EmergencyStop
        } else {
            dewpoint_core::engine::PhysicalControlGuard::Idle {
                expected_active_slot: Some(0),
                expected_profile: dewpoint_core::profile::Profile::default_slot(0),
            }
        };
        PhysicalControlScope::new(device, guard, 0)
    }

    fn fixture_request(id: u64, op: Op, owner: Option<PhysicalDeviceScope>) -> Request {
        Request { id: ActionId(id), op, scope: None, timing: None,
            owner: owner.map(RequestOwner::Physical) }
    }

    #[tokio::test]
    async fn full_mailbox_reserves_stop_and_cancels_only_matching_queued_heat_intents() {
        let queue = RequestMailbox::default();
        let active = fixture_scope(1, "same device");
        let next_link = fixture_scope(2, "same device");
        // One previously popped operation may already be in flight. Stop
        // cannot recall that operation, but needn't wait for the other 32.
        queue.submit(fixture_request(1, Op::Start { slot: Some(0) }, Some(active.clone()))).unwrap();
        assert_eq!(queue.next().await.unwrap().id, ActionId(1));
        queue.submit(fixture_request(2, Op::StartTimed { slot: Some(0), duration_s: 60. }, Some(active.clone()))).unwrap();
        queue.submit(fixture_request(3, Op::RunCurve { id: "fixture".into() }, Some(active.clone()))).unwrap();
        queue.submit(fixture_request(4, Op::Boost, Some(active.clone()))).unwrap();
        queue.submit(fixture_request(5, Op::AddTemp { delta_f: 10. }, Some(active.clone()))).unwrap();
        queue.submit(fixture_request(6, Op::AddTime { delta_s: 10. }, Some(active.clone()))).unwrap();
        // A different connection generation is not the same owner.
        queue.submit(fixture_request(7, Op::Start { slot: Some(0) }, Some(next_link))).unwrap();
        for id in 8..=33 {
            queue.submit(fixture_request(id, Op::DismissResult, None)).unwrap();
        }
        // Owner close still has a FIFO slot even when normal work is full.
        queue.submit(fixture_request(34, Op::Disconnect, None)).unwrap();
        assert_eq!(queue.submit(fixture_request(35, Op::DismissResult, None)), Err(DispatchError::Busy));
        let cancelled = queue.submit(fixture_request(35, Op::Stop, Some(active))).unwrap();
        assert_eq!(cancelled, (2..=6).map(ActionId).collect::<Vec<_>>());
        assert_eq!(queue.next().await.unwrap().id, ActionId(35));
        for id in 7..=34 {
            assert_eq!(queue.next().await.unwrap().id, ActionId(id));
        }
    }

    #[tokio::test]
    async fn attached_stop_supersedes_an_older_start_and_gets_first_engine_receipt() {
        // In-memory engine: no scan, simulated connection or real device.
        // Synthetic scopes let the bridge expose ordering without wire writes.
        let engine = Engine::spawn(Store::load_in_memory());
        let mut bridge = CoreBridge::attach(engine.clone(), &Handle::current());
        let active = fixture_scope(1, "fixture");
        let stale = fixture_scope(2, "fixture");
        let settings = bridge.dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
            theme: Some("after-stop".into()), ..Default::default()
        }))).unwrap();
        let same_start = bridge.dispatch_control_scoped(control_scope(active.clone(), false),
            Op::Start { slot: Some(0) }).unwrap();
        let other_start = bridge.dispatch_control_scoped(control_scope(stale, false),
            Op::Start { slot: Some(0) }).unwrap();
        let stop = bridge.dispatch_control_scoped(control_scope(active.clone(), true), Op::Stop).unwrap();
        assert_eq!(bridge.pending_device(), Some((stop, PendingDevice::Stop)));
        assert_eq!(bridge.dispatch_control_scoped(control_scope(active.clone(), false),
            Op::Start { slot: Some(0) }), Err(DispatchError::StopPending));
        assert_eq!(bridge.dispatch_control_scoped(control_scope(active, true), Op::Stop),
            Err(DispatchError::DuplicateControl));

        let mut all = bridge.poll_evidence();
        // A cancellation has its own receipt and no invented engine evidence.
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].result.id, same_start);
        assert!(all[0].result.outcome.as_ref().unwrap_err().contains("superseded by Stop"));
        assert!(all[0].snapshot_after_ack.is_none());
        assert!(all[0].command_ack.is_none());

        tokio::time::timeout(Duration::from_secs(2), async {
            while all.len() < 4 {
                all.extend(bridge.poll_evidence());
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        assert_eq!(all.iter().map(|e| e.result.id).collect::<Vec<_>>(),
            vec![same_start, stop, settings, other_start]);
        // The stale Stop and other-generation Start never enter device I/O.
        assert!(all[1].result.outcome.is_err());
        assert!(all[1].snapshot_after_ack.is_none());
        assert_eq!(all[2].result.outcome, Ok(ActionOutcome::EngineAccepted));
        assert!(all[3].result.outcome.is_err());
        assert!(all[3].snapshot_after_ack.is_none());
        assert_eq!(bridge.snapshot().settings.theme, "after-stop");
        assert!(bridge.poll_evidence().is_empty());
        assert_eq!(bridge.pending_count(), 0);
    }

    #[tokio::test]
    async fn unscoped_unverified_stop_never_waits_for_a_future_device() {
        let engine = Engine::spawn(Store::load_in_memory());
        let mut bridge = CoreBridge::attach(engine, &Handle::current());
        assert_eq!(bridge.dispatch(Op::Stop), Err(DispatchError::PhysicalScopeRequiresOwnedLive));
        assert_eq!(bridge.pending_count(), 0);
        assert!(bridge.poll_evidence().is_empty());
    }

    /// Exercises the real engine command contract using only an in-memory settings
    /// store. No startup/scan/connect/simulator/device operations occur.
    #[tokio::test]
    async fn attached_engine_settings_acknowledgment_is_ordered_and_current() {
        let engine = Engine::spawn(Store::load_in_memory());
        let mut bridge = CoreBridge::attach(engine.clone(), &Handle::current());
        assert_eq!(bridge.mode(), BridgeMode::Attached);
        let a = bridge
            .dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
                theme: Some("rune-fixture-a".into()),
                ..Default::default()
            })))
            .unwrap();
        let b = bridge
            .dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
                theme: Some("rune-fixture-b".into()),
                ..Default::default()
            })))
            .unwrap();
        let mut results = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), async {
            while results.len() < 2 {
                results.extend(bridge.poll_completions());
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("in-memory engine did not acknowledge settings");
        assert_eq!(
            results,
            [
                ActionResult {
                    id: a,
                    outcome: Ok(ActionOutcome::EngineAccepted)
                },
                ActionResult {
                    id: b,
                    outcome: Ok(ActionOutcome::EngineAccepted)
                },
            ]
        );
        assert_eq!(bridge.snapshot().settings.theme, "rune-fixture-b");
        assert!(engine.store_path().as_os_str().is_empty());
        assert_eq!(bridge.pending_count(), 0);
    }

    #[tokio::test]
    async fn dropping_bridge_before_worker_runs_cancels_unsubmitted_actions() {
        let engine = Engine::spawn(Store::load_in_memory());
        let original = engine.snapshot().settings.theme.clone();
        let mut bridge = CoreBridge::attach(engine.clone(), &Handle::current());
        bridge
            .dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
                theme: Some("must-not-apply".into()),
                ..Default::default()
            })))
            .unwrap();
        drop(bridge);
        // Current-thread test: worker first runs after yielding; biased stop
        // must win over the queued settings operation.
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
        assert_eq!(engine.snapshot().settings.theme, original);
    }

    #[test]
    fn discovered_connect_preview_receipt_is_inert_and_correlated() {
        let mut fixture=Snapshot::default();
        fixture.scan.scanning=true;
        let mut bridge=CoreBridge::preview_with_snapshot(fixture.clone());
        let op=Op::ConnectDiscovered {id:"fixture-only".into()};
        assert_eq!(PendingKind::for_op(&op),PendingKind::Normal);
        assert!(PendingDevice::from_op(&op).is_none());
        let id=bridge.dispatch(op).unwrap();
        let evidence=bridge.poll_evidence();
        assert_eq!(evidence.len(),1);
        assert_eq!(evidence[0].result,ActionResult{id,outcome:Ok(ActionOutcome::PreviewRecorded)});
        assert!(evidence[0].snapshot_after_ack.is_none());
        assert!(evidence[0].session_observation.is_none());
        assert!(evidence[0].device_action.is_none());
        assert_eq!(*bridge.snapshot(),fixture);
        assert_eq!(bridge.pending_count(),0);
    }
    #[test]
    fn preview_evidence_is_absent_and_legacy_drain_is_not_a_second_copy() {
        let mut fixture = Snapshot::default();
        fixture.settings.theme = "fixture-only".into();
        let mut bridge = CoreBridge::preview_with_snapshot(fixture);
        let first = bridge.dispatch(Op::DismissResult).unwrap();
        let evidence = bridge.poll_evidence();
        assert_eq!(evidence.len(), 1);
        assert_eq!(
            evidence[0].result,
            ActionResult {
                id: first,
                outcome: Ok(ActionOutcome::PreviewRecorded)
            }
        );
        assert!(evidence[0].snapshot_after_ack.is_none());
        assert!(bridge.poll_completions().is_empty());
        let second = bridge.dispatch(Op::DismissResult).unwrap();
        assert_eq!(bridge.poll_completions()[0].id, second);
        assert!(bridge.poll_evidence().is_empty());
        assert_eq!(bridge.snapshot().settings.theme, "fixture-only");
    }

    #[tokio::test]
    async fn ordered_setting_receipts_hold_their_observed_post_ack_snapshots() {
        let engine = Engine::spawn(Store::load_in_memory());
        let mut bridge = CoreBridge::attach(engine.clone(), &Handle::current());
        let a = bridge
            .dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
                theme: Some("evidence-a".into()),
                ..Default::default()
            })))
            .unwrap();
        let b = bridge
            .dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
                theme: Some("evidence-b".into()),
                ..Default::default()
            })))
            .unwrap();

        // Wait for the second setting before draining. Reading the latest snapshot
        // at UI poll instead of worker ack would incorrectly label both receipts B.
        tokio::time::timeout(Duration::from_secs(2), async {
            while bridge.snapshot().settings.theme != "evidence-b" {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let mut evidence = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), async {
            while evidence.len() < 2 {
                evidence.extend(bridge.poll_evidence());
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            evidence[0].result,
            ActionResult {
                id: a,
                outcome: Ok(ActionOutcome::EngineAccepted)
            }
        );
        assert_eq!(
            evidence[1].result,
            ActionResult {
                id: b,
                outcome: Ok(ActionOutcome::EngineAccepted)
            }
        );
        assert_eq!(
            evidence[0]
                .snapshot_after_ack
                .as_ref()
                .unwrap()
                .settings
                .theme,
            "evidence-a"
        );
        assert_eq!(
            evidence[1]
                .snapshot_after_ack
                .as_ref()
                .unwrap()
                .settings
                .theme,
            "evidence-b"
        );
        assert_eq!(bridge.snapshot().settings.theme, "evidence-b");
        assert!(bridge.poll_completions().is_empty());
        assert_eq!(bridge.pending_count(), 0);
        assert!(engine.store_path().as_os_str().is_empty());
    }

    #[tokio::test]
    async fn engine_error_does_not_claim_post_ack_snapshot() {
        let engine = Engine::spawn(Store::load_in_memory());
        let mut bridge = CoreBridge::attach(engine, &Handle::current());
        // No connected device; core rejects this host-side remember setting
        // without issuing a device or network operation.
        let id = bridge.dispatch(Op::RememberDevice(true)).unwrap();
        let mut evidence = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), async {
            while evidence.is_empty() {
                evidence.extend(bridge.poll_evidence());
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(evidence.len(), 1);
        assert_eq!(evidence[0].result.id, id);
        assert!(evidence[0].result.outcome.is_err());
        assert!(evidence[0].snapshot_after_ack.is_none());
        assert!(bridge.poll_completions().is_empty());
    }

    #[tokio::test]
    async fn closed_worker_unknown_receipt_is_emitted_once_without_evidence() {
        let engine = Engine::spawn(Store::load_in_memory());
        // Deterministic channel failure fixture: no Engine operation is submitted.
        let requests = Arc::new(RequestMailbox::default());
        let (completed, completions) = mpsc::channel();
        let pending_id = ActionId(17);
        drop(completed);
        let mut bridge = CoreBridge {
            backend: Backend::Attached(Attached {
                engine,
                requests,
                completions,
                cancelled: VecDeque::new(),
                stop: None,
                completion_wake: Arc::new(Mutex::new(None)),
            }),
            next_id: 18,
            pending: BTreeMap::from([(pending_id, PendingKind::Normal)]),
            closed: false,
        };
        let result = bridge.poll_evidence();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].result.id, pending_id);
        assert!(
            result[0]
                .result
                .outcome
                .as_ref()
                .unwrap_err()
                .contains("outcome unknown")
        );
        assert!(result[0].snapshot_after_ack.is_none());
        assert!(bridge.is_closed());
        assert_eq!(bridge.pending_count(), 0);
        assert!(bridge.poll_completions().is_empty());
        assert!(bridge.poll_evidence().is_empty());
    }
}
