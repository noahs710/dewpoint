//! Explicit in-memory simulator device picker. It never scans, selects physical BLE or auto-connects.
use crate::engine_session::SessionMode;
use dewpoint_core::{
    engine::Op,
    fields::Family,
    snapshot::{ConnStatus, Snapshot},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimulatorChoice {
    ConnectPeak,
    ConnectProxy,
    Disconnect,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimulatorGate {
    NotSimulator,
    Pending,
    DeviceActive,
    NotDemo,
    Connecting,
}
/// Re-evaluated on click using the current snapshot; only explicit owned in-memory mode may request a simulator.
pub fn intent(
    mode: Option<SessionMode>,
    s: &Snapshot,
    pending: usize,
    choice: SimulatorChoice,
) -> Result<Op, SimulatorGate> {
    if mode != Some(SessionMode::SimulatorOnly) {
        return Err(SimulatorGate::NotSimulator);
    }
    if pending != 0 {
        return Err(SimulatorGate::Pending);
    }
    if s.connection.status == ConnStatus::Connecting {
        return Err(SimulatorGate::Connecting);
    }
    if s.live.heating || s.session.active || s.curve_run.is_some() {
        return Err(SimulatorGate::DeviceActive);
    }
    match choice {
        SimulatorChoice::ConnectPeak | SimulatorChoice::ConnectProxy => {
            if s.device.is_some()
                || s.carta.is_some()
                || s.connection.status == ConnStatus::Connected
            {
                return Err(SimulatorGate::DeviceActive);
            }
            Ok(Op::ConnectSimulator {
                family: if choice == SimulatorChoice::ConnectPeak {
                    Family::Peak
                } else {
                    Family::Proxy
                },
            })
        }
        SimulatorChoice::Disconnect => {
            if s.connection.status != ConnStatus::Connected
                || !s.device.as_ref().is_some_and(|d| d.is_demo)
                || s.carta.is_some()
            {
                return Err(SimulatorGate::NotDemo);
            }
            Ok(Op::Disconnect)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::DeviceInfo;
    #[test]
    fn only_explicit_owned_in_memory_can_connect() {
        let s = Snapshot::default();
        for mode in [None, Some(SessionMode::CallerOwnedStore)] {
            assert!(matches!(
                intent(mode, &s, 0, SimulatorChoice::ConnectPeak),
                Err(SimulatorGate::NotSimulator)
            ));
        }
        assert!(matches!(
            intent(
                Some(SessionMode::SimulatorOnly),
                &s,
                0,
                SimulatorChoice::ConnectProxy
            ),
            Ok(Op::ConnectSimulator {
                family: Family::Proxy
            })
        ));
    }
    #[test]
    fn physical_or_active_mock_cannot_be_disconnected() {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.device = Some(DeviceInfo {
            is_demo: false,
            ..Default::default()
        });
        assert!(matches!(
            intent(
                Some(SessionMode::SimulatorOnly),
                &s,
                0,
                SimulatorChoice::Disconnect
            ),
            Err(SimulatorGate::NotDemo)
        ));
        s.device.as_mut().unwrap().is_demo = true;
        assert!(matches!(
            intent(
                Some(SessionMode::SimulatorOnly),
                &s,
                0,
                SimulatorChoice::Disconnect
            ),
            Ok(Op::Disconnect)
        ));
        s.live.heating = true;
        assert!(matches!(
            intent(
                Some(SessionMode::SimulatorOnly),
                &s,
                0,
                SimulatorChoice::Disconnect
            ),
            Err(SimulatorGate::DeviceActive)
        ));
    }
    #[test]
    fn duplicate_and_connecting_gate() {
        let mut s = Snapshot::default();
        assert!(matches!(
            intent(
                Some(SessionMode::SimulatorOnly),
                &s,
                1,
                SimulatorChoice::ConnectPeak
            ),
            Err(SimulatorGate::Pending)
        ));
        s.connection.status = ConnStatus::Connecting;
        assert!(matches!(
            intent(
                Some(SessionMode::SimulatorOnly),
                &s,
                0,
                SimulatorChoice::ConnectPeak
            ),
            Err(SimulatorGate::Connecting)
        ));
    }
}
