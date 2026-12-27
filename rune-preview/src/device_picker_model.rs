//! Future physical device picker admission: pure intent mapping, no hardware calls or Store access.
//! Production UI must explicitly own caller Store and use existing validated engine transports.
use crate::engine_session::SessionMode;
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
    if s.connection.status == ConnStatus::Connecting {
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
            if s.scan.scanning {
                return Err(DeviceGate::Scanning);
            }
            if s.scan.last_scan.is_none() {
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
            if !device.is_compatible_candidate() || device.hint == "legacy" {
                return Err(DeviceGate::Unsupported);
            }
            Ok(Op::Connect { id: scanned_id })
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
            matches!(intent(mode,&s,0,DeviceChoice::Connect{scanned_id:"C".into()}),Ok(Op::Connect{id}) if id=="C")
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
}
