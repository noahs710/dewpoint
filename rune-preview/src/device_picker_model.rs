//! Future physical device picker admission: pure intent mapping, no hardware calls or Store access.
//! Production UI must explicitly own caller Store and use existing validated engine transports.
use crate::engine_session::SessionMode;
use crate::core_bridge::{ActionEvidence, ActionId, ActionOutcome};
use dewpoint_core::{
    engine::{Op, PhysicalDeviceScope},
    snapshot::{ConnStatus, Snapshot},
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceChoice {
    Scan,
    Connect { scanned_id: String },
    Disconnect { current_id: String },
    Remember { current_id: String, enabled: bool },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceGate {
    NotCallerOwned,
    Pending,
    Scanning,
    Connecting,
    SessionActive,
    StaleIdentity,
    Unsupported,
    NoScan,
}
fn active(s: &Snapshot) -> bool {
    s.live.heating || s.live.state.is_heating() || s.session.active || s.curve_run.is_some()
}
pub fn intent(
    mode: Option<SessionMode>,
    s: &Snapshot,
    pending: usize,
    choice: DeviceChoice,
) -> Result<Op, DeviceGate> {
    if mode != Some(SessionMode::CallerOwnedStore) {
        return Err(DeviceGate::NotCallerOwned);
    }
    if pending != 0 {
        return Err(DeviceGate::Pending);
    }
    // A remembered-device search may report Connecting before a physical
    // connection attempt begins. An explicit current discovered row may replace
    // that search, but never interrupt an actual transport handshake.
    let choosing_during_auto_scan = matches!(&choice, DeviceChoice::Connect { .. })
        && s.scan.scanning && s.scan.auto_connecting;
    if s.connection.status == ConnStatus::Connecting && !choosing_during_auto_scan {
        return Err(DeviceGate::Connecting);
    }
    match choice {
        DeviceChoice::Scan => {
            if s.scan.scanning {
                return Err(DeviceGate::Scanning);
            }
            if active(s) {
                return Err(DeviceGate::SessionActive);
            }
            Ok(Op::Scan)
        }
        DeviceChoice::Connect { scanned_id } => {
            if active(s) {
                return Err(DeviceGate::SessionActive);
            }
            // The engine clears its row list on every scan start and publishes
            // current-generation discovery results incrementally. A discovered
            // row is actionable before ScanDone; never require the previous
            // scan's completion timestamp to authorize a current streamed row.
            if s.scan.error.is_some() || !s.scan.bluetooth_on || (!s.scan.scanning && s.scan.last_scan.is_none()) {
                return Err(DeviceGate::NoScan);
            }
            if scanned_id.is_empty()
                || s.connection.device_id.as_ref() == Some(&scanned_id)
                    && s.connection.status == ConnStatus::Connected
            {
                return Err(DeviceGate::StaleIdentity);
            }
            let mut matches = s.scan.devices.iter().filter(|d| d.id == scanned_id);
            let Some(device) = matches.next() else {
                return Err(DeviceGate::StaleIdentity);
            };
            if matches.next().is_some() {
                return Err(DeviceGate::StaleIdentity);
            }
            if !device.candidate_support().can_attempt_connection() {
                return Err(DeviceGate::Unsupported);
            }
            // Picker-originated IDs must be revalidated by the serialized core even
            // if ScanDone wins the race between UI admission and execution.
            Ok(Op::ConnectDiscovered { id: scanned_id })
        }
        DeviceChoice::Disconnect { current_id } => {
            if current_id.is_empty() || s.connection.device_id.as_ref() != Some(&current_id) {
                return Err(DeviceGate::StaleIdentity);
            }
            if s.connection.status != ConnStatus::Connected
                && s.connection.status != ConnStatus::Error
            {
                return Err(DeviceGate::StaleIdentity);
            }
            Ok(Op::Disconnect)
        }
        DeviceChoice::Remember {
            current_id,
            enabled,
        } => {
            if s.connection.status != ConnStatus::Connected
                || current_id.is_empty()
                || s.connection.device_id.as_ref() != Some(&current_id)
                || !s.device.as_ref().is_some_and(|d| !d.is_demo)
                || s.carta.is_some()
            {
                return Err(DeviceGate::StaleIdentity);
            }
            Ok(Op::RememberDevice(enabled))
        }
    }
}
/// Cancellation only applies to the exact remembered-device scan intent. It
/// does not cancel a manual scan, an active transport connect, or another
/// device's newly chosen startup preference.
pub fn can_cancel_auto_connect(
    mode: Option<SessionMode>, s: &Snapshot, pending: usize, expected_id: &str,
) -> bool {
    mode == Some(SessionMode::CallerOwnedStore)
        && pending == 0
        && s.scan.auto_connecting
        && !active(s)
        && !expected_id.is_empty()
        && s.settings.startup_device.as_ref().is_some_and(|d| d.id == expected_id)
}

/// Whether the picker should begin scanning automatically when it opens.
pub fn should_auto_scan(
    mode: Option<SessionMode>,
    s: &Snapshot,
    pending: usize,
) -> bool {
    mode == Some(SessionMode::CallerOwnedStore)
        && pending == 0
        && !s.scan.scanning
        && !active(s)
        && s.connection.status != ConnStatus::Connecting
}

/// Whether the picker should close after a connection completes.
#[cfg(test)]
pub fn should_auto_close_picker(previous_connected: bool, s: &Snapshot) -> bool {
    !previous_connected && s.connection.status == ConnStatus::Connected
}

#[cfg(test)]
pub fn picker_should_auto_close(previous: &Snapshot, current: &Snapshot) -> bool {
    previous.connection.status != ConnStatus::Connected
        && current.connection.status == ConnStatus::Connected
}

/// Whether to show the remember-device prompt for the currently connected device.
pub fn remember_prompt_condition(s: &Snapshot) -> bool {
    if s.connection.status != ConnStatus::Connected || s.live.updated_ms == 0
        || s.scan.scanning || s.live.stale || active(s)
        || !matches!(s.live.state, dewpoint_core::fields::OpState::Idle | dewpoint_core::fields::OpState::TempSelect)
    {
        return false;
    }
    let Some(current_id) = &s.connection.device_id else {
        return false;
    };
    if !s.device.as_ref().is_some_and(|d| !d.is_demo) {
        return false;
    }
    if s.carta.is_some() {
        return false;
    }
    let preselected = s
        .settings
        .startup_device
        .as_ref()
        .is_some_and(|d| d.id == *current_id);
    if preselected {
        return false;
    }
    if PhysicalDeviceScope::from_snapshot(s).is_none() { return false; }
    let serial = &s.device.as_ref().expect("scope verified device").serial;
    s.settings.last_device_serial.as_deref() != Some(serial.as_str())
        && !s.settings.remember_decided_serials.contains(serial)
}

/// A session-only "Not now" decision, keyed by verified stable device
/// identity rather than a transient connection epoch. Never used to admit
/// any device operation or change persisted startup settings.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RememberDecline {
    serial: String,
    family: dewpoint_core::fields::Family,
}
impl RememberDecline {
    fn from_snapshot(snapshot: &Snapshot) -> Option<Self> {
        PhysicalDeviceScope::from_snapshot(snapshot)?;
        let device = snapshot.device.as_ref()?;
        Some(Self { serial: device.serial.clone(), family: device.family })
    }
}

/// One pre-connect preference, attached to the exact scanned ID. CARTA remains
/// monitoring-only and does not enter the Puffco remember-write route.
#[derive(Debug, Default)]
pub struct RememberFlow {
    prechoice: Option<(String, bool)>,
    pending: Option<RememberPending>,
    session_declines: Vec<RememberDecline>,
}

#[derive(Debug)]
enum RememberPending {
    Connect { action: ActionId, id: String, enabled: bool },
    Observed { scope: PhysicalDeviceScope, enabled: bool },
    Write { action: ActionId, scope: PhysicalDeviceScope },
}

impl RememberFlow {
    /// Honor a rendered, explicit decline in this process immediately, even
    /// if its scoped persistence later fails during disconnect/reconnect.
    /// A stale click cannot record a decision against a different device.
    pub fn record_decline(&mut self, expected: &PhysicalDeviceScope, snapshot: &Snapshot) -> bool {
        if !expected.matches_snapshot(snapshot) { return false; }
        let Some(identity) = RememberDecline::from_snapshot(snapshot) else { return false; };
        if !self.session_declines.contains(&identity) {
            self.session_declines.push(identity);
        }
        true
    }

    pub fn can_preselect(mode: Option<SessionMode>, s: &Snapshot, pending: usize, id: &str) -> bool {
        intent(mode, s, pending, DeviceChoice::Connect { scanned_id: id.into() }).is_ok()
            && s.scan.devices.iter().any(|d| d.id == id && d.candidate_support().is_puffco_candidate())
    }
    pub fn checked(&self, id: &str) -> bool {
        self.prechoice.as_ref().is_some_and(|(selected, enabled)| selected == id && *enabled)
    }
    pub fn toggle(&mut self, mode: Option<SessionMode>, s: &Snapshot, pending: usize, id: String) {
        if Self::can_preselect(mode, s, pending, &id) {
            let enabled = !self.checked(&id);
            self.prechoice = Some((id, enabled));
        }
    }
    pub fn clear_prechoice(&mut self) {
        self.prechoice = None;
    }
    pub fn begin_connect(&mut self, id: &str, action: ActionId) {
        self.pending = self.prechoice.take().filter(|(selected, _)| selected == id)
            .map(|(id, enabled)| RememberPending::Connect { action, id, enabled });
    }
    pub fn finish(&mut self, evidence: &ActionEvidence, current: &Snapshot) {
        let Some(pending) = self.pending.take() else { return };
        self.pending = match pending {
            RememberPending::Connect { action, id, enabled } if action == evidence.result.id => {
                if evidence.result.outcome != Ok(ActionOutcome::EngineAccepted) { return; }
                let observed = evidence.snapshot_after_ack.as_deref()
                    .filter(|s| s.connection.device_id.as_deref() == Some(id.as_str()))
                    .and_then(PhysicalDeviceScope::from_snapshot)
                    .filter(|scope| scope.matches_snapshot(current));
                if let Some(scope) = observed.as_ref() {
                    if !enabled { self.record_decline(scope, current); }
                }
                observed.map(|scope| RememberPending::Observed { scope, enabled })
            }
            RememberPending::Write { action, .. } if action == evidence.result.id => None,
            other => Some(other),
        };
    }
    pub fn holds_prompt(&self, current: &Snapshot) -> bool {
        if RememberDecline::from_snapshot(current)
            .is_some_and(|identity| self.session_declines.contains(&identity)) {
            return true;
        }
        match &self.pending {
            Some(RememberPending::Connect { id, .. }) =>
                current.connection.device_id.as_deref() == Some(id.as_str()),
            Some(RememberPending::Observed { scope, .. } | RememberPending::Write { scope, .. }) =>
                scope.matches_snapshot(current),
            None => false,
        }
    }
    pub fn ready(&mut self, mode: Option<SessionMode>, s: &Snapshot, pending: usize)
        -> Option<(PhysicalDeviceScope, bool)>
    {
        let Some(RememberPending::Observed { scope, enabled }) = &self.pending else { return None };
        if !scope.matches_snapshot(s) {
            self.pending = None;
            return None;
        }
        if s.live.updated_ms == 0 { return None; }
        let id = s.connection.device_id.clone()?;
        let choice = DeviceChoice::Remember { current_id: id, enabled: *enabled };
        recheck_current_device(scope, mode, s, pending, choice).ok()?;
        Some((scope.clone(), *enabled))
    }
    pub fn begin_write(&mut self, action: ActionId, scope: PhysicalDeviceScope) {
        self.pending = Some(RememberPending::Write { action, scope });
    }
    pub fn clear_pending(&mut self) {
        self.pending = None;
    }
}

/// Render-time current-device capture and click-time re-check. Scope additionally
/// reaches serialized Host. CARTA and demo have no physical scope and are not admitted here.
pub fn capture_current_device(
    mode: Option<SessionMode>,
    s: &Snapshot,
    pending: usize,
    choice: DeviceChoice,
) -> Result<PhysicalDeviceScope, DeviceGate> {
    match &choice {
        DeviceChoice::Disconnect { .. } => {}
        DeviceChoice::Remember { .. } => {
            if active(s) || s.live.stale || s.live.state == dewpoint_core::fields::OpState::Unknown
            {
                return Err(DeviceGate::SessionActive);
            }
            if s.scan.scanning {
                return Err(DeviceGate::Scanning);
            }
        }
        _ => return Err(DeviceGate::Unsupported),
    }
    let _ = intent(mode, s, pending, choice)?;
    PhysicalDeviceScope::from_snapshot(s).ok_or(DeviceGate::StaleIdentity)
}
pub fn recheck_current_device(
    expected: &PhysicalDeviceScope,
    mode: Option<SessionMode>,
    s: &Snapshot,
    pending: usize,
    choice: DeviceChoice,
) -> Result<Op, DeviceGate> {
    let actual = capture_current_device(mode, s, pending, choice.clone())?;
    if &actual != expected {
        return Err(DeviceGate::StaleIdentity);
    }
    intent(mode, s, pending, choice)
}
#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::{ble::ScannedDevice, snapshot::DeviceInfo};
    fn dev(id: &str, hint: &str, puffco: bool) -> ScannedDevice {
        ScannedDevice {
            id: id.into(),
            name: "Fixture".into(),
            address: String::new(),
            rssi: None,
            is_puffco: puffco,
            hint: hint.into(),
            model_label: None,
            services: vec![],
        }
    }
    #[test]
    fn scoped_current_actions_reject_reconnect_and_demo_and_distinguish_idle() {
        use dewpoint_core::fields::{Family, OpState};
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("same".into());
        s.device = Some(DeviceInfo {
            serial: "fixture".into(),
            family: Family::Peak,
            is_demo: false,
            ..Default::default()
        });
        s.live.temp_display_epoch = Some(1);
        s.live.state = OpState::Idle;
        s.live.stale = false;
        let disconnect = DeviceChoice::Disconnect {
            current_id: "same".into(),
        };
        let remember = DeviceChoice::Remember {
            current_id: "same".into(),
            enabled: true,
        };
        let scope = capture_current_device(mode, &s, 0, disconnect.clone()).unwrap();
        assert!(matches!(
            recheck_current_device(&scope, mode, &s, 0, remember.clone()),
            Ok(Op::RememberDevice(true))
        ));
        s.live.stale = true;
        s.session.active = true;
        assert!(matches!(
            recheck_current_device(&scope, mode, &s, 0, disconnect.clone()),
            Ok(Op::Disconnect)
        ));
        assert!(recheck_current_device(&scope, mode, &s, 0, remember).is_err());
        s.live.temp_display_epoch = Some(2);
        assert!(recheck_current_device(&scope, mode, &s, 0, disconnect.clone()).is_err());
        s.device.as_mut().unwrap().is_demo = true;
        assert!(capture_current_device(mode, &s, 0, disconnect.clone()).is_err());
        assert!(capture_current_device(None, &s, 0, disconnect).is_err());
    }
    #[test]
    fn mode_and_exact_scan_identity_gate() {
        let mut s = Snapshot::default();
        s.scan.last_scan = Some("fixture".into());
        s.scan.bluetooth_on = true;
        s.scan.devices = vec![
            dev("P", "lorax", true),
            dev("C", "carta", false),
            dev("other", "ble", false),
            dev("old", "legacy", true),
        ];
        for choice in [None, Some(SessionMode::SimulatorOnly)] {
            assert!(matches!(
                intent(choice, &s, 0, DeviceChoice::Scan),
                Err(DeviceGate::NotCallerOwned)
            ));
        }
        let mode = Some(SessionMode::CallerOwnedStore);
        assert!(
            matches!(intent(mode,&s,0,DeviceChoice::Connect{scanned_id:"C".into()}),Ok(Op::ConnectDiscovered{id}) if id=="C")
        );
        assert!(matches!(
            intent(
                mode,
                &s,
                0,
                DeviceChoice::Connect {
                    scanned_id: "other".into()
                }
            ),
            Err(DeviceGate::Unsupported)
        ));
        assert!(matches!(
            intent(
                mode,
                &s,
                0,
                DeviceChoice::Connect {
                    scanned_id: "old".into()
                }
            ),
            Err(DeviceGate::Unsupported)
        ));
        s.scan.devices.push(dev("P", "lorax", true));
        assert!(matches!(
            intent(
                mode,
                &s,
                0,
                DeviceChoice::Connect {
                    scanned_id: "P".into()
                }
            ),
            Err(DeviceGate::StaleIdentity)
        ));
    }
    #[test]
    fn streamed_discovery_admits_exact_row_before_scan_finishes() {
        let mode=Some(SessionMode::CallerOwnedStore);
        let mut s=Snapshot::default();
        s.scan.scanning=true;
        s.scan.bluetooth_on=true;
        let connect=|id:&str| DeviceChoice::Connect { scanned_id:id.into() };
        assert_eq!(s.scan.last_scan,None);
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::StaleIdentity)));
        s.scan.devices=vec![dev("A","lorax",true),dev("C","carta",false),dev("U","ble",false)];
        for id in ["A","C"] {
            assert!(matches!(intent(mode,&s,0,connect(id)),Ok(Op::ConnectDiscovered{id:got}) if got==id));
        }
        assert!(RememberFlow::can_preselect(mode,&s,0,"A"));
        assert!(!RememberFlow::can_preselect(mode,&s,0,"C"));
        assert!(matches!(intent(mode,&s,0,connect("U")),Err(DeviceGate::Unsupported)));
        assert!(matches!(intent(mode,&s,0,DeviceChoice::Scan),Err(DeviceGate::Scanning)));
        assert!(matches!(intent(mode,&s,1,connect("A")),Err(DeviceGate::Pending)));
        assert!(matches!(intent(None,&s,0,connect("A")),Err(DeviceGate::NotCallerOwned)));
        s.scan.devices.push(dev("A","lorax",true));
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::StaleIdentity)));
        s.scan.devices.pop();
        s.scan.error=Some("adapter failed".into());
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::NoScan)));
        s.scan.error=None; s.scan.bluetooth_on=false;
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::NoScan)));
        s.scan.bluetooth_on=true;
        s.session.active=true;
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::SessionActive)));
        s.session.active=false;
        s.connection.status=ConnStatus::Connecting;
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::Connecting)));
        s.scan.auto_connecting=true;
        assert!(matches!(intent(mode,&s,0,connect("A")),Ok(Op::ConnectDiscovered{id}) if id=="A"));
        assert!(matches!(intent(mode,&s,0,DeviceChoice::Scan),Err(DeviceGate::Connecting)));
        s.connection.status=ConnStatus::Disconnected;
        s.scan.auto_connecting=false;
        s.scan.scanning=false;
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::NoScan)));
        s.scan.last_scan=Some("prior scan complete".into());
        s.scan.devices.clear();
        s.scan.scanning=true;
        assert!(matches!(intent(mode,&s,0,connect("A")),Err(DeviceGate::StaleIdentity)));
    }
    #[test]
    fn rendered_choice_is_rechecked_against_latest_scan_before_dispatch() {
        let mode=Some(SessionMode::CallerOwnedStore);
        let mut rendered=Snapshot::default();
        rendered.scan.scanning=true;
        rendered.scan.bluetooth_on=true;
        rendered.scan.devices=vec![dev("selected","lorax",true)];
        let choice=DeviceChoice::Connect{ scanned_id:"selected".into() };
        assert!(matches!(intent(mode,&rendered,0,choice.clone()),Ok(Op::ConnectDiscovered{id}) if id=="selected"));
        let mut latest=rendered.clone();
        latest.scan.scanning=false;
        latest.scan.last_scan=Some("complete".into());
        assert!(matches!(intent(mode,&latest,0,choice.clone()),Ok(Op::ConnectDiscovered{id}) if id=="selected"));
        latest.scan.devices.clear();
        assert!(matches!(intent(mode,&latest,0,choice.clone()),Err(DeviceGate::StaleIdentity)));
        latest.scan.devices=vec![dev("selected","legacy",true)];
        assert!(matches!(intent(mode,&latest,0,choice.clone()),Err(DeviceGate::Unsupported)));
        latest.scan.devices=rendered.scan.devices.clone();
        latest.scan.bluetooth_on=false;
        assert!(matches!(intent(mode,&latest,0,choice.clone()),Err(DeviceGate::NoScan)));
        latest.scan.bluetooth_on=true;
        let mut flow=RememberFlow::default();
        flow.toggle(mode,&rendered,0,"selected".into());
        assert!(flow.checked("selected"));
        let admitted=intent(mode,&latest,0,choice).unwrap();
        let Op::ConnectDiscovered{id}=admitted else {panic!("picker fell back to unscoped direct connection")};
        flow.begin_connect(&id,ActionId(41));
        // Simulate the serialized host finding an obsolete row after the UI click.
        let rejected=ActionEvidence {
            result:crate::core_bridge::ActionResult {id:ActionId(41),outcome:Err("selected device changed".into())},
            snapshot_after_ack:None,session_observation:None,device_action:None,command_ack:None,
        };
        flow.finish(&rejected,&latest);
        assert!(flow.pending.is_none());
        assert!(flow.ready(mode,&latest,0).is_none());
        assert!(!flow.checked("selected"),"a rejected connection cannot replay remember consent");
    }
    #[test]
    fn remembered_device_requires_real_puffco_identity_not_demo() {
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("A".into());
        s.device = Some(DeviceInfo {
            is_demo: true,
            ..Default::default()
        });
        let remember = DeviceChoice::Remember {
            current_id: "A".into(),
            enabled: true,
        };
        assert!(matches!(
            intent(mode, &s, 0, remember.clone()),
            Err(DeviceGate::StaleIdentity)
        ));
        s.device.as_mut().unwrap().is_demo = false;
        assert!(matches!(
            intent(mode, &s, 0, remember),
            Ok(Op::RememberDevice(true))
        ));
        assert!(matches!(
            intent(
                mode,
                &s,
                1,
                DeviceChoice::Remember {
                    current_id: "A".into(),
                    enabled: false
                }
            ),
            Err(DeviceGate::Pending)
        ));
    }
    #[test]
    fn stale_current_identity_and_session_switch_rejected() {
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("A".into());
        s.device = Some(DeviceInfo::default());
        s.session.active = true;
        assert!(matches!(
            intent(
                mode,
                &s,
                0,
                DeviceChoice::Connect {
                    scanned_id: "B".into()
                }
            ),
            Err(DeviceGate::SessionActive)
        ));
        assert!(matches!(
            intent(
                mode,
                &s,
                0,
                DeviceChoice::Disconnect {
                    current_id: "B".into()
                }
            ),
            Err(DeviceGate::StaleIdentity)
        ));
        assert!(matches!(
            intent(
                mode,
                &s,
                0,
                DeviceChoice::Disconnect {
                    current_id: "A".into()
                }
            ),
            Ok(Op::Disconnect)
        ));
    }

    #[test]
    fn auto_scan_trigger_and_auto_close_and_remember_popup() {
        use dewpoint_core::snapshot::DeviceInfo;
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut s = Snapshot::default();
        assert!(should_auto_scan(mode, &s, 0));
        assert!(!should_auto_scan(mode, &s, 1));
        assert!(!should_auto_scan(None, &s, 0));
        s.scan.scanning = true;
        assert!(!should_auto_scan(mode, &s, 0));

        let mut prev = Snapshot::default();
        let mut cur = Snapshot::default();
        cur.connection.status = ConnStatus::Connected;
        assert!(picker_should_auto_close(&prev, &cur));
        assert!(should_auto_close_picker(false, &cur));
        prev.connection.status = ConnStatus::Connected;
        assert!(!picker_should_auto_close(&prev, &cur));

        // remember popup condition
        cur.connection.device_id = Some("dev".into());
        cur.device = Some(DeviceInfo { is_demo: false, serial: "serial-1".into(), ..Default::default() });
        cur.live.temp_display_epoch = Some(1);
        cur.live.updated_ms = 1;
        cur.live.state = dewpoint_core::fields::OpState::Idle;
        assert!(remember_prompt_condition(&cur));
        cur.settings.startup_device = Some(dewpoint_core::store::StartupDevice { id: "dev".into(), name: "dev".into() });
        assert!(!remember_prompt_condition(&cur));
        cur.settings.startup_device = None;
        cur.settings.last_device_serial = Some("serial-1".into());
        assert!(!remember_prompt_condition(&cur));
    }

    #[test]
    fn auto_connect_cancel_is_scoped_to_remembered_scan_not_transport() {
        let mut s = Snapshot::default();
        s.settings.startup_device = Some(dewpoint_core::store::StartupDevice { id: "A".into(), name: "fixture".into() });
        let mode = Some(SessionMode::CallerOwnedStore);
        assert!(!can_cancel_auto_connect(mode, &s, 0, "A"));
        s.scan.auto_connecting = true;
        assert!(can_cancel_auto_connect(mode, &s, 0, "A"));
        assert!(!can_cancel_auto_connect(None, &s, 0, "A"));
        assert!(!can_cancel_auto_connect(mode, &s, 1, "A"));
        assert!(!can_cancel_auto_connect(mode, &s, 0, "B"));
        s.live.heating = true;
        assert!(!can_cancel_auto_connect(mode, &s, 0, "A"));
        s.live.heating = false;
        s.scan.auto_connecting = false;
        s.connection.status = ConnStatus::Connecting;
        assert!(!can_cancel_auto_connect(mode, &s, 0, "A"));
        s.connection.status = ConnStatus::Disconnected;
        s.scan.auto_connecting = true;
        s.settings.startup_device = Some(dewpoint_core::store::StartupDevice { id: "B".into(), name: "new fixture".into() });
        assert!(!can_cancel_auto_connect(mode, &s, 0, "A"));
    }

    #[test]
    fn explicit_not_now_survives_failed_scoped_save_and_same_device_reconnect() {
        let mut first = Snapshot::default();
        first.connection.status = ConnStatus::Connected;
        first.connection.device_id = Some("fixture-A".into());
        first.device = Some(DeviceInfo { serial: "serial-A".into(), ..Default::default() });
        first.live.temp_display_epoch = Some(1);
        first.live.updated_ms = 1;
        first.live.stale = false;
        first.live.state = dewpoint_core::fields::OpState::Idle;
        let scope = PhysicalDeviceScope::from_snapshot(&first).unwrap();
        let mut flow = RememberFlow::default();
        assert!(remember_prompt_condition(&first));
        assert!(flow.record_decline(&scope, &first));
        flow.begin_write(ActionId(7), scope.clone());

        let mut reconnected = first.clone();
        reconnected.live.temp_display_epoch = Some(2);
        let failure = ActionEvidence {
            result: crate::core_bridge::ActionResult {
                id: ActionId(7), outcome: Err("connection changed before save".into()),
            },
            snapshot_after_ack: None,
            session_observation: None,
            device_action: None,
            command_ack: None,
        };
        flow.finish(&failure, &reconnected);
        assert!(remember_prompt_condition(&reconnected), "disk was not updated");
        assert!(flow.holds_prompt(&reconnected), "explicit decline survives reconnect locally");
        assert!(flow.ready(Some(SessionMode::CallerOwnedStore), &reconnected, 0).is_none(),
            "the old write must never replay on the new epoch");
        assert!(reconnected.settings.startup_device.is_none());
        assert!(reconnected.settings.remember_decided_serials.is_empty());

        let mut other = reconnected.clone();
        other.device.as_mut().unwrap().serial = "serial-B".into();
        assert!(!flow.record_decline(&scope, &other), "stale click is not for another device");
        assert!(!flow.holds_prompt(&other), "a different device still has its first-use choice");
        let new_process = RememberFlow::default();
        assert!(!new_process.holds_prompt(&reconnected), "failed save was not claimed persistent");
    }

    #[test]
    fn preconnect_remember_waits_for_exact_success_and_fresh_same_epoch() {
        use std::sync::Arc;
        let mode = Some(SessionMode::CallerOwnedStore);
        let mut scan = Snapshot::default();
        scan.scan.last_scan = Some("fixture".into());
        scan.scan.bluetooth_on = true;
        scan.scan.devices = vec![dev("A", "peak", true), dev("B", "proxy", true), dev("C", "carta", false)];
        let mut flow = RememberFlow::default();
        assert!(!RememberFlow::can_preselect(mode, &scan, 0, "C"));
        flow.toggle(mode, &scan, 0, "A".into());
        assert!(flow.checked("A"));
        flow.begin_connect("B", ActionId(1));
        let mut s = scan.clone();
        s.connection.status = ConnStatus::Connected;
        s.connection.device_id = Some("B".into());
        s.device = Some(DeviceInfo { serial: "B-serial".into(), ..Default::default() });
        s.live.temp_display_epoch = Some(7);
        s.live.updated_ms = 1;
        s.live.state = dewpoint_core::fields::OpState::Idle;
        s.live.stale = false;
        let accepted = |id, snapshot: &Snapshot| ActionEvidence {
            result: crate::core_bridge::ActionResult { id: ActionId(id), outcome: Ok(ActionOutcome::EngineAccepted) },
            snapshot_after_ack: Some(Arc::new(snapshot.clone())),
            session_observation: None,
            device_action: None,
            command_ack: None,
        };
        flow.finish(&accepted(1, &s), &s);
        assert!(flow.ready(mode, &s, 0).is_none(), "A's choice cannot follow B");
        assert!(!flow.holds_prompt(&s));
        flow.toggle(mode, &scan, 0, "B".into());
        flow.begin_connect("B", ActionId(2));
        assert!(flow.holds_prompt(&s));
        let mut not_fresh = s.clone();
        not_fresh.live.stale = true;
        flow.finish(&accepted(2, &not_fresh), &not_fresh);
        assert!(flow.ready(mode, &not_fresh, 0).is_none());
        assert!(flow.ready(mode, &s, 1).is_none(), "another action is pending");
        let (scope, enabled) = flow.ready(mode, &s, 0).expect("verified post-connect device");
        assert!(enabled);
        flow.begin_write(ActionId(3), scope);
        assert!(flow.holds_prompt(&s));
        let failure = ActionEvidence {
            result: crate::core_bridge::ActionResult { id: ActionId(3), outcome: Err("fixture failure".into()) },
            snapshot_after_ack: None,
            session_observation: None,
            device_action: None,
            command_ack: None,
        };
        flow.finish(&failure, &s);
        assert!(!flow.holds_prompt(&s));
        assert!(remember_prompt_condition(&s));
        s.settings.remember_decided_serials.insert("B-serial".into());
        assert!(!remember_prompt_condition(&s), "a prior decision survives switching devices");
        flow.toggle(mode, &scan, 0, "B".into());
        flow.begin_connect("B", ActionId(4));
        let mut reconnected = s.clone();
        reconnected.live.temp_display_epoch = Some(8);
        flow.finish(&accepted(4, &s), &reconnected);
        assert!(flow.ready(mode, &reconnected, 0).is_none(), "different epoch must not inherit");
    }
}
