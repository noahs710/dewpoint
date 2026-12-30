//! Real snapshot-to-view adapter for Rune Control Deck. No hardware commands are dispatched here.
use dewpoint_core::{
    daily::DailyInfo,
    display_temp::DisplayTemperatureState,
    engine::Op,
    fields::DeviceFamily,
    snapshot::{CartaStatusView, ConnStatus, Snapshot},
};
use std::time::Instant;
#[derive(Clone, Debug, PartialEq)]
pub enum DeviceView {
    /// No live device; carries the remembered last family so wording/landing follow it.
    Disconnected { last_family: DeviceFamily },
    Connecting,
    Error(String),
    Puffco {
        name: String,
        temperature_f: Option<f64>, // exact latest accepted sensor sample
        state: dewpoint_core::fields::OpState,
        display_temperature_f: Option<f64>, // UI only
        battery_pct: Option<f64>,
        demo: bool,
    },
    CartaReadOnly {
        name: String,
        connected: bool,
        sample: Option<CartaStatusView>,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub struct DeckView {
    pub device: DeviceView,
    pub daily: DailyInfo,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DailyAction {
    Reroll,
    Dismiss,
    Show,
}
impl DeckView {
    pub fn operating_state(&self, s: &Snapshot) -> dewpoint_core::fields::OpState {
        match &self.device {
            DeviceView::Puffco { state, .. } => *state,
            _ => s.live.state,
        }
    }
    /// The fast observation must not authorize operations using older profile,
    /// session or thermal values. Stop remains independently scoped.
    pub fn state_pending(&self, s: &Snapshot) -> bool {
        matches!(&self.device, DeviceView::Puffco { state, .. } if *state != s.live.state)
    }
    pub fn from_snapshot(s: &Snapshot, temp: &DisplayTemperatureState, now: Instant) -> Self {
        Self::from_snapshot_with_display(s,temp,now,None)
    }
    pub fn from_snapshot_with_display(
        s:&Snapshot,temp:&DisplayTemperatureState,now:Instant,
        observer:Option<&crate::display_observer::DisplayObserver>,
    )->Self {
        let device = if let Some(c) = &s.carta {
            DeviceView::CartaReadOnly {
                name: c.name.clone(),
                connected: c.connected,
                sample: if c.connected && !c.stale {
                    c.sample.clone()
                } else {
                    None
                },
            }
        } else {
            let last_family = s.device_family();
            match s.connection.status {
                ConnStatus::Disconnected => DeviceView::Disconnected { last_family },
                ConnStatus::Connecting => DeviceView::Connecting,
                ConnStatus::Error => DeviceView::Error(s.connection.detail.clone()),
                ConnStatus::Connected => match &s.device {
                    Some(d) => {
                        let accepted = temp.visible(
                            !s.live.stale,s.live.temp_display_epoch,s.live.temp_display_sequence,now,
                        ).filter(|v|v.temp_f.is_finite());
                        let temperature_f=accepted.map(|v|v.temp_f);
                        let display_temperature_f=accepted.map(|v|observer
                            .map_or(v.temp_f,|o|o.presentation_for(v,now)));
                        let battery_pct = if s.live.battery_pct.is_finite()
                            && (0.0..=100.0).contains(&s.live.battery_pct)
                        {
                            Some(s.live.battery_pct)
                        } else {
                            None
                        };
                        DeviceView::Puffco {
                            name: d.name.clone(),
                            temperature_f,
                            state: accepted.map_or(s.live.state, |v| v.state),
                            display_temperature_f,
                            battery_pct,
                            demo: d.is_demo,
                        }
                    }
                    None => DeviceView::Connecting,
                },
            }
        };
        Self {
            device,
            daily: s.daily.clone(),
        }
    }
    /// Only the dial/readout may consume this presentation field. Raw device
    /// view, controls, histories and graph data remain exact accepted readings.
    pub fn displayed_temperature(&self)->Option<f64> {
        match &self.device {
            DeviceView::Puffco{temperature_f:Some(_),display_temperature_f,..}=>*display_temperature_f,
            _=>None,
        }
    }
    pub fn daily_action(&self, a: DailyAction) -> Option<Op> {
        if !self.daily.completed {
            return None;
        }
        match a {
            DailyAction::Reroll if self.daily.can_reroll && !self.daily.dismissed => {
                Some(Op::RerollDaily)
            }
            DailyAction::Dismiss if !self.daily.dismissed => Some(Op::DismissDaily),
            DailyAction::Show if self.daily.dismissed => Some(Op::ShowDaily),
            _ => None,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use dewpoint_core::snapshot::{CartaPreviewInfo, DeviceInfo};
    #[test]
    fn disconnected_never_displays_fallback_temperature() {
        let mut s = Snapshot::default();
        s.live.temp_f = 900.0;
        let v = DeckView::from_snapshot(&s, &Default::default(), Instant::now());
        assert_eq!(v.device, DeviceView::Disconnected { last_family: DeviceFamily::Peak });
        for family in [DeviceFamily::Peak, DeviceFamily::Proxy, DeviceFamily::Carta] {
            s.settings.last_device_family = family;
            let v = DeckView::from_snapshot(&s, &Default::default(), Instant::now());
            assert_eq!(v.device, DeviceView::Disconnected { last_family: family });
        }
        s.connection.status = ConnStatus::Connected;
        s.device = Some(DeviceInfo::default());
        let v = DeckView::from_snapshot(&s, &Default::default(), Instant::now());
        assert!(matches!(
            v.device,
            DeviceView::Puffco {
                temperature_f: None,
                ..
            }
        ));
    }
    #[test]
    fn carta_never_uses_puffco_telemetry() {
        let mut s = Snapshot::default();
        s.connection.status = ConnStatus::Connected;
        s.carta = Some(CartaPreviewInfo {
            name: "test".into(),
            model_hint: None,
            connected: true,
            stale: true,
            sample: Some(CartaStatusView {
                current_temp_f: Some(72.0),
                reported_setting_f: Some(450.0),
                battery_percent: Some(50),
                charging: Some(false),
                atomizer_present: true,
                remaining_s: 0,
                preset: None,
                selection: dewpoint_core::snapshot::CartaSelection::Unknown,
                age_ms: 5000,
            }),
        });
        let v = DeckView::from_snapshot(&s, &Default::default(), Instant::now());
        assert!(matches!(
            v.device,
            DeviceView::CartaReadOnly { sample: None, .. }
        ));
    }
    #[test]
    fn daily_actions_follow_confirmed_state() {
        let mut s = Snapshot::default();
        let now = Instant::now();
        let t = Default::default();
        let view = DeckView::from_snapshot(&s, &t, now);
        assert!(view.daily_action(DailyAction::Reroll).is_none());
        s.daily.completed = true;
        s.daily.can_reroll = true;
        let view = DeckView::from_snapshot(&s, &t, now);
        assert!(matches!(
            view.daily_action(DailyAction::Reroll),
            Some(Op::RerollDaily)
        ));
        assert!(matches!(
            view.daily_action(DailyAction::Dismiss),
            Some(Op::DismissDaily)
        ));
        s.daily.dismissed = true;
        let view = DeckView::from_snapshot(&s, &t, now);
        assert!(view.daily_action(DailyAction::Dismiss).is_none());
        assert!(matches!(
            view.daily_action(DailyAction::Show),
            Some(Op::ShowDaily)
        ));
    }
}
