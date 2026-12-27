use chrono::{Datelike, Duration as ChronoDuration, Local, NaiveDate, TimeZone, Timelike};
use dewpoint_core::codec::Rgb;
use dewpoint_core::curve::{Curve, Interp, Keyframe};
use dewpoint_core::fields::{Family, OpState};
use dewpoint_core::profile::Profile;
use dewpoint_core::scoring::{SessionKind, TracePoint};
use dewpoint_core::session::SessionRecord;
use dewpoint_core::store::{Store, StoreData};

fn ts(d: NaiveDate, hour: u32, min: u32) -> String {
    let nd = d.and_hms_opt(hour, min, 0).unwrap();
    Local
        .from_local_datetime(&nd)
        .single()
        .map(|dt| dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
        .unwrap_or_else(|| format!("{}T{:02}:{:02}:00+00:00", d, hour, min))
}

#[allow(clippy::too_many_arguments)]
fn make_trace(target: impl Fn(f64) -> f64, duration: f64, amp: f64, phase: f64, overshoot: f64) -> Vec<TracePoint> {
    let preheat = 4.6;
    let mut trace = Vec::new();
    let mut t = 0.0;
    let t0 = target(0.0);
    while t <= preheat + duration + 0.05 {
        let (tgt, act) = if t < preheat {
            let u = (t / preheat).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - u).powf(2.2);
            let actual = 72.0 + (t0 - 72.0) * ease;
            (t0, actual)
        } else {
            let ct = t - preheat;
            let tgt = target(ct);
            let ov = if overshoot > 0.0 { overshoot * (-(ct - 0.9) * (ct - 0.9) / 2.2).exp() * (1.0 - (-ct * 2.0).exp()) } else { 0.0 };
            let settle = 1.0 - (-ct / 0.7).exp();
            let err = amp * ((ct * 0.55 + phase).sin() + 0.45 * (ct * 1.37 + phase * 1.7).sin());
            let actual = tgt + ov + err * settle;
            (tgt, actual)
        };
        if t > 0.0 {
            trace.push(TracePoint { t: (t * 100.0).round() / 100.0, target_f: (tgt * 10.0).round() / 10.0, actual_f: (act * 10.0).round() / 10.0 });
        }
        t += 0.28;
    }
    trace
}

/// Screenshot-only fixtures for already-earned daily history; never controls a device.
pub fn seed_daily_completed_demo(store: &mut Store) {
    let now = Local::now();
    let date = now.format("%Y-%m-%d").to_string();
    if !store.data.counters.challenges_completed.contains(&date) {
        store.data.counters.challenges_completed.push(date);
    }
    for (id, kind) in [("daily-demo-1", SessionKind::Profile), ("daily-demo-2", SessionKind::Curve)] {
        let at = now.to_rfc3339();
        let mut record = SessionRecord::new(id, at.clone(), at.clone());
        record.kind = kind;
        record.planned_duration_s = 60.0;
        record.target_temp_f = 450.0;
        record.trace = (0..=60).map(|i| TracePoint { t: i as f64, target_f: 450.0, actual_f: 450.0 }).collect();
        record.finalize();
        store.data.sessions.push(record);
    }
}

pub fn seed_demo(store: &mut Store) {
    if !store.data.sessions.is_empty() || !store.data.curves.is_empty() {
        return;
    }
    let d = &mut store.data;
    // Custom curves
    let morning = Curve {
        id: "morning-terps".into(),
        name: "Morning Terps".into(),
        description: "Low and bright for the first dab of the day: a soft 445°F hold that eases up to 468°F.".into(),
        keyframes: vec![
            Keyframe::new(0.0, 445.0, Interp::Hold),
            Keyframe::new(18.0, 445.0, Interp::Smooth),
            Keyframe::new(26.0, 468.0, Interp::Hold),
            Keyframe::new(60.0, 468.0, Interp::Linear),
        ],
        duration_s: 60.0,
        tags: vec!["flavor".into(), "morning".into()],
        builtin: false,
        created_at: ts(Local::now().date_naive() - ChronoDuration::days(9), 9, 12),
    };
    let rush = Curve {
        id: "cloud-rush".into(),
        name: "Cloud Rush".into(),
        description: "A 560°F hot start that falls fast through 500°F into a 445°F flavor tail.".into(),
        keyframes: vec![
            Keyframe::new(0.0, 560.0, Interp::Smooth),
            Keyframe::new(7.0, 500.0, Interp::Smooth),
            Keyframe::new(22.0, 470.0, Interp::Smooth),
            Keyframe::new(40.0, 445.0, Interp::Linear),
        ],
        duration_s: 45.0,
        tags: vec!["clouds".into(), "fast".into()],
        builtin: false,
        created_at: ts(Local::now().date_naive() - ChronoDuration::days(6), 20, 40),
    };
    let slow = Curve {
        id: "slow-sipper".into(),
        name: "Slow Sipper".into(),
        description: "A long 80 second session that climbs gently from 420°F to 460°F.".into(),
        keyframes: vec![
            Keyframe::new(0.0, 420.0, Interp::Smooth),
            Keyframe::new(30.0, 445.0, Interp::Hold),
            Keyframe::new(55.0, 452.0, Interp::Smooth),
            Keyframe::new(80.0, 460.0, Interp::Linear),
        ],
        duration_s: 80.0,
        tags: vec!["flavor".into(), "long".into()],
        builtin: false,
        created_at: ts(Local::now().date_naive() - ChronoDuration::days(4), 21, 5),
    };
    d.curves = vec![morning.clone(), rush.clone(), slow.clone()];

    let profiles: Vec<Profile> = (0..4).map(Profile::default_slot).collect();
    let today = Local::now().date_naive();

    // (days_ago, hour, minute, kind, title, slot, target, duration, amp, phase, overshoot)
    struct Spec {
        days: i64,
        hour: u32,
        min: u32,
        kind: SessionKind,
        name: &'static str,
        slot: u8,
        target: f64,
        duration: f64,
        amp: f64,
        phase: f64,
        overshoot: f64,
    }
    let specs = vec![
        Spec { days: 9, hour: 21, min: 14, kind: SessionKind::Profile, name: "Evening Warmup", slot: 1, target: 495.0, duration: 45.0, amp: 6.0, phase: 0.4, overshoot: 9.0 },
        Spec { days: 8, hour: 9, min: 5, kind: SessionKind::Curve, name: "Morning Terps", slot: 3, target: 445.0, duration: 60.0, amp: 3.5, phase: 1.2, overshoot: 4.0 },
        Spec { days: 7, hour: 22, min: 40, kind: SessionKind::Profile, name: "Flavor Saver", slot: 2, target: 455.0, duration: 60.0, amp: 4.2, phase: 2.1, overshoot: 6.0 },
        Spec { days: 6, hour: 18, min: 22, kind: SessionKind::Profile, name: "Cloud Machine", slot: 3, target: 545.0, duration: 40.0, amp: 11.0, phase: 0.9, overshoot: 18.0 },
        Spec { days: 6, hour: 23, min: 8, kind: SessionKind::Curve, name: "Cloud Rush", slot: 3, target: 560.0, duration: 45.0, amp: 9.5, phase: 2.6, overshoot: 14.0 },
        Spec { days: 5, hour: 7, min: 45, kind: SessionKind::Profile, name: "Low & Slow", slot: 0, target: 480.0, duration: 50.0, amp: 3.2, phase: 0.2, overshoot: 5.0 },
        Spec { days: 4, hour: 20, min: 31, kind: SessionKind::Curve, name: "Slow Sipper", slot: 3, target: 420.0, duration: 80.0, amp: 3.0, phase: 1.9, overshoot: 3.5 },
        Spec { days: 3, hour: 13, min: 12, kind: SessionKind::Profile, name: "Balanced", slot: 1, target: 505.0, duration: 45.0, amp: 7.5, phase: 1.1, overshoot: 12.0 },
        Spec { days: 3, hour: 22, min: 3, kind: SessionKind::Profile, name: "Low & Slow", slot: 0, target: 480.0, duration: 50.0, amp: 2.8, phase: 2.4, overshoot: 3.0 },
        Spec { days: 2, hour: 11, min: 26, kind: SessionKind::Curve, name: "Morning Terps", slot: 3, target: 445.0, duration: 60.0, amp: 3.2, phase: 0.6, overshoot: 3.5 },
        Spec { days: 2, hour: 19, min: 50, kind: SessionKind::Profile, name: "Flavor Saver", slot: 2, target: 455.0, duration: 60.0, amp: 3.8, phase: 1.5, overshoot: 4.5 },
        Spec { days: 1, hour: 8, min: 18, kind: SessionKind::Curve, name: "Cloud Rush", slot: 3, target: 560.0, duration: 45.0, amp: 8.2, phase: 2.9, overshoot: 11.0 },
        Spec { days: 1, hour: 20, min: 44, kind: SessionKind::Profile, name: "Balanced", slot: 1, target: 505.0, duration: 45.0, amp: 5.2, phase: 0.1, overshoot: 8.0 },
        Spec { days: 0, hour: 12, min: 5, kind: SessionKind::Profile, name: "Low & Slow", slot: 0, target: 480.0, duration: 50.0, amp: 2.5, phase: 1.3, overshoot: 2.5 },
        Spec { days: 0, hour: 15, min: 30, kind: SessionKind::Curve, name: "Slow Sipper", slot: 3, target: 420.0, duration: 80.0, amp: 2.2, phase: 0.8, overshoot: 2.0 },
    ];
    let device = "Peak Pro";
    let serial = "PPX2-0443-7A19";
    for sp in specs {
        let date = today - ChronoDuration::days(sp.days);
        let started = ts(date, sp.hour, sp.min);
        let curve_opt: Option<&Curve> = match sp.kind {
            SessionKind::Curve => match sp.name {
                "Morning Terps" => Some(&morning),
                "Cloud Rush" => Some(&rush),
                "Slow Sipper" => Some(&slow),
                _ => None,
            },
            _ => None,
        };
        let (trace, planned, kind, curve_name, curve_id, profile_name) = if let Some(c) = curve_opt {
            let dur = c.duration_s;
            let first = c.sample(0.0);
            let cc = c.clone();
            let trace = make_trace(move |ct| cc.sample(ct.min(dur)), dur, sp.amp, sp.phase, sp.overshoot);
            (trace, dur, SessionKind::Curve, Some(c.name.clone()), Some(c.id.clone()), c.name.clone())
        } else {
            let target = sp.target;
            let trace = make_trace(move |_| target, sp.duration, sp.amp, sp.phase, sp.overshoot);
            let _ = profiles.get(sp.slot as usize);
            (trace, sp.duration, SessionKind::Profile, None, None, sp.name.to_string())
        };
        let total = trace.last().map(|p| p.t).unwrap_or(planned);
        let end_dt = chrono::DateTime::parse_from_rfc3339(&started).ok().map(|d| (d + ChronoDuration::milliseconds((total * 1000.0) as i64)).format("%Y-%m-%dT%H:%M:%S%:z").to_string()).unwrap_or_else(|| started.clone());
        let mut rec = SessionRecord::new(format!("seed-{:02}-{}", sp.days, sp.hour * 60 + sp.min), started, end_dt);
        rec.device_name = device.to_string();
        rec.device_serial = serial.to_string();
        rec.family = Family::Peak;
        rec.kind = kind;
        rec.profile_slot = Some(sp.slot);
        rec.profile_name = profile_name;
        rec.curve_id = curve_id;
        rec.curve_name = curve_name;
        rec.planned_duration_s = planned;
        rec.target_temp_f = if kind == SessionKind::Curve { trace.first().map(|p| p.target_f).unwrap_or(sp.target) } else { sp.target };
        rec.trace = trace;
        rec.finalize();
        d.sessions.push(rec);
    }
    d.sessions.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    d.counters.profiles_saved = 3;
    d.counters.curves_shared = 2;
    d.counters.curves_imported = 1;
    d.counters.lantern_effects = vec!["static".into(), "breathing".into(), "campfire".into(), "aurora".into(), "rainbow".into()];
    d.counters.lantern_on_seconds = 2280.0;
    d.counters.devices = vec![serial.to_string()];
    d.settings.onboarding_done = true;
    d.settings.pairing_experienced = true;
    d.settings.pairing_tutorial_done = true;
    let now = ts(today, Local::now().hour(), Local::now().minute());
    d.refresh_unlocks(&now);
    // Spread unlock timestamps over the last week so the list looks lived-in.
    let ids: Vec<String> = d.unlocked.keys().cloned().collect();
    for (i, id) in ids.iter().enumerate() {
        let hours = ((i as i64 * 17) % 150) + 2;
        let t = (Local::now() - ChronoDuration::hours(hours)).format("%Y-%m-%dT%H:%M:%S%:z").to_string();
        d.unlocked.insert(id.clone(), t);
    }
    let _ = OpState::Idle;
    let _ = Rgb::default();
    let _ = StoreData::default();
    let _ = (NaiveDate::from_ymd_opt(2026, 1, 1), Datelike::ordinal(&today));
}
