use crate::{
    Palette, State,
    experience::{Experience, chip},
};
use dewpoint_core::snapshot::Snapshot;
use rune::{El, col};
use serde_json::json;
use std::time::Instant;

use dewpoint_core::snapshot::ConnStatus;

#[derive(Default, Debug)]
pub struct MonitorUpdate {
    pub sample: Option<String>,
    pub run_minutes: Option<f64>,
    pub events: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TelemetryQuality {
    Offline,
    Stale,
    Fresh,
}

#[derive(Default, Debug)]
pub struct Monitor {
    baseline: Option<(Instant, f64)>,
    last: Option<(u64, TelemetryQuality)>,
    samples: std::collections::VecDeque<String>,
    last_sample: Option<Instant>,
    minutes: Option<f64>,
    run_recorded: bool,
    heating: Option<bool>,
    charging: Option<bool>,
    online: Option<bool>,
}
impl Monitor {
    pub fn history(&self) -> &std::collections::VecDeque<String> { &self.samples }
    pub fn restore_history(&mut self, saved: &[String]) {
        for entry in saved {
            if !self.samples.contains(entry) && self.samples.len() < 12 {
                self.samples.push_back(entry.clone());
            }
        }
    }

    pub fn observe(&mut self, s: &Snapshot, now: Instant, changed: bool) -> MonitorUpdate {
        let l = &s.live;
        if changed {
            *self = Self::default()
        }
        let mut update = MonitorUpdate::default();
        let at_time = chrono::Local::now().format("%H:%M").to_string();
        let online = s.device.is_some() && s.connection.status == ConnStatus::Connected;
        if let Some(previous) = self.online.replace(online) {
            if previous != online {
                update.events.push(format!(
                    "{at_time}  {}",
                    if online {
                        "Connected"
                    } else {
                        "Connection lost"
                    }
                ));
            }
        }
        let quality = if !online {
            TelemetryQuality::Offline
        } else if l.stale || l.updated_ms == 0 {
            TelemetryQuality::Stale
        } else {
            TelemetryQuality::Fresh
        };
        // A loss of observation is not a heater/charger state transition. An
        // uninterrupted discharge estimate likewise cannot span the gap, even
        // if the same device identity remains present or later reconnects.
        if quality != TelemetryQuality::Fresh {
            self.heating = None;
            self.charging = None;
            self.baseline = None;
            self.minutes = None;
            self.run_recorded = false;
        }
        if s.device.is_none() {
            self.last = None;
            return update;
        }
        if self.last == Some((l.updated_ms, quality)) {
            return update;
        }
        self.last = Some((l.updated_ms, quality));
        if quality == TelemetryQuality::Fresh {
            let heating = l.heating;
            if let Some(previous) = self.heating.replace(heating) {
                if previous != heating {
                    update.events.push(format!(
                        "{at_time}  {}",
                        if heating { "Heating started" } else { "Heating stopped or cooled" }
                    ));
                }
            }
            let charging = l.charging();
            if let Some(previous) = self.charging.replace(charging) {
                if previous != charging {
                    update.events.push(format!(
                        "{at_time}  {}",
                        if charging { "Charging started" } else { "Running on battery" }
                    ));
                }
            }
        }
        if quality != TelemetryQuality::Fresh || l.charge_source != 3 || !(0.0..=100.).contains(&l.battery_pct) {
            self.baseline = None;
            self.minutes = None;
            self.run_recorded = false;
        } else {
            let (start, level) = *self.baseline.get_or_insert((now, l.battery_pct));
            let dt = now.duration_since(start).as_secs_f64();
            let loss = level - l.battery_pct;
            if loss < 0. {
                self.baseline = Some((now, l.battery_pct));
                self.minutes = None;
                self.run_recorded = false;
            } else if dt >= 300. && loss >= 2. {
                let estimate = dt / 60. * l.battery_pct / loss;
                self.minutes = Some(estimate);
                if !self.run_recorded {
                    self.run_recorded = true;
                    update.run_minutes = Some(estimate);
                }
            }
        }
        let status = if quality == TelemetryQuality::Offline {
            "offline".to_owned()
        } else if quality == TelemetryQuality::Stale {
            "stale".to_owned()
        } else if let Some(c) = &l.temp_cadence {
            format!(
                "{} ms read / {} ms interval",
                c.read_batch_ms,
                c.sample_interval_ms.map_or("?".into(), |v| v.to_string())
            )
        } else {
            "fresh".into()
        };
        let quality_changed = self.samples.front().is_none_or(|previous| {
            previous.ends_with("  stale") != (quality == TelemetryQuality::Stale)
                || previous.ends_with("  offline") != (quality == TelemetryQuality::Offline)
                || (quality == TelemetryQuality::Fresh && previous.contains("read /") != status.contains("read /"))
        });
        if quality_changed
            || self
                .last_sample
                .is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_secs(15))
        {
            let at = chrono::Local::now().format("%H:%M:%S").to_string();
            let entry = format!("{at}  {status}");
            self.samples.push_front(entry.clone());
            self.samples.truncate(12);
            self.last_sample = Some(now);
            update.sample = Some(entry);
        }
        update
    }
}
pub fn panel(p: Palette, x: &Experience, s: &Snapshot) -> El {
    let line = |v: String| {
        crate::label(v, 12., 500., crate::MUTED)
            .w_full()
            .wrap_anywhere()
    };
    let mut card = col().gap(5.).w_full().key("monitor");
    if let Some(d) = s
        .device
        .as_ref()
        .filter(|d| !d.is_demo && !d.serial.trim().is_empty())
    {
        let count = d.dabs_total;
        let serial = d.serial.clone();
        let base = x.profile()["service"]
            .as_u64()
            .and_then(|a| count.checked_sub(a as u32));
        let usage = match base {
            Some(n) if n >= 20 => {
                format!("{n} sessions since check. Inspect the chamber once cool.")
            }
            Some(n) => format!("{n} device sessions since chamber check."),
            None => "Mark an inspection to start tracking chamber use.".into(),
        };
        card =
            card.child(line(usage))
                .child(
                    chip(p, "Mark chamber checked").on_press(move |s: &mut State| {
                        let snap = s.bridge.snapshot();
                        if snap.device.as_ref().is_some_and(|d| {
                            d.serial == serial && !d.is_demo && d.dabs_total == count
                        }) && s.experience.key == format!("device:{serial}")
                        {
                            let live = s.live_launch;
                            let x = &mut s.experience;
                            let mut log = x.profile()["service_log"].as_array().cloned().unwrap_or_default();
                            log.insert(0, json!({"at": chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(), "dabs": count}));
                            log.truncate(8);
                            x.prefs[&x.key]["service_log"] = json!(log);
                            x.prefs[&x.key]["service"] = json!(count);
                            x.save(live);
                        }
                    }),
                );
        for check in x.profile()["service_log"]
            .as_array()
            .into_iter()
            .flatten()
            .take(3)
        {
            card = card.child(line(format!(
                "Checked {} at {} device sessions.",
                check["at"].as_str().unwrap_or("-"),
                check["dabs"].as_u64().unwrap_or_default()
            )));
        }
        card = card.child(line(x.monitor.minutes.map_or_else(
            || "Battery estimate needs 5 minutes and a 2% drop off charger.".into(),
            |v| format!("About {v:.0} minutes at this discharge rate."),
        )));
        let runs: Vec<f64> = x.profile()["battery_runs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_f64())
            .filter(|v| v.is_finite() && *v > 0.)
            .collect();
        if !runs.is_empty() {
            let typical = runs.iter().sum::<f64>() / runs.len() as f64;
            card = card.child(line(format!("Learned typical battery life: about {typical:.0} minutes across {} discharge runs.", runs.len())));
        }
        card=card.child(line("Chamber fault? Stop use, allow full cooling, then inspect contacts and fit using manufacturer instructions. Resolve the fault before restarting.".into()));
    }
    card = card.child(line(
        "LINK TIMELINE · newest first, saved per device".into(),
    ));
    for entry in x.monitor.samples.iter().take(6) {
        card = card.child(line(entry.clone()))
    }
    card = card.child(line(
        "DEVICE HISTORY · grouped by family and saved name".into(),
    ));
    let mut devices = std::collections::BTreeMap::new();
    for r in &s.sessions {
        let (n, last) = devices
            .entry(format!("{:?} · {}", r.family, r.device_name))
            .or_insert((0, ""));
        *n += 1;
        *last = (*last).max(r.started_at.as_str());
    }
    for (name, (n, last)) in devices {
        card = card.child(line(format!("{name} · {n} sessions · latest {last}")))
    }
    card = card.child(line("DEVICE EVENTS · heating, charging and link".into()));
    let saved_events = x.profile()["device_events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if saved_events.is_empty() {
        card = card.child(line("No transitions recorded for this device yet.".into()));
    }
    for event in saved_events.iter().take(8) {
        if let Some(event) = event.as_str() {
            card = card.child(line(event.to_owned()))
        }
    }
    card = card.child(line("APP ACTIVITY".into()));
    for a in s.activity.iter().take(8) {
        card = card.child(line(format!("{} · {} · {}", a.at, a.kind, a.message)))
    }
    card
}
#[test]
fn estimate_requires_uninterrupted_discharge() {
    let mut m = Monitor::default();
    let mut s = Snapshot::default();
    s.device = Some(Default::default());
    s.connection.status = ConnStatus::Connected;
    s.live.stale = false;
    s.live.updated_ms = 1;
    s.live.battery_pct = 80.;
    let t = Instant::now();
    m.observe(&s, t, true);
    assert_eq!(m.minutes, None);
    s.live.updated_ms = 2;
    s.live.battery_pct = 78.;
    m.observe(&s, t + std::time::Duration::from_secs(300), false);
    assert_eq!(m.minutes, Some(195.));
    s.live.updated_ms = 3;
    s.live.battery_pct = 77.75;
    m.observe(&s, t + std::time::Duration::from_secs(302), false);
    assert!(
        m.minutes.is_some(),
        "a fresh reading must not flicker the estimate off"
    );
    for i in 0..20 {
        s.live.updated_ms = 10 + i;
        s.live.battery_pct = 77.75 - i as f64 * 0.01;
        m.observe(&s, t + std::time::Duration::from_secs(303 + i), false);
    }
    assert!(
        m.samples.len() <= 4,
        "fast polling must not flush the timeline"
    );
    s.live.stale = true;
    m.observe(&s, t + std::time::Duration::from_secs(350), false);
    assert_eq!(m.minutes, None);
    assert!(m.samples.front().unwrap().contains("stale"));
    s.live.updated_ms += 1;
    s.live.stale = false;
    s.live.battery_pct = 80.;
    m.observe(&s, t + std::time::Duration::from_secs(351), false);
    assert_eq!(m.minutes, None);
    assert_eq!(m.baseline.map(|b| b.1), Some(80.));
}

#[test]
fn monitor_emits_events_and_restores_saved_timeline() {
    let mut m = Monitor::default();
    let mut s = Snapshot::default();
    s.device = Some(Default::default());
    s.connection.status = ConnStatus::Connected;
    s.live.stale = false;
    s.live.updated_ms = 1;
    s.live.battery_pct = 70.;
    let t = Instant::now();
    assert!(m.observe(&s, t, true).events.is_empty());
    s.live.updated_ms = 2;
    s.live.heating = true;
    let update = m.observe(&s, t + std::time::Duration::from_secs(1), false);
    assert!(update.events.iter().any(|e| e.contains("Heating started")));
    s.live.updated_ms = 3;
    s.live.heating = false;
    s.live.charge_source = 2;
    s.live.charge_state = 0;
    let update = m.observe(&s, t + std::time::Duration::from_secs(2), false);
    assert!(update.events.iter().any(|e| e.contains("Heating stopped")));
    assert!(update.events.iter().any(|e| e.contains("Charging started")));
    m.restore_history(&["12:00:00  fresh".into(), "11:59:45  stale".into()]);
    assert_eq!(
        m.samples.back().map(String::as_str),
        Some("11:59:45  stale")
    );
    m.restore_history(&["12:00:00  fresh".into()]);
    assert_eq!(
        m.samples
            .iter()
            .filter(|e| e.as_str() == "12:00:00  fresh")
            .count(),
        1
    );
}


#[test]
fn stale_gap_does_not_invent_heating_or_charging_transitions() {
    use std::time::Duration;
    let mut m = Monitor::default();
    let mut s = Snapshot::default();
    s.device = Some(Default::default());
    s.connection.status = ConnStatus::Connected;
    s.live.updated_ms = 1;
    s.live.heating = true;
    s.live.charge_source = 2;
    s.live.charge_state = 0;
    s.live.battery_pct = 80.;
    assert!(s.live.charging());
    let now = Instant::now();
    assert!(m.observe(&s, now, true).events.is_empty());
    // A stale snapshot may retain its old true values or contain placeholders.
    s.live.stale = true;
    s.live.heating = false;
    s.live.charge_source = 3;
    assert!(m.observe(&s, now + Duration::from_secs(1), false).events.is_empty());
    s.live.stale = false;
    s.live.updated_ms = 2;
    s.live.heating = true;
    s.live.charge_source = 2;
    assert!(m.observe(&s, now + Duration::from_secs(2), false).events.is_empty());
    // Once two successive observations exist, a real change is still reported.
    s.live.updated_ms = 3;
    s.live.heating = false;
    s.live.charge_source = 3;
    let update = m.observe(&s, now + Duration::from_secs(3), false);
    assert!(update.events.iter().any(|e| e.contains("Heating stopped")));
    assert!(update.events.iter().any(|e| e.contains("Running on battery")));
}

#[test]
fn same_device_reconnect_resets_discharge_even_when_identity_is_retained() {
    use std::time::Duration;
    let mut m = Monitor::default();
    let mut s = Snapshot::default();
    s.device = Some(Default::default());
    s.connection.status = ConnStatus::Connected;
    s.live.updated_ms = 1;
    s.live.battery_pct = 80.;
    let now = Instant::now();
    m.observe(&s, now, true);
    s.live.updated_ms = 2;
    s.live.battery_pct = 78.;
    let update = m.observe(&s, now + Duration::from_secs(300), false);
    assert_eq!(update.run_minutes, Some(195.));
    s.connection.status = ConnStatus::Disconnected;
    let update = m.observe(&s, now + Duration::from_secs(301), false);
    assert!(update.events.iter().any(|e| e.contains("Connection lost")));
    assert!(m.baseline.is_none() && m.minutes.is_none() && !m.run_recorded);
    assert!(update.sample.unwrap().ends_with("offline"));
    s.connection.status = ConnStatus::Connected;
    s.live.updated_ms = 3;
    s.live.battery_pct = 70.;
    let resumed = now + Duration::from_secs(600);
    let update = m.observe(&s, resumed, false);
    assert!(update.events.iter().any(|e| e.contains("Connected")));
    assert_eq!(update.run_minutes, None);
    assert_eq!(m.baseline, Some((resumed, 70.)));
    assert!(m.minutes.is_none());
    // A device-free snapshot also invalidates an in-progress estimate.
    s.device = None;
    m.observe(&s, now + Duration::from_secs(601), false);
    assert!(m.baseline.is_none() && m.last.is_none());
}
