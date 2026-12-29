//! Device-free projection cost fixtures: generated history only, no real data or radio.
use dewpoint_core::{engine::{Engine, Op}, scoring::TracePoint, session::SessionRecord, store::Store};
use std::{hint::black_box, time::{Duration, Instant}};

fn synthetic_store(records: usize, points: usize) -> Store {
    let mut store = Store::load_in_memory();
    for i in 0..records {
        let mut record = SessionRecord::new(format!("synthetic-{i}"),
            "2026-01-01T12:00:00Z", "2026-01-01T12:01:00Z");
        record.profile_name = format!("Synthetic profile {}", i % 4);
        record.planned_duration_s = 60.;
        record.target_temp_f = 500.;
        record.trace = (0..points).map(|j| TracePoint {
            t: j as f64 * 60. / points.max(1) as f64,
            target_f: 500., actual_f: 500. + (j % 9) as f64 - 4.,
        }).collect();
        record.finalize();
        // Exercise compatibility calculations for historical score-bearing records
        // without reading any saved user history or claiming a real measurement.
        if i % 2 == 0 {
            let score = record.score.as_mut().unwrap();
            score.scoring_version = 2;
            score.measurement = None;
            score.grade = "A".into();
            score.total = 80.;
            score.xp = 10;
        }
        store.data.sessions.push(record);
    }
    store
}

async fn assert_projection(engine: &Engine, count: usize) {
    let s = engine.snapshot();
    assert_eq!(s.stats.total_sessions as usize, count);
    assert_eq!(s.sessions.len(), count.min(300));
    assert!(s.daily.retired);
    assert!(s.device.is_none() && s.carta.is_none());
    // SetApiStatus publishes an engine-owned presentation value only; it does
    // not bind any listener, make an external request or change a real device.
    engine.call(Op::SetApiStatus { running: false, port: 8137 }).await.unwrap();
    let now = engine.snapshot();
    assert_eq!(now.stats.total_sessions, s.stats.total_sessions);
    assert_eq!(now.sessions, s.sessions);
    assert_eq!(now.stats, s.stats);
    assert!(now.daily.retired && now.device.is_none());
}

#[tokio::test]
async fn synthetic_projection_initial_and_refreshed_history_agree() {
    for count in [0, 300, 2000] {
        let engine = Engine::spawn(synthetic_store(count, 20));
        assert_projection(&engine, count).await;
    }
}

// Explicit opt-in benchmark, never a CI timing threshold: call-to-snapshot
// includes enqueue, actor dispatch and full projection. No radio or disk I/O.
#[tokio::test]
#[ignore = "device-free CPU timing, run explicitly in an idle test environment"]
async fn projection_cost_synthetic_history() {
    for count in [0, 300, 2000] {
        let store = synthetic_store(count, 20);
        let start = Instant::now();
        let engine = Engine::spawn(store);
        let initial = start.elapsed();
        assert_projection(&engine, count).await;
        for _ in 0..10 {
            engine.call(Op::SetApiStatus { running: false, port: 8137 }).await.unwrap();
            black_box(engine.snapshot());
        }
        let mut samples = Vec::with_capacity(100);
        for _ in 0..100 {
            let start = Instant::now();
            engine.call(Op::SetApiStatus { running: false, port: 8137 }).await.unwrap();
            black_box(engine.snapshot());
            samples.push(start.elapsed());
        }
        samples.sort_unstable();
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        println!("records={count} points_per_record=20 initial_ms={:.3} median_ms={:.3} p95_ms={:.3}",
            ms(initial), ms(samples[49]), ms(samples[94]));
    }
}

// Explicit device-free disk timing. Uses a new temporary folder and never
// reads or writes the real application store. No synthetic stall claims.
#[test]
#[ignore = "device-free disk timing, run explicitly in an idle test environment"]
fn persistence_cost_synthetic_history() {
    let unique = format!("dewpoint-projection-bench-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos());
    let folder = std::env::temp_dir().join(unique);
    std::fs::create_dir(&folder).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }
    let _cleanup = Cleanup(folder.clone());
    for count in [0, 300, 2000] {
        let path = folder.join(format!("store-{count}.json"));
        let mut store = Store::load(&path);
        store.data = synthetic_store(count, 20).data;
        store.mark_dirty();
        store.save().unwrap();
        let mut clean = Vec::new();
        let mut dirty = Vec::new();
        for _ in 0..10 {
            let start = Instant::now();
            store.save_if_dirty().unwrap();
            clean.push(start.elapsed());
        }
        for i in 0..5 {
            store.data.settings.api_port = 8137 + i;
            store.mark_dirty();
            let start = Instant::now();
            store.save_if_dirty().unwrap();
            dirty.push(start.elapsed());
        }
        clean.sort_unstable(); dirty.sort_unstable();
        let ms = |d: Duration| d.as_secs_f64() * 1000.;
        assert_eq!(Store::load(&path).data.sessions.len(), count);
        assert_eq!(Store::load(&path).data.settings.api_port, 8141);
        println!("records={count} points_per_record=20 bytes={} clean_median_ms={:.6} dirty_median_ms={:.3}",
            std::fs::metadata(&path).unwrap().len(), ms(clean[4]), ms(dirty[2]));
    }
}
