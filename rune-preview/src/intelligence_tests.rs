use super::*;
use crate::{engine_session::EngineSession, view};
use dewpoint_core::{scoring::TracePoint, store::Store};
use rune::{Env, Runtime};

fn record(i: usize) -> SessionRecord {
    let mut r = SessionRecord::new(
        format!("sample-{i}"),
        "2026-12-05T12:00:00Z",
        "2026-12-05T12:00:06Z",
    );
    r.profile_name = format!("Trace {i}");
    r.target_temp_f = 470.;
    r.planned_duration_s = 6.;
    for j in 0..=6 {
        r.trace.push(TracePoint {
            t: j as f64,
            actual_f: 470. + j as f64 - i as f64,
            target_f: 470.,
        });
    }
    // Explicit archived v2 score fixture; production finalization uses v3 telemetry.
    r.score = Some(dewpoint_core::scoring::score_session(&r.trace, r.planned_duration_s, r.kind));
    r
}

#[test]
fn legacy_gaps_and_private_fields_stay_out_of_replay_exports() {
    let mut r = record(0);
    r.device_name = "private device".into();
    r.device_serial = "secret serial".into();
    r.profile_name = "<script>test</script>".into();
    let svg = replay_svg(&r).unwrap();
    assert!(
        svg.contains("<animate")
            && !svg.contains("private")
            && !svg.contains("secret")
            && !svg.contains("script")
    );
    r.trace.clear();
    assert!(replay_svg(&r).is_none());
    r.score = None;
    assert!(score(&SessionSummary::from(&r)).is_none());
    r.trace.push(TracePoint {
        t: 1.,
        actual_f: 480.,
        target_f: 490.,
    });
    assert!(replay_svg(&r).is_none());
}

#[test]
fn settings_search_finds_multiple_terms_and_keeps_navigation_available() {
    for size in [(720., 520.), (1280., 800.)] {
        let mut state = State::default();
        state.page(6);
        state.experience.search = Some(TextEdit::new("wake microphone"));
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.));
        rt.frame(0.);
        rt.click("search-section-voice");
        rt.frame(0.);
        assert!(rt.find("service-mic-enumerate").is_some());
        assert!(rt.find("settings-search").is_some());
        assert!(rt.find("section-api").is_none());
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}

#[test]
fn full_library_filters_pins_replays_and_preserves_scores() {
    let mut store = Store::load_in_memory();
    let originals = [record(0), record(1)];
    store.data.sessions.extend(originals.clone());
    for i in 2..10000 {
        let mut row = SessionRecord::new(format!("sample-{i}"), "2026-12-05T12:00:00Z", "");
        row.profile_name = "Old entry".into();
        store.data.sessions.push(row);
    }
    let (mut state, owner) =
        State::from_owned_session(EngineSession::temporary_fixture_store(store).unwrap());
    state.page(4);
    state.experience.prefs["journal"]["sample-9999"]["note"] = json!("rare match");
    let mut rt = Runtime::new(state, view, (1440., 1050.), Env::new(true, 1.));
    rt.frame(0.);
    rt.click("lab-library");
    rt.frame(0.);
    assert_eq!(rt.state.experience.lab.library.len(), 10000);
    rt.update(|s, _| s.experience.lab.query = Some(TextEdit::new("rare match")));
    rt.frame(0.);
    assert!(rt.find("pin-sample-9999").is_some());
    assert!(rt.find("pin-sample-0").is_none());
    rt.click("lab-clear");
    rt.frame(0.);
    rt.click("pin-sample-0");
    rt.frame(0.);
    rt.click("pin-sample-1");
    rt.frame(0.);
    rt.click("lab-compare");
    rt.frame(0.);
    assert!(rt.find("lab-overlay").is_some());
    rt.click("lab-split");
    rt.frame(0.);
    assert!(rt.find("lab-chart-1").is_some());
    rt.click("lab-play");
    rt.frame(0.);
    assert!(rt.state.experience.lab.playing);
    rt.click("lab-save");
    rt.frame(0.);
    assert_eq!(
        rt.state.experience.prefs["comparisons"]["groups"][0]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for r in originals {
        assert_eq!(rt.state.bridge.owned_session_detail(&r.id).unwrap(), r);
    }
    assert_eq!(rt.state.bridge.pending_count(), 0);
    drop(rt);
    owner.shutdown(std::time::Duration::from_secs(3)).unwrap();
}

#[test]
fn isolated_owner_dataset_when_requested() {
    let Some(file) = std::env::var_os("DEWPOINT_REVIEW_STORE") else {
        return;
    };
    let input = std::fs::read(file).unwrap();
    let data: dewpoint_core::store::StoreData = serde_json::from_slice(&input).unwrap();
    let mut store = Store::load_in_memory();
    let original = data.sessions.clone();
    store.data.sessions = data.sessions;
    let (mut state, owner) =
        State::from_owned_session(EngineSession::temporary_fixture_store(store).unwrap());
    state.page(4);
    let mut rt = Runtime::new(state, view, (1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    rt.click("lab-library");
    rt.frame(0.);
    let mut traces = 0;
    for r in &original {
        assert_eq!(&rt.state.bridge.owned_session_detail(&r.id).unwrap(), r);
        if replay_svg(r).is_some() {
            traces += 1;
        }
    }
    assert_eq!(original.len(), rt.state.experience.lab.library.len());
    rt.click("lab-reports");
    rt.frame(0.);
    assert!(rt.find("lab-summary").is_some());
    println!(
        "Isolated library: {} records, {} valid traces",
        original.len(),
        traces
    );
    drop(rt);
    owner.shutdown(std::time::Duration::from_secs(3)).unwrap();
}
#[test]
#[ignore = "Needs an explicitly selected, unoccupied Bluetooth device"]
fn read_only_device_settings_and_profile_roundtrip() {
    use dewpoint_core::{
        ble,
        device::PuffcoDevice,
        snapshot::{ConnStatus, DeviceInfo, Snapshot},
    };
    let address = std::env::var("DEWPOINT_TEST_BLE_ADDRESS").expect("exact address required");
    assert!(!address.trim().is_empty());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let snap = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(100), async {
            let devices = ble::scan(Duration::from_secs(5)).await.unwrap();
            let target = devices
                .iter()
                .find(|d| d.is_puffco && d.address.eq_ignore_ascii_case(&address))
                .expect("paired device did not advertise");
            let (link, _) = ble::connect(&target.id).await.unwrap();
            let device = PuffcoDevice::open(link).await.unwrap();
            let mut snap = Snapshot::default();
            snap.connection.status = ConnStatus::Connected;
            let chamber = device.read_chamber_type().await.unwrap();
            snap.device = Some(DeviceInfo {
                family: device.family,
                model: device.identity.model_string(),
                fw: device.identity.fw_string(),
                fw_api: device.identity.fw_api,
                chamber,
                name: target.name.clone(),
                device_name: target.name.clone(),
                ..Default::default()
            });
            snap.live.battery_pct = device.read_f("battery").await.unwrap();
            snap.live.temp_f = device.read_f("user_temp").await.unwrap();
            snap.live.updated_ms = 1;
            snap.live.stale = false;
            assert!((0.0..=100.).contains(&snap.live.battery_pct));
            assert!(snap.live.temp_f.is_finite());
            for slot in 0..4 {
                let r = device.read_profile_verified(slot).await.unwrap();
                assert!(r.duration_s > 0. && r.temp_f.is_finite());
                snap.profiles.push(r);
            }
            device.client.shutdown().await;
            println!(
                "Real {:?} {} · chamber {:?} · battery {:.0}% · four verified profile reads",
                device.family,
                device.identity.fw_string(),
                chamber,
                snap.live.battery_pct
            );
            snap
        })
        .await
        .unwrap()
    });
    let family = snap.device.as_ref().unwrap().family;
    let expected = format!("{:.0}%", snap.live.battery_pct);
    for size in [(720., 520.), (1280., 800.)] {
        let mut state = State::from_preview_snapshot(snap.clone());
        state.page(6);
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.elements().iter().any(|e| e.key.as_deref()
            == Some("settings-device-value-Battery")
            && e.text.as_deref() == Some(expected.as_str())));
        assert_eq!(
            rt.find("settings-device-value-Ready mode").is_some(),
            family == dewpoint_core::fields::Family::Peak
        );
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}
#[test]
fn interactive_reports_calendar_and_settings_fit_and_preserve_the_selected_record() {
    for size in [(720., 520.), (1080., 700.), (1440., 900.)] {
        let mut state = State::default();
        fixture(&mut state, Tab::Library);
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.));
        rt.frame(0.);
        rt.click("lab-calendar");
        rt.frame(0.);
        let day = rt.state.experience.lab.library[0].day.unwrap();
        let key = format!("day-{day}");
        rt.update(|_, tx| tx.scroll_center_in_instant("lab-body", &key));
        rt.frame(0.);
        rt.click(&format!("day-{day}"));
        rt.frame(0.);
        assert_eq!(rt.state.experience.lab.date, Some(day));
        rt.click("lab-ask");
        rt.update(|s, _| s.experience.lab.question = Some(TextEdit::new("Best score this week")));
        rt.frame(0.);
        assert!(rt.elements().iter().any(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t.contains("Highest saved score"))
        }));
        rt.click("lab-reports");
        rt.frame(0.);
        rt.click("report-Month");
        rt.frame(0.);
        assert!(rt.state.experience.lab.report_month);
        assert!(rt.find("report-chart").is_some());
        rt.click(&format!("trend-{day}"));
        rt.frame(0.);
        assert_eq!(rt.state.experience.lab.tab, Tab::Library);
        assert_eq!(rt.state.experience.lab.date, Some(day));
        for i in 0..15 {
            rt.update(move |s, _| {
                if i < 10 {
                    s.page(6);
                    s.experience.section = if i == 9 { None } else { Some(i) };
                } else {
                    s.page(4);
                    s.experience.lab.tab = [
                        Tab::Compare,
                        Tab::Reports,
                        Tab::Ask,
                        Tab::Library,
                        Tab::Compare,
                    ][i - 10];
                    s.experience.lab.split = i == 14;
                }
            });
            rt.frame(0.);
            for e in rt.elements().iter().filter(|e| !e.exiting) {
                assert!(e.rect.into_iter().all(f32::is_finite));
                assert!(
                    e.rect[0] + e.rect[2] <= size.0 + 1.,
                    "{size:?} section {i} {:?} {:?} {:?}",
                    e.key,
                    e.text,
                    e.rect
                );
            }
        }
        assert_eq!(rt.state.bridge.pending_count(), 0);
    }
}

#[test]
fn reviewed_export_and_custom_tags_survive_library_navigation() {
    let mut store = Store::load_in_memory();
    let r = record(0);
    store.data.sessions.push(r.clone());
    let (mut state, owner) =
        State::from_owned_session(EngineSession::temporary_fixture_store(store).unwrap());
    state.page(4);
    let mut rt = Runtime::new(state, view, (1280., 1024.), Env::new(true, 1.));
    rt.frame(0.);
    rt.click("lab-library");
    rt.frame(0.);
    rt.click("open-sample-0");
    rt.frame(0.);
    assert!(rt.find("lab-export").is_some());
    rt.click("lab-export");
    rt.frame(0.);
    assert_eq!(rt.state.experience.lab.review.as_deref(), Some("sample-0"));
    rt.click("lab-library");
    rt.frame(0.);
    assert!(rt.state.experience.lab.review.is_none());
    rt.update(|s, _| {
        s.page(6);
        s.experience.section = Some(1);
        s.experience.tag_for = "sample-0".into();
        s.experience.custom_tag = Some(TextEdit::new("Blue label"));
    });
    rt.frame(0.);
    rt.click("journal-tag-add");
    rt.frame(0.);
    assert_eq!(
        crate::flow::journal_entry(&rt.state.experience, "sample-0").tags,
        ["Blue label"]
    );
    rt.update(|s, _| s.page(4));
    rt.frame(0.);
    rt.click("lab-library");
    rt.frame(0.);
    assert!(
        rt.state.experience.lab.library[0]
            .search
            .contains("blue label")
    );
    assert_eq!(rt.state.bridge.owned_session_detail("sample-0"), Some(r));
    drop(rt);
    owner.shutdown(Duration::from_secs(3)).unwrap();
}

#[test]
fn reminders_ignore_old_history_and_fire_once_after_a_new_result() {
    let mut snap = dewpoint_core::snapshot::Snapshot::default();
    let r = record(0);
    snap.sessions.push(SessionSummary::from(&r));
    let mut state = State::from_preview_snapshot(snap.clone());
    state.experience.prefs["default"]["breaks"] = json!(1);
    state.experience.key = "default".into();
    let mut rt = Runtime::new(state, view, (1080., 700.), Env::new(true, 1.));
    rt.update(|s, tx| {
        tick(s, tx);
    });
    assert!(rt.state.experience.break_reminder.as_ref().unwrap().2);
    let next = record(1);
    snap.sessions.insert(0, SessionSummary::from(&next));
    snap.last_result = Some(next);
    rt.update(move |s, tx| {
        s.bridge = crate::ui_backend::UiBackend::preview_with_snapshot(snap.clone());
        tick(s, tx);
        let reminder = s.experience.break_reminder.as_mut().unwrap();
        assert!(!reminder.2);
        reminder.1 = Instant::now() - Duration::from_secs(901);
        tick(s, tx);
        assert!(
            s.action_note
                .take()
                .is_some_and(|v| v.contains("Break reminder"))
        );
        tick(s, tx);
        assert!(s.action_note.is_none());
    });
}

#[test]
fn known_library_links_ratings_maintenance_filters_and_evidence() {
    let Some(out) = std::env::var_os("DEWPOINT_REVIEW_EXPORT") else {
        return;
    };
    let out = std::path::PathBuf::from(out);
    assert_eq!(dewpoint_core::store::data_dir(), out);
    assert!(!out.join("store.json").exists());
    let mut store = Store::load_in_memory();
    let first = Local::now()
        .date_naive()
        .with_day(1)
        .unwrap()
        .checked_sub_months(Months::new(1))
        .unwrap();
    for i in 0..6 {
        let mut r = record(i);
        let day = first.with_day(i as u32 + 1).unwrap();
        r.started_at = day
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_local_timezone(Local)
            .single()
            .unwrap()
            .to_rfc3339();
        r.ended_at = r.started_at.clone();
        r.target_temp_f = if i < 3 { 460. } else { 490. };
        r.device_serial = "test-device".into();
        r.device_name = "Local test".into();
        r.chamber = Some(dewpoint_core::fields::ChamberType::ThreeD);
        r.battery_start = Some(90);
        r.battery_end = Some(if i < 3 { 86 } else { 88 });
        let sc = r.score.as_mut().unwrap();
        sc.metrics.samples = 7;
        sc.metrics.overshoot_f = if i == 4 { 28. } else { 2. };
        sc.metrics.stability_f = if i < 3 { 9. } else { 3. };
        sc.total = 70. + i as f64;
        store.data.sessions.push(r);
    }
    let (mut state, owner) =
        State::from_owned_session(EngineSession::temporary_fixture_store(store).unwrap());
    state.page(4);
    state.experience.prefs["device:test-device"]["service_log"] =
        json!([{"at":format!("{} 12:00",first.with_day(3).unwrap())}]);
    for i in 0..6 {
        state.experience.prefs["ratings"][format!("sample-{i}")]["Overall"] =
            json!(if i < 3 { 1 } else { 5 });
    }
    let mut rt = Runtime::new(state, view, (1440., 1200.), Env::new(true, 1.));
    rt.frame(0.);
    for key in ["lab-reports", "report-Month", "report-prev", "experience-report_detail"] {
        rt.click(key);
        rt.frame(0.);
    }
    let texts = |rt: &Runtime<State>| {
        rt.elements()
            .iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| e.text.clone())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let result = texts(&rt);
    for term in [
        "72.5 pts (n=6)",
        "460.0°F (n=3)",
        "490.0°F (n=3)",
        "4.0 pp (n=2)",
        "2.0 pp (n=3)",
    ] {
        assert!(result.contains(term), "missing {term}: {result}");
    }
    rt.click("lab-ask");
    rt.update(|s, _| {
        s.experience.lab.question = Some(TextEdit::new("Unusual overshoot last month"))
    });
    rt.frame(0.);
    assert!(texts(&rt).contains("1 above the review threshold"));
    assert!(rt.find("open-sample-4").is_some());
    assert!(rt.find("open-sample-0").is_none());
    for key in ["lab-library", "lab-filters", "lab-chamber", "lab-rating"] {
        rt.click(key);
        rt.frame(0.);
    }
    assert!(rt.find("open-sample-0").is_some());
    assert!(rt.find("open-sample-4").is_none());
    for key in ["open-sample-0", "lab-export", "lab-export"] {
        rt.click(key);
        rt.frame(0.);
    }
    let path = std::fs::read_dir(out.join("reports"))
        .unwrap()
        .find_map(|e| e.ok().map(|f| f.path()))
        .unwrap();
    let raw = std::fs::read_to_string(path).unwrap();
    assert!(
        raw.contains("<animate") && !raw.contains("test-device") && !raw.contains("Local test")
    );
    drop(rt);
    owner.shutdown(Duration::from_secs(3)).unwrap();
}


fn memo_library(rows: usize) -> Library {
    let x = Experience::default();
    let today = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
    (0..rows).map(|i| {
        let mut r = SessionRecord::new(format!("cache-{i}"), "2026-12-29T12:00:00Z", "fixture");
        r.profile_name = if i % 3 == 0 { "Fresh Glacier" } else { "Opaque Sunset" }.into();
        r.device_name = if i % 2 == 0 { "Fixture A" } else { "Fixture B" }.into();
        if i % 5 == 0 { r.kind = dewpoint_core::scoring::SessionKind::Curve; }
        let mut entry = Entry::new((&r).into(), &x);
        entry.day = today.checked_sub_days(Days::new((i % 40) as u64));
        entry
    }).collect()
}

// Deliberately retains the pre-cache filter expression as a separate oracle.
fn reference_filter(entries: &[Entry], q: FilterQuery<'_>, rating: impl Fn(&str) -> Option<u64>) -> Vec<usize> {
    let words = q.text.to_lowercase();
    let terms: Vec<_> = words.split_whitespace().collect();
    let start = match q.period {
        1 => q.today.checked_sub_days(Days::new(6)),
        2 => q.today.checked_sub_days(Days::new(29)),
        _ => None,
    };
    entries.iter().enumerate().filter(|(_,e)| { let r = e.row();
        (q.kind == 0 || (q.kind == 1) == (r.kind == dewpoint_core::scoring::SessionKind::Profile))
        && (q.device.is_empty() || q.device == e.device)
        && (q.chamber.is_empty() || q.chamber == e.chamber())
        && (q.rating == 0 || rating(&r.id) == Some(q.rating))
        && (q.date.is_none() || q.date == e.day)
        && start.is_none_or(|a| e.day.is_some_and(|d| d >= a && d <= q.today))
        && terms.iter().all(|w| e.search.contains(w))
    }).map(|(i,_)|i).collect()
}

#[test]
fn library_memoization_matches_filters_and_never_reuses_changed_projection() {
    let today = NaiveDate::from_ymd_opt(2026,12,29).unwrap();
    let base = FilterQuery { text:"", kind:0, device:"", chamber:"", rating:0,
        period:0, date:None, today };
    for rows in [20,300,2000] {
        let lib = memo_library(rows);
        let device = lib[0].device.clone();
        let q = [base, FilterQuery{text:"FRESH glacier",..base}, FilterQuery{kind:1,..base},
            FilterQuery{kind:2,..base}, FilterQuery{device:&device,..base},
            FilterQuery{chamber:"Unrecorded",..base}, FilterQuery{period:1,..base},
            FilterQuery{period:2,..base}, FilterQuery{period:1,today:today.succ_opt().unwrap(),..base},
            FilterQuery{date:Some(today),..base}, FilterQuery{text:"fresh glacier",kind:1,period:1,..base}];
        for query in q {
            let result = lib.filtered(query, |_|None);
            assert_eq!(result.as_ref(), reference_filter(&lib,query,|_|None));
            assert!(std::sync::Arc::ptr_eq(&result,&lib.filtered(query,|_|None)));
        }
        let filtered = FilterQuery {rating:5,..base};
        let current = lib.filtered(filtered, |id| (id=="cache-0").then_some(5));
        assert_eq!(current.as_ref(), &[0]);
        let changed = lib.filtered(filtered, |id| (id=="cache-1").then_some(5));
        assert_eq!(changed.as_ref(), &[1]);
        // Identical entry count and first ID, revised indexed journal/search text.
        let query = FilterQuery{text:"uniquely revised",..base};
        let old = lib.filtered(query,|_|None);
        assert!(old.is_empty());
        let mut new_entries = memo_library(rows).entries;
        new_entries[1].search.push_str(" uniquely revised");
        let replaced: Library = new_entries.into_iter().collect();
        let now = replaced.filtered(query,|_|None);
        assert_eq!(now.as_ref(), &[1]);
        assert!(!std::sync::Arc::ptr_eq(&old,&now));
    }
    let too_long = "x".repeat(MAX_CACHED_FILTER_BYTES+1);
    let lib = memo_library(20);
    assert!(lib.filtered(FilterQuery{text:&too_long,..base},|_|None).is_empty());
    assert!(lib.cache.borrow().is_none());
}

#[test]
#[ignore = "explicit device-free microbenchmark; timings are not assertions"]
fn library_memoization_cpu_receipt() {
    use std::hint::black_box;
    let today = NaiveDate::from_ymd_opt(2026,12,29).unwrap();
    let q = FilterQuery { text:"fresh glacier", kind:1, device:"", chamber:"", rating:0,
        period:1, date:None, today };
    for rows in [20,300,2000] {
        let lib = memo_library(rows);
        assert_eq!(lib.filtered(q,|_|None).as_ref(),reference_filter(&lib,q,|_|None));
        let iterations = 4000;
        let start = Instant::now();
        for _ in 0..iterations { black_box(filter_indices(black_box(&lib),black_box(q),|_|None)); }
        let baseline = start.elapsed();
        let start = Instant::now();
        for _ in 0..iterations { black_box(lib.filtered(black_box(q),|_|None)); }
        let warm = start.elapsed();
        println!("library rows={rows} n={iterations} baseline_ns={} memoized_ns={}",
            baseline.as_nanos()/iterations,warm.as_nanos()/iterations);
    }
}
