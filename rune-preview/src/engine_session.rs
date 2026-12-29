//! Explicitly owned Dewpoint core/runtime session for future Rune integration.
//! Preview-only UI should continue using CoreBridge::preview; constructing a
//! session is optional. No automatic scan, Bluetooth connection, API server,
//! voice engine, heater operation or default Store open is introduced here.
use crate::core_bridge::{
    ActionEvidence, ActionId, ActionOutcome, ActionResult, CoreBridge, DispatchError,
};
use crate::live_service_host_candidate::{
    ExplicitLiveAdmission, HostError, HostReply, HostRequest, LiveServiceHost, OwnerOrigin,
};
use crate::service_lifecycle::ServiceAdmission;
use dewpoint_core::{
    display_temp::DisplayTemperatureState,
    engine::{
        CurveRunScope, Engine, HistoryClearEvidence, HistoryScope, Op, PhysicalControlScope,
        PhysicalDeviceScope,
    },
    snapshot::{ConnStatus, Snapshot},
    store::Store,
};
use std::{
    fmt,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tokio::{
    runtime::{Builder, Handle, Runtime},
    sync::watch,
};

const POLL_INTERVAL: Duration = Duration::from_millis(5);
const DROP_GRACE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionMode {
    /// Core engine using Store::load_in_memory. Physical scan/connect disallowed.
    SimulatorOnly,
    /// The caller intentionally supplied the Store and may submit explicit
    /// physical actions. The constructor itself submits none.
    CallerOwnedStore,
}

#[derive(Debug)]
pub enum SessionError {
    Runtime(std::io::Error),
    SimulatorPhysicalAction,
    Bridge(DispatchError),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(e) => write!(f, "Could not initialize the dedicated engine runtime: {e}"),
            Self::SimulatorPhysicalAction => f.write_str(
                "Physical Bluetooth scan/connect is disabled in the in-memory simulator session.",
            ),
            Self::Bridge(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for SessionError {}

impl From<DispatchError> for SessionError {
    fn from(value: DispatchError) -> Self {
        Self::Bridge(value)
    }
}

/// The explicit final disconnect result, never a physical verification claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisconnectReceipt {
    /// Core returned Ok and had already published its resulting snapshot. Core
    /// itself may ignore transport shutdown errors/timeouts; a machine/device
    /// connection or heater state is NOT independently verified by this receipt.
    EngineAccepted {
        id: ActionId,
        snapshot_status: ConnStatus,
    },
    NotAcknowledged {
        id: ActionId,
        message: String,
    },
    NotSubmitted {
        reason: String,
    },
    /// A submitted operation can still complete after our receipt deadline.
    UnknownAfterTimeout {
        id: ActionId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeRelease {
    /// Runtime shutdown_timeout was called with the remaining budget. Tokio's
    /// API does not confirm that every blocking task finished.
    BoundedWaitRequested,
    /// Inside another Tokio context, use its documented nonblocking release
    /// rather than attempting to block-drop a runtime and panicking.
    BackgroundReleaseRequested,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceShutdown {
    NotConfigured,
    Verified,
    Unconfirmed(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShutdownReport {
    pub services: ServiceShutdown,
    /// API snapshot publication is independent of proven listener/voice resource release.
    pub api_publication_error_count: usize,
    pub disconnect: DisconnectReceipt,
    /// The Engine host's exclusive snapshot sender disappeared before runtime
    /// release. This observes host/channel closure, not a successful JoinHandle
    /// or a hardware result (the Engine API exposes no host JoinHandle).
    pub host_snapshot_channel_closed: bool,
    pub runtime_release: RuntimeRelease,
    /// Final receipt(s), plus earlier pending action receipts received during shutdown.
    pub action_results: Vec<ActionResult>,
    pub elapsed: Duration,
}

/// UI/main-thread owner. No raw Engine clone or Runtime Handle is exposed:
/// otherwise simulator-only callers could accidentally submit physical ops or
/// keep the host alive past shutdown. All user actions use one ordered bridge.
pub struct EngineSession {
    mode: SessionMode,
    runtime: Option<Runtime>,
    bridge: Option<CoreBridge>,
    host_snapshot: watch::Receiver<Arc<Snapshot>>,
    wake_observer: Option<crate::frontend_wake::WakeObserver>,
    service_host: Option<LiveServiceHost>,
    service_reply: Option<std::sync::mpsc::Receiver<Result<HostReply, HostError>>>,
    service_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    startup_owner_allowed: bool,
}

impl fmt::Debug for EngineSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineSession")
            .field("mode", &self.mode)
            .field(
                "pending",
                &self.bridge.as_ref().map(CoreBridge::pending_count),
            )
            .finish_non_exhaustive()
    }
}

impl EngineSession {
    /// Temporary simulation data lives only in memory. Caller explicitly chooses
    /// whether to ConnectSimulator; constructing merely starts the idle core.
    pub fn temporary_in_memory() -> Result<Self, SessionError> {
        Self::with_store(Store::load_in_memory(), SessionMode::SimulatorOnly, false)
    }

    /// Explicit caller-owned Store without live service startup, used by isolated
    /// engine and UI fixtures. Production uses from_explicit_live_store.
    #[cfg(test)]
    pub fn from_caller_store(store: Store) -> Result<Self, SessionError> {
        Self::with_store(store, SessionMode::CallerOwnedStore, false)
    }

    pub fn from_explicit_live_store(store: Store) -> Result<Self, SessionError> {
        Self::with_store(store, SessionMode::CallerOwnedStore, true)
    }
    #[cfg(test)]
    pub(crate) fn temporary_fixture_store(store: Store) -> Result<Self, SessionError> {
        Self::with_store(store, SessionMode::SimulatorOnly, false)
    }
    #[cfg(test)]
    pub(crate) fn fake_service_fixture() -> Result<(Self, impl Fn() -> Vec<&'static str>), SessionError> {
        // Use an in-memory caller-owned Store so the actual UI admission path is
        // exercised without real audio, BLE or a user Store.
        let mut session = Self::from_caller_store(Store::load_in_memory())?;
        let handle = session.runtime.as_ref().expect("fixture owns its runtime").handle();
        let (host, observations) = LiveServiceHost::attach_fake_fixture(handle);
        session.service_host = Some(host);
        Ok((session, observations))
    }
    fn with_store(
        store: Store,
        mode: SessionMode,
        explicit_live: bool,
    ) -> Result<Self, SessionError> {
        // A real persistent launch is the only owner allowed to initiate
        // remembered startup. In-memory explicit-live tests are excluded.
        let startup_owner_allowed = explicit_live && mode == SessionMode::CallerOwnedStore
            && !store.path().as_os_str().is_empty();
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("dewpoint-rune-engine")
            .enable_all()
            .build()
            .map_err(SessionError::Runtime)?;
        let engine = {
            let _guard = runtime.enter();
            Engine::spawn(store)
        };
        let host_snapshot = engine.subscribe();
        let service_host = if explicit_live {
            let admission = ExplicitLiveAdmission::from_owner(
                OwnerOrigin::CallerOwnedStore,
                true,
                ServiceAdmission {
                    loopback_control_api: true,
                    microphone: true,
                    online_dictation: false,
                },
            )
            .expect("explicit caller-owned admission");
            Some(LiveServiceHost::attach_explicit_live(
                engine.clone(),
                admission,
                runtime.handle(),
            ))
        } else {
            None
        };
        let bridge = CoreBridge::attach(engine, runtime.handle());
        Ok(Self {
            mode,
            runtime: Some(runtime),
            bridge: Some(bridge),
            host_snapshot,
            wake_observer: None,
            service_host,
            service_reply: None,
            service_wake: None,
            startup_owner_allowed,
        })
    }

    /// Consume the explicit launch opportunity once. This is not a generic
    /// UI operation and never runs on render or from in-memory fixture owners.
    pub(crate) fn initialize_remembered_startup(&mut self) -> Result<Option<ActionId>, SessionError> {
        if !std::mem::take(&mut self.startup_owner_allowed) { return Ok(None); }
        let snapshot = self.snapshot();
        let Some(target) = snapshot.settings.startup_device.as_ref().filter(|d| !d.id.trim().is_empty()) else {
            return Ok(None);
        };
        self.bridge.as_mut().ok_or(DispatchError::Closed)?
            .dispatch_initial_remembered_scan(&target.id)
            .map(Some).map_err(Into::into)
    }

    /// Only owner-scoped wake registration; no device operations and no raw engine exposure.
    pub fn install_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.stop_wake();
        self.service_wake = Some(wake.clone());
        if let (Some(runtime), Some(bridge)) = (&self.runtime, self.bridge.as_mut()) {
            if let Some((snapshots, temps)) = bridge.watch_subscriptions() {
                bridge.set_completion_wake(Some(wake.clone()));
                self.wake_observer = Some(crate::frontend_wake::WakeObserver::start(
                    runtime.handle(),
                    snapshots,
                    temps,
                    move || wake(),
                ));
            }
        }
    }
    fn stop_wake(&mut self) {
        self.service_wake = None;
        drop(self.wake_observer.take());
        if let Some(bridge) = self.bridge.as_mut() {
            bridge.set_completion_wake(None);
        }
    }
    pub(crate) fn has_live_services(&self) -> bool {
        self.service_host.is_some()
    }
    pub(crate) fn service_pending(&self) -> bool {
        self.service_reply.is_some()
    }
    pub(crate) fn request_service(&mut self, request: HostRequest) -> Result<(), String> {
        if self.service_reply.is_some() {
            return Err("A service request is already pending.".into());
        }
        let client = self
            .service_host
            .as_ref()
            .ok_or("Explicit live service owner unavailable")?
            .client();
        let runtime = self.runtime.as_ref().ok_or("Engine runtime unavailable")?;
        let wake = self.service_wake.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        runtime.spawn(async move {
            let result = client.request(request).await;
            let _ = tx.send(result);
            if let Some(wake) = wake {
                wake();
            }
        });
        self.service_reply = Some(rx);
        Ok(())
    }
    pub(crate) fn poll_service(&mut self) -> Option<Result<HostReply, HostError>> {
        match self.service_reply.as_ref()?.try_recv() {
            Ok(r) => {
                self.service_reply = None;
                Some(r)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.service_reply = None;
                Some(Err(HostError::WorkerClosed))
            }
        }
    }
    pub fn mode(&self) -> SessionMode {
        self.mode
    }
    pub(crate) fn owned_store_copy(&self) -> Option<dewpoint_core::store::StoreData> {
        self.bridge.as_ref()?.owned_store_copy()
    }
    pub(crate) fn session_index(&self) -> Vec<dewpoint_core::session::SessionIndex> {
        self.bridge.as_ref().map(CoreBridge::session_index).unwrap_or_default()
    }
    pub(crate) fn owned_session_detail(
        &self,
        id: &str,
    ) -> Option<dewpoint_core::session::SessionRecord> {
        self.bridge.as_ref()?.owned_session_detail(id)
    }
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.host_snapshot.borrow().clone()
    }

    pub fn temperature_display(&self) -> DisplayTemperatureState {
        self.bridge
            .as_ref()
            .map(CoreBridge::temperature_display)
            .unwrap_or_default()
    }

    pub fn pending_count(&self) -> usize {
        self.bridge
            .as_ref()
            .map(CoreBridge::pending_count)
            .unwrap_or(0)
    }

    /// No revision is available once the owned engine bridge is gone.
    pub(crate) fn action_revision(&self)->Option<u64> {
        self.bridge.as_ref().map(CoreBridge::action_revision)
    }

    pub(crate) fn pending_device(&self) -> Option<(ActionId, crate::core_bridge::PendingDevice)> {
        self.bridge.as_ref()?.pending_device()
    }

    pub fn dispatch(&mut self, op: Op) -> Result<ActionId, SessionError> {
        // StartupScan is explicitly rejected by CoreBridge in both modes.
        if self.mode == SessionMode::SimulatorOnly && matches!(&op, Op::Scan | Op::Connect { .. } | Op::ConnectDiscovered { .. } | Op::DisconnectCarta { .. } | Op::CancelAutoConnect { .. }) {
            return Err(SessionError::SimulatorPhysicalAction);
        }
        self.bridge
            .as_mut()
            .ok_or(DispatchError::Closed)?
            .dispatch(op)
            .map_err(Into::into)
    }

    pub(crate) fn dispatch_control_scoped(
        &mut self,
        scope: PhysicalControlScope,
        op: Op,
    ) -> Result<ActionId, SessionError> {
        if self.mode != SessionMode::CallerOwnedStore {
            return Err(SessionError::SimulatorPhysicalAction);
        }
        self.bridge
            .as_mut()
            .ok_or(DispatchError::Closed)?
            .dispatch_control_scoped(scope, op)
            .map_err(Into::into)
    }
    pub(crate) fn dispatch_curve_scoped(
        &mut self,
        scope: CurveRunScope,
        op: Op,
    ) -> Result<ActionId, SessionError> {
        if self.mode != SessionMode::CallerOwnedStore {
            return Err(SessionError::SimulatorPhysicalAction);
        }
        self.bridge
            .as_mut()
            .ok_or(DispatchError::Closed)?
            .dispatch_curve_scoped(scope, op)
            .map_err(Into::into)
    }
    pub(crate) fn capture_curve_run(
        &self,
        displayed: &Snapshot,
        curve: &dewpoint_core::curve::Curve,
    ) -> Result<CurveRunScope, String> {
        if self.mode != SessionMode::CallerOwnedStore {
            return Err("Physical curve run unavailable in temporary simulator".into());
        }
        self.bridge
            .as_ref()
            .ok_or("Owner closed")?
            .capture_curve_run(displayed, curve)
    }
    pub(crate) fn dispatch_history_scoped(
        &mut self,
        scope: HistoryScope,
        op: Op,
    ) -> Result<ActionId, SessionError> {
        self.bridge
            .as_mut()
            .ok_or(DispatchError::Closed)?
            .dispatch_history_scoped(scope, op)
            .map_err(Into::into)
    }
    pub(crate) fn history_delete_scope(
        &self,
        displayed: &dewpoint_core::session::SessionRecord,
    ) -> Result<HistoryScope, String> {
        self.bridge
            .as_ref()
            .ok_or("Owner closed")?
            .history_delete_scope(displayed)
    }
    pub(crate) fn history_clear_evidence(&self) -> Result<HistoryClearEvidence, String> {
        self.bridge
            .as_ref()
            .ok_or("Owner closed")?
            .history_clear_evidence()
    }
    pub fn dispatch_scoped(
        &mut self,
        scope: PhysicalDeviceScope,
        op: Op,
    ) -> Result<ActionId, SessionError> {
        if self.mode != SessionMode::CallerOwnedStore {
            return Err(SessionError::SimulatorPhysicalAction);
        }
        self.bridge
            .as_mut()
            .ok_or(DispatchError::Closed)?
            .dispatch_scoped(scope, op)
            .map_err(Into::into)
    }
    pub fn poll_completions(&mut self) -> Vec<ActionResult> {
        self.bridge
            .as_mut()
            .map(CoreBridge::poll_completions)
            .unwrap_or_default()
    }

    pub fn poll_evidence(&mut self) -> Vec<ActionEvidence> {
        self.bridge
            .as_mut()
            .map(CoreBridge::poll_evidence)
            .unwrap_or_default()
    }

    /// Explicit graceful-quit path. Consume the owner after UI action admission
    /// stops, usually after the native event loop exits. This is a bounded
    /// synchronous wait; do not call from render/poll callbacks.
    ///
    /// Existing admitted requests are serialized and allowed to finish before the
    /// final explicit CoreBridge::request_disconnect. No later actions can race
    /// it because this takes ownership and the raw Engine is private. Existing
    /// core Disconnect semantics can stop an active *curve* and restore the vault
    /// as normal cleanup, but this owner adds no Stop/Start/heat command.
    ///
    /// Timeout does not prove the disconnect failed or succeeded and no retry
    /// is silently issued. Drop's fallback cannot fabricate an acknowledgment.
    pub fn shutdown(mut self, budget: Duration) -> ShutdownReport {
        self.stop_wake();
        let started = Instant::now();
        let mut action_results = Vec::new();
        let mut api_publication_error_count = 0;
        let services = match self.service_host.take() {
            None => ServiceShutdown::NotConfigured,
            Some(mut host) => {
                let outcome = if Handle::try_current().is_ok() {
                    ServiceShutdown::Unconfirmed(
                        "Cannot synchronously stop owned services from another runtime".into(),
                    )
                } else if let Some(runtime) = self.runtime.as_ref() {
                    match runtime.block_on(async {
                        tokio::time::timeout(budget, host.shutdown_checked()).await
                    }) {
                        Ok(Ok(r)) => {
                            api_publication_error_count = r.api_publication_errors.len();
                            if r.safe_to_drain_engine() {
                                ServiceShutdown::Verified
                            } else {
                                ServiceShutdown::Unconfirmed(format!("Service release not verified: {:?}", r.error))
                            }
                        },
                        Ok(Err(e)) => {
                            ServiceShutdown::Unconfirmed(format!("Service shutdown failed: {e:?}"))
                        }
                        Err(_) => ServiceShutdown::Unconfirmed("Service stop timed out".into()),
                    }
                } else {
                    ServiceShutdown::Unconfirmed("Missing service runtime".into())
                };
                drop(host);
                outcome
            }
        };
        self.service_reply = None;
        // Drain already admitted explicit actions in submission order, bounded by
        // the same shutdown budget. Never enqueue a duplicate disconnect behind
        // an unsettled prior user action or after the budget expires.
        loop {
            action_results.extend(self.poll_completions());
            if self.pending_count() == 0 || started.elapsed() >= budget {
                break;
            }
            sleep_until_budget(started, budget);
        }

        let disconnect = if matches!(services, ServiceShutdown::Unconfirmed(_)) {
            DisconnectReceipt::NotSubmitted{reason:"Service release unconfirmed; no new engine operation submitted after failed service stop.".into()}
        } else if self.pending_count() != 0 || started.elapsed() >= budget {
            DisconnectReceipt::NotSubmitted {
                reason: "Shutdown budget expired before final disconnect could be submitted."
                    .into(),
            }
        } else {
            let result = self
                .bridge
                .as_mut()
                .ok_or(DispatchError::Closed)
                .and_then(CoreBridge::request_disconnect);
            match result {
                Err(e) => DisconnectReceipt::NotSubmitted {
                    reason: e.to_string(),
                },
                Ok(id) => loop {
                    let received = self.poll_completions();
                    let outcome = received
                        .iter()
                        .find(|receipt| receipt.id == id)
                        .map(|r| r.outcome.clone());
                    action_results.extend(received);
                    if let Some(outcome) = outcome {
                        break match outcome {
                            Ok(ActionOutcome::EngineAccepted) => DisconnectReceipt::EngineAccepted {
                                id, snapshot_status: self.snapshot().connection.status,
                            },
                            Ok(ActionOutcome::PreviewRecorded) => DisconnectReceipt::NotAcknowledged {
                                id, message: "Inert preview receipt is not an engine disconnect acknowledgment.".into(),
                            },
                            Err(message) => DisconnectReceipt::NotAcknowledged { id, message },
                        };
                    }
                    if started.elapsed() >= budget {
                        break DisconnectReceipt::UnknownAfterTimeout { id };
                    }
                    sleep_until_budget(started, budget);
                },
            }
        };

        // Drop the bridge's owned worker and Engine handle, but leave runtime
        // running until the core's snapshot sender closes or the deadline hits.
        drop(self.bridge.take());
        while self.host_snapshot.has_changed().is_ok() && started.elapsed() < budget {
            sleep_until_budget(started, budget);
        }
        let host_snapshot_channel_closed = self.host_snapshot.has_changed().is_err();
        let runtime_release = release_runtime(
            self.runtime
                .take()
                .expect("owner runtime present until consuming shutdown"),
            budget.saturating_sub(started.elapsed()),
        );
        ShutdownReport {
            services,
            api_publication_error_count,
            disconnect,
            host_snapshot_channel_closed,
            runtime_release,
            action_results,
            elapsed: started.elapsed(),
        }
    }
}

fn sleep_until_budget(started: Instant, budget: Duration) {
    let remaining = budget.saturating_sub(started.elapsed());
    if !remaining.is_zero() {
        thread::sleep(POLL_INTERVAL.min(remaining));
    }
}

fn release_runtime(runtime: Runtime, remaining: Duration) -> RuntimeRelease {
    if Handle::try_current().is_ok() {
        runtime.shutdown_background();
        RuntimeRelease::BackgroundReleaseRequested
    } else {
        runtime.shutdown_timeout(remaining);
        RuntimeRelease::BoundedWaitRequested
    }
}

impl Drop for EngineSession {
    fn drop(&mut self) {
        self.stop_wake();
        drop(self.service_host.take());
        self.service_reply = None;
        // Never introduce a Disconnect/Stop/automatic retry on ordinary Drop.
        // The core owns normal internal cleanup; a disconnected physical device
        // is not guaranteed if an explicit shutdown receipt was not obtained.
        drop(self.bridge.take());
        if let Some(runtime) = self.runtime.take() {
            let started = Instant::now();
            if Handle::try_current().is_err() {
                while self.host_snapshot.has_changed().is_ok() && started.elapsed() < DROP_GRACE {
                    sleep_until_budget(started, DROP_GRACE);
                }
            }
            let _ = release_runtime(runtime, DROP_GRACE.saturating_sub(started.elapsed()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{engine::SettingsPatch, fields::Family, store::StartupDevice};

    fn await_action(session: &mut EngineSession, id: ActionId) -> ActionOutcome {
        let start = Instant::now();
        loop {
            for result in session.poll_completions() {
                if result.id == id {
                    return result.outcome.expect("core action failed");
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "action deadline elapsed"
            );
            thread::sleep(POLL_INTERVAL);
        }
    }

    #[test]
    fn temporary_session_stays_offline_and_rejects_physical_routes() {
        let mut session = EngineSession::temporary_in_memory().unwrap();
        assert_eq!(session.mode(), SessionMode::SimulatorOnly);
        assert_eq!(
            session.snapshot().connection.status,
            ConnStatus::Disconnected
        );
        assert!(matches!(
            session.dispatch(Op::Scan),
            Err(SessionError::SimulatorPhysicalAction)
        ));
        assert!(matches!(
            session.dispatch(Op::Connect {
                id: "fixture-only".into()
            }),
            Err(SessionError::SimulatorPhysicalAction)
        ));
        assert!(matches!(
            session.dispatch(Op::ConnectDiscovered { id: "fixture-only".into() }),
            Err(SessionError::SimulatorPhysicalAction)
        ));
        assert!(matches!(
            session.dispatch(Op::StartupScan),
            Err(SessionError::Bridge(
                DispatchError::AutomaticStartupForbidden
            ))
        ));
        assert!(matches!(session.dispatch(Op::StartupScanFor { expected_id: "fixture".into() }),
            Err(SessionError::Bridge(DispatchError::AutomaticStartupForbidden))));
        assert!(matches!(session.dispatch(Op::CancelAutoConnect { expected_id: "fixture".into() }),
            Err(SessionError::SimulatorPhysicalAction)));
        assert_eq!(session.pending_count(), 0);
        let report = session.shutdown(Duration::from_secs(2));
        assert!(matches!(
            report.disconnect,
            DisconnectReceipt::EngineAccepted {
                snapshot_status: ConnStatus::Disconnected,
                ..
            }
        ));
        assert!(report.host_snapshot_channel_closed);
    }

    #[test]
    fn in_memory_simulator_explicit_connect_and_ordered_shutdown() {
        let mut session = EngineSession::temporary_in_memory().unwrap();
        let id = session
            .dispatch(Op::ConnectSimulator {
                family: Family::Peak,
            })
            .unwrap();
        assert_eq!(
            await_action(&mut session, id),
            ActionOutcome::EngineAccepted
        );
        let connected = session.snapshot();
        assert_eq!(connected.connection.status, ConnStatus::Connected);
        assert!(connected.device.as_ref().is_some_and(|d| d.is_demo));
        // Settings are in-memory; no heater op is submitted in this test.
        let settings = session
            .dispatch(Op::UpdateSettings(Box::new(SettingsPatch {
                theme: Some("rune-session-fixture".into()),
                ..Default::default()
            })))
            .unwrap();
        let report = session.shutdown(Duration::from_secs(5));
        let DisconnectReceipt::EngineAccepted {
            id: final_id,
            snapshot_status,
        } = report.disconnect
        else {
            panic!("unexpected report: {report:?}")
        };
        assert_eq!(snapshot_status, ConnStatus::Disconnected);
        assert!(report.host_snapshot_channel_closed);
        assert_eq!(
            report
                .action_results
                .iter()
                .map(|r| r.id)
                .collect::<Vec<_>>(),
            vec![settings, final_id]
        );
    }

    #[test]
    fn caller_store_remembered_device_does_not_trigger_startup() {
        let mut store = Store::load_in_memory();
        store.data.settings.startup_device = Some(StartupDevice {
            id: "never-connect-fixture".into(),
            name: "Fixture".into(),
        });
        let mut session = EngineSession::from_caller_store(store).unwrap();
        assert_eq!(session.mode(), SessionMode::CallerOwnedStore);
        assert_eq!(session.initialize_remembered_startup().unwrap(), None);
        assert_eq!(session.initialize_remembered_startup().unwrap(), None);
        let id = session.dispatch(Op::DismissResult).unwrap();
        assert_eq!(
            await_action(&mut session, id),
            ActionOutcome::EngineAccepted
        );
        let snapshot = session.snapshot();
        assert_eq!(snapshot.connection.status, ConnStatus::Disconnected);
        assert!(!snapshot.scan.scanning);
        assert_eq!(
            snapshot.settings.startup_device.as_ref().unwrap().id,
            "never-connect-fixture"
        );
        assert!(matches!(
            session.dispatch(Op::StartupScan),
            Err(SessionError::Bridge(
                DispatchError::AutomaticStartupForbidden
            ))
        ));
        let report = session.shutdown(Duration::from_secs(2));
        assert!(matches!(
            report.disconnect,
            DisconnectReceipt::EngineAccepted {
                snapshot_status: ConnStatus::Disconnected,
                ..
            }
        ));
    }

    #[test]
    fn explicit_live_in_memory_remembered_startup_remains_inert() {
        let mut store = Store::load_in_memory();
        store.data.settings.startup_device = Some(StartupDevice {
            id: "never-connect-explicit-memory".into(),
            name: "Fixture".into(),
        });
        let mut session = EngineSession::from_explicit_live_store(store).unwrap();
        assert_eq!(session.initialize_remembered_startup().unwrap(), None);
        assert_eq!(session.pending_count(), 0);
        assert!(!session.snapshot().scan.scanning);
        assert_eq!(session.snapshot().connection.status, ConnStatus::Disconnected);
        let _ = session.shutdown(Duration::from_secs(2));
    }

    #[test]
    fn zero_shutdown_budget_does_not_fabricate_acknowledgment() {
        let session = EngineSession::temporary_in_memory().unwrap();
        let report = session.shutdown(Duration::ZERO);
        assert!(matches!(
            report.disconnect,
            DisconnectReceipt::NotSubmitted { .. }
        ));
        assert!(report.action_results.is_empty());
    }

    #[tokio::test]
    async fn drop_inside_other_runtime_does_not_block_drop_or_send_hidden_commands() {
        let session = EngineSession::temporary_in_memory().unwrap();
        let mut host_watch = session.host_snapshot.clone();
        drop(session);
        // Runtime release can race closure, so await the owned host's channel
        // closing. No physical device or operation was ever submitted.
        tokio::time::timeout(Duration::from_secs(2), async {
            while host_watch.changed().await.is_ok() {}
        })
        .await
        .unwrap();
    }
}
