//! Intent admission for explicit temporary simulator UI. No production Store or physical BLE.
use crate::{State, engine_session::SessionMode};
use dewpoint_core::{engine::Op, fields::Family, snapshot::ConnStatus};

impl State {
    pub(crate) fn is_simulator_owner(&self) -> bool {
        self.bridge.owned_mode() == Some(SessionMode::SimulatorOnly) && !self.bridge.is_closed()
    }
    pub(crate) fn can_simulator_device_control(&self) -> bool {
        let s = self.bridge.snapshot();
        self.is_simulator_owner()
            && self.bridge.pending_count() == 0
            && s.connection.status == ConnStatus::Connected
            && s.device.as_ref().is_some_and(|d| d.is_demo)
            && s.carta.is_none()
            && !s.scan.scanning
            && !s.session.active
    }
    pub(crate) fn request_connect_simulator(&mut self, family: Family) {
        let snap = self.bridge.snapshot();
        if !self.is_simulator_owner()
            || self.bridge.pending_count() != 0
            || snap.connection.status != ConnStatus::Disconnected
            || snap.device.is_some()
            || snap.carta.is_some()
            || !matches!(family, Family::Peak | Family::Proxy)
        {
            return;
        }
        if let Err(e) = self.submit_preview_or_attached(Op::ConnectSimulator { family }) {
            self.action_note = Some(format!("Simulator connect was not admitted: {e}"));
        }
    }
    pub(crate) fn request_disconnect_simulator(&mut self) {
        let snap = self.bridge.snapshot();
        if !self.is_simulator_owner()
            || self.bridge.pending_count() != 0
            || !snap.device.as_ref().is_some_and(|d| d.is_demo)
            || snap.carta.is_some()
        {
            return;
        }
        if let Err(e) = self.submit_preview_or_attached(Op::Disconnect) {
            self.action_note = Some(format!("Simulator disconnect was not admitted: {e}"));
        }
    }
    pub(crate) fn request_profile_select(&mut self, slot: u8) {
        if !self.can_simulator_device_control() {
            return;
        }
        match self
            .profile_model
            .request_select(&self.bridge.snapshot(), slot)
        {
            Ok(op) => {
                if let Err(e) = self.submit_preview_or_attached(op) {
                    self.action_note = Some(e.to_string());
                }
            }
            Err(e) => self.action_note = Some(format!("Profile selection unavailable: {e:?}")),
        }
    }
    pub(crate) fn request_profile_save(&mut self, slot: u8) {
        if !self.can_simulator_device_control() {
            return;
        }
        let snap = self.bridge.snapshot();
        if !self
            .profile_text
            .permit_save(&self.profile_model, &snap, slot)
        {
            self.action_note = Some("Profile text/draft has not passed validation.".into());
            return;
        }
        let (token, op) = match self.profile_model.request_save(&snap, slot) {
            Ok(req) => req,
            Err(e) => {
                self.action_note = Some(format!("Profile save unavailable: {e:?}"));
                return;
            }
        };
        let id = match self.bridge.dispatch(op.clone()) {
            Ok(id) => id,
            Err(e) => {
                let _ = self
                    .profile_model
                    .complete_save(token, Err(e.to_string()), &snap);
                self.action_note = Some(e.to_string());
                return;
            }
        };
        if let Err(e) = self.action_tracker.profile(id, token, &op) {
            let _ = self.profile_model.complete_save(
                token,
                Err(format!("Untracked profile action: {e:?}")),
                &snap,
            );
            self.action_note = Some(
                "Profile request admitted but tracking failed; verify simulator state.".into(),
            );
            return;
        }
        self.action_note = None;
        self.last_tracked = None;
        self.last_action = None;
        self.refresh();
    }
    pub(crate) fn request_simulator_lighting(&mut self, op: Op) {
        if !self.can_simulator_device_control()
            || !matches!(
                &op,
                Op::LanternSelect { .. }
                    | Op::LanternStart { .. }
                    | Op::LanternStartWith { .. }
                    | Op::LanternStop
                    | Op::SetLedParams { .. }
                    | Op::SetBrightness { .. }
                    | Op::SetStealth { .. }
                    | Op::SetAutoSessionLed { .. }
                    | Op::SetLedSchedule { .. }
                    | Op::RunLedShow { .. }
                    | Op::StopLedShow
                    | Op::SaveLedShow { .. }
                    | Op::DeleteLedShow { .. }
            )
        {
            return;
        }
        if let Err(e) = self.submit_preview_or_attached(op) {
            self.action_note = Some(e.to_string());
        }
    }
}

/// The explicit simulator flag cannot coexist with snapshots, scenes, replay scripts,
/// or any other command-line arguments that might replace the owner-backed state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchMode {
    Preview,
    NativeAlphaPreview,
    SimulatorMemory,
    CallerOwnedLive,
}
pub fn launch_mode(args: &[String], default_live: bool) -> Result<LaunchMode, &'static str> {
    if args.is_empty() && default_live {
        return Ok(LaunchMode::CallerOwnedLive);
    }
    if args.iter().any(|a| a == "--preview") {
        return if args.len() == 1 {
            Ok(LaunchMode::Preview)
        } else {
            Err("--preview must be used alone")
        };
    }
    let simulator = args.iter().any(|a| a == "--simulator-memory");
    let live = args.iter().any(|a| a == "--live");
    if args.iter().any(|a| a == "--native-alpha-preview") {
        return if args.len() == 1 {
            Ok(LaunchMode::NativeAlphaPreview)
        } else {
            Err("--native-alpha-preview must be used alone")
        };
    }
    match (simulator, live, args.len()) {
        (false, false, _) => Ok(LaunchMode::Preview),
        (true, false, 1) => Ok(LaunchMode::SimulatorMemory),
        (false, true, 1) => Ok(LaunchMode::CallerOwnedLive),
        _ => Err(
            "--simulator-memory or --live must be used alone and cannot be combined with other flags.",
        ),
    }
}
#[cfg(test)]
pub fn simulator_flag(args: &[String]) -> Result<bool, &'static str> {
    launch_mode(args, false).map(|m| m == LaunchMode::SimulatorMemory)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_simulator_flag_parser() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(simulator_flag(&args(&[])), Ok(false));
        assert_eq!(simulator_flag(&args(&["--snap", "a.png"])), Ok(false));
        assert_eq!(simulator_flag(&args(&["--simulator-memory"])), Ok(true));
        assert!(
            simulator_flag(&args(&[
                "--simulator-memory",
                "--scene",
                "fixture-dashboard"
            ]))
            .is_err()
        );
        assert!(simulator_flag(&args(&["--simulator-memory", "--simulator-memory"])).is_err());
        assert_eq!(
            launch_mode(&args(&["--live"]), false),
            Ok(LaunchMode::CallerOwnedLive)
        );
        assert!(launch_mode(&args(&["--live", "--snap", "a.png"]), false).is_err());
        assert!(launch_mode(&args(&["--simulator-memory", "--live"]), false).is_err());
        assert_eq!(
            launch_mode(&args(&["--native-alpha-preview"]), false),
            Ok(LaunchMode::NativeAlphaPreview)
        );
        assert!(launch_mode(&args(&["--native-alpha-preview", "--live"]), false).is_err());
        assert!(launch_mode(&args(&["--native-alpha-preview", "--snap", "x"]), false).is_err());
    }
    #[test]
    fn normal_release_launch_does_not_turn_diagnostic_flags_into_live() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(launch_mode(&[], true), Ok(LaunchMode::CallerOwnedLive));
        assert_eq!(launch_mode(&[], false), Ok(LaunchMode::Preview));
        assert_eq!(
            launch_mode(&args(&["--preview"]), true),
            Ok(LaunchMode::Preview)
        );
        assert_eq!(
            launch_mode(&args(&["--snap", "x.png"]), true),
            Ok(LaunchMode::Preview)
        );
        assert_eq!(
            launch_mode(&args(&["--unknown"]), true),
            Ok(LaunchMode::Preview)
        );
        assert_eq!(
            launch_mode(&args(&["--simulator-memory"]), true),
            Ok(LaunchMode::SimulatorMemory)
        );
        for mix in [
            vec!["--preview", "--live"],
            vec!["--preview", "--simulator-memory"],
            vec!["--live", "--live"],
        ] {
            assert!(launch_mode(&args(&mix), true).is_err());
        }
    }
    #[test]
    fn preview_cannot_create_simulator_or_device_ops() {
        let mut s = State::default();
        s.request_connect_simulator(Family::Peak);
        s.request_profile_select(0);
        s.request_profile_save(0);
        s.request_simulator_lighting(Op::LanternStop);
        s.request_disconnect_simulator();
        assert_eq!(s.bridge.pending_count(), 0);
        assert!(s.last_action.is_none());
        assert!(!s.bridge.snapshot().scan.scanning);
    }
}
