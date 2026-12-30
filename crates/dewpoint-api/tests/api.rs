use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use dewpoint_core::engine::{Engine, Op};
use dewpoint_core::fields::Family;
use dewpoint_core::store::Store;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tower::ServiceExt;
use dewpoint_api::server::{handle_ws_command, ws_binary_reply, ws_handle_text, WS_COMMANDS};
use futures::{SinkExt, StreamExt};

fn test_engine() -> Engine {
    // The in-process device simulator is used only by the automated tests.
    std::env::set_var("DEWPOINT_ENABLE_SIMULATOR", "1");
    Engine::spawn(Store::load_in_memory())
}

fn test_app(engine: Engine) -> axum::Router {
    dewpoint_api::server::router_with_writes(engine, true)
}

struct TestStore(std::path::PathBuf);

impl TestStore {
    fn new(case: &str) -> Self {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("dewpoint-api-{case}-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir.join("store.json"))
    }
}

impl Drop for TestStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.with_added_extension("lock"));
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_dir(self.0.parent().unwrap());
    }
}

#[tokio::test]
async fn stale_settings_writes_fail_through_rest_and_websocket_without_changing_live_state() {
    let fixture = TestStore::new("settings");
    let path = &fixture.0;
    let mut writer = Store::load(path);
    writer.data.settings.theme = "before".into();
    writer.save().unwrap();
    let engine = Engine::spawn(Store::load(path));
    let app = test_app(engine.clone());
    let before = engine.snapshot();
    writer.data.settings.theme = "newest".into();
    writer.save().unwrap();
    let bytes = std::fs::read(path).unwrap();

    let patch = json!({"theme": "stale", "api_port": 9911});
    let (status, response) = call(&app, Method::PATCH, "/api/settings", Some(patch.clone())).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(response["error"].as_str().unwrap().contains("changed on disk"));
    assert!(handle_ws_command(&engine, "settings.patch", &patch).await.is_err());
    let snapshot = engine.snapshot();
    assert_eq!(snapshot.settings, before.settings);
    assert_eq!(snapshot.api.port, before.api.port);
    assert_eq!(engine.store_data().settings, before.settings);
    let warnings: Vec<_> = snapshot.activity.iter().filter(|item| item.kind == "storage").collect();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].message.contains("changed on disk"));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert!(!engine.update_store_recovery_clear());
}

#[tokio::test]
async fn busy_store_rejects_library_edits_and_clears_warning_after_retry() {
    let fixture = TestStore::new("library");
    let path = &fixture.0;
    let mut store = Store::load(path);
    store.save().unwrap();
    let engine = Engine::spawn(store);
    let app = test_app(engine.clone());
    let curve = json!({
        "id": "even", "name": "Even", "duration_s": 40.0,
        "keyframes": [{"t": 0.0, "temp_f": 420.0}, {"t": 20.0, "temp_f": 420.0}]
    });
    let show = demo_show("Evening");
    let lock = std::fs::File::open(path.with_added_extension("lock")).unwrap();
    lock.try_lock().unwrap();
    let curve_status = call(&app, Method::POST, "/api/curves", Some(curve.clone())).await.0;
    let show_status = call(&app, Method::POST, "/api/led/shows", Some(show.clone())).await.0;
    assert_eq!((curve_status, show_status), (StatusCode::INTERNAL_SERVER_ERROR, StatusCode::INTERNAL_SERVER_ERROR));
    assert!(engine.store_data().curves.is_empty());
    assert!(engine.store_data().led_shows.is_empty());
    assert!(engine.snapshot().activity.iter().any(|entry| entry.kind == "storage"));
    drop(lock);
    assert_eq!(call(&app, Method::POST, "/api/curves", Some(curve)).await.0, StatusCode::OK);
    assert!(engine.update_store_recovery_clear());
    assert!(engine.snapshot().activity.iter().all(|entry| entry.kind != "storage"));
    assert!(Store::load(path).data.led_shows.is_empty());
    assert_eq!(call(&app, Method::POST, "/api/led/shows", Some(show)).await.0, StatusCode::OK);
    let saved = Store::load(path);
    assert_eq!(saved.data.curves.len(), 1);
    assert_eq!(saved.data.led_shows.len(), 1);
    let lock = std::fs::File::open(path.with_added_extension("lock")).unwrap();
    lock.try_lock().unwrap();
    let original = saved.data.curves[0].clone();
    assert!(engine.call(Op::DeleteCurve { id: original.id.clone() }).await.is_err());
    assert!(engine.call(Op::ImportCurve { code: original.share_code() }).await.is_err());
    assert!(engine.call(Op::DeleteLedShow { id: saved.data.led_shows[0].id.clone() }).await.is_err());
    let library = engine.store_data();
    assert_eq!(library.curves, saved.data.curves);
    assert_eq!(library.counters.curves_imported, saved.data.counters.curves_imported);
    assert_eq!(library.led_shows, saved.data.led_shows);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_api_policy_denies_rest_and_websocket_mutations() {
    use tokio_tungstenite::tungstenite::Message as WsMsg;
    let engine = test_engine();
    let before = engine.snapshot();
    let app = dewpoint_api::router(engine.clone());
    assert_eq!(call(&app, Method::GET, "/api/snapshot", None).await.0, StatusCode::OK);
    for (method, path, body) in [
        (Method::POST, "/api/session/start", json!({"slot": 0})),
        (Method::POST, "/api/device/connect-demo", json!({"family": "peak"})),
        (Method::PATCH, "/api/settings", json!({"emergency_cutoff": false})),
        (Method::DELETE, "/api/sessions", json!({})),
    ] {
        let (status, result) = call(&app, method, path, Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {result}");
        assert!(result["error"].as_str().unwrap().contains("read-only"));
    }
    let server = dewpoint_api::ApiServer::start(engine.clone(), 0).await.unwrap();
    let url = format!("ws://127.0.0.1:{}/api/ws", server.port());
    let (mut socket, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let _initial = socket.next().await.unwrap().unwrap();
    socket.send(WsMsg::text(r#"{"cmd":"settings.patch","id":7,"settings":{"emergency_cutoff":false}}"#)).await.unwrap();
    let denied = reply(&next_ws_text(&mut socket).await);
    assert_eq!(denied["id"], 7);
    assert_eq!(denied["ok"], false);
    assert!(denied["error"].as_str().unwrap().contains("read-only"));
    socket.send(WsMsg::text(r#"{"cmd":"device.scan_status","id":8}"#)).await.unwrap();
    let permitted = reply(&next_ws_text(&mut socket).await);
    assert_eq!(permitted["ok"], true);
    assert_eq!(engine.snapshot().settings.emergency_cutoff, before.settings.emergency_cutoff);
    assert_eq!(engine.snapshot().connection.status, before.connection.status);
    let _ = socket.close(None).await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cached_profile_reads_report_family_capabilities_and_no_disconnected_defaults() {
    for family in ["peak", "proxy"] {
        let engine = test_engine();
        let app = test_app(engine);
        let (status, empty) = call(&app, Method::GET, "/api/profiles", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty["available"], false);
        assert_eq!(empty["profiles"], json!([]));
        assert!(empty["active_slot"].is_null());
        let (status, _) = call(&app, Method::GET, "/api/profiles/0", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = call(&app, Method::GET, "/api/profiles/4", None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, info) = call(&app, Method::GET, "/api/device/info", None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(info["device"].is_null() && info["profile_capabilities"].is_null());

        let (status, body) = call(&app, Method::POST, "/api/device/connect-demo", Some(json!({"family":family}))).await;
        assert_eq!(status, StatusCode::OK, "simulated connection: {body}");
        let snap = wait_snapshot(&app, 8, |s| s["connection"]["status"] == "connected").await;
        let (status, list) = call(&app, Method::GET, "/api/profiles", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list["available"], true);
        assert_eq!(list["readback_verified"], false);
        assert_eq!(list["profiles"], snap["profiles"]);
        assert_eq!(list["capabilities"]["boost_edit"], family == "peak");
        let (status, slot) = call(&app, Method::GET, "/api/profiles/2", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(slot["profile"], snap["profiles"][2]);
        assert_eq!(slot["readback_verified"], false);
        let (status, info) = call(&app, Method::GET, "/api/device/info", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(info["device"]["is_demo"], true);
        assert_eq!(info["device"]["family"], if family == "peak" { "Peak" } else { "Proxy" });
        assert_eq!(info["profile_capabilities"]["boost_edit"], family == "peak");
        let (status, _) = call(&app, Method::POST, "/api/device/disconnect", Some(json!({}))).await;
        assert_eq!(status, StatusCode::OK);
        let (status, empty) = call(&app, Method::GET, "/api/profiles", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty["profiles"], json!([]));
    }
}

async fn call(app: &axum::Router, method: Method, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = if let Some(b) = body {
        builder = builder.header("content-type", "application/json");
        Body::from(b.to_string())
    } else {
        Body::empty()
    };
    let res = app.clone().oneshot(builder.body(body).unwrap()).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).to_string() }));
    (status, json)
}

async fn wait_snapshot(app: &axum::Router, secs: u64, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let (status, snap) = call(app, Method::GET, "/api/snapshot", None).await;
        assert_eq!(status, StatusCode::OK);
        if pred(&snap) {
            return snap;
        }
        if Instant::now() > deadline {
            panic!("timed out; connection={} session={} activity={}", snap["connection"], snap["session"], snap["activity"]);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rest_api_full_demo_flow() {
    let engine = test_engine();
    let app = test_app(engine.clone());

    let (s, v) = call(&app, Method::GET, "/api/health", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["ok"], true);

    let (s, v) = call(&app, Method::GET, "/", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["name"], "Dewpoint API");

    // Disconnected actions fail with a clean error body.
    let (s, v) = call(&app, Method::POST, "/api/session/start", Some(json!({}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(v["error"].as_str().unwrap().contains("not connected"), "{v}");

    // Connect the demo device.
    let (s, _) = call(&app, Method::POST, "/api/device/connect-demo", Some(json!({ "family": "peak" }))).await;
    assert_eq!(s, StatusCode::OK);
    let snap = wait_snapshot(&app, 8, |s| s["connection"]["status"] == "connected").await;
    assert_eq!(snap["device"]["is_demo"], true);
    assert_eq!(snap["device"]["family"], "Peak");
    assert_eq!(snap["profiles"].as_array().unwrap().len(), 4);

    // Curves list includes the built-in presets.
    let (s, v) = call(&app, Method::GET, "/api/curves", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["curves"].as_array().unwrap().len() >= 10);

    // Create a custom curve, read it, share it, update it, delete it.
    let curve = json!({
        "id": "", "name": "API Ramp", "description": "created over REST",
        "keyframes": [{ "t": 0.0, "temp_f": 420.0, "interp": "smooth" }, { "t": 20.0, "temp_f": 500.0, "interp": "linear" }],
        "duration_s": 40.0, "tags": ["api"], "builtin": false, "created_at": ""
    });
    let (s, _) = call(&app, Method::POST, "/api/curves", Some(curve.clone())).await;
    assert_eq!(s, StatusCode::OK);
    let (_, list) = call(&app, Method::GET, "/api/curves", None).await;
    let created = list["curves"].as_array().unwrap().iter().find(|c| c["name"] == "API Ramp").expect("created curve").clone();
    let id = created["id"].as_str().unwrap().to_string();
    assert_eq!(id, "api-ramp");
    let (s, got) = call(&app, Method::GET, &format!("/api/curves/{id}"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(got["duration_s"], 40.0);
    let (s, share) = call(&app, Method::GET, &format!("/api/curves/{id}/share"), None).await;
    assert_eq!(s, StatusCode::OK);
    let code = share["code"].as_str().unwrap().to_string();
    assert!(code.starts_with("DEW1-"));
    let (s, _) = call(&app, Method::POST, &format!("/api/curves/{id}/shared"), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let mut edited = created.clone();
    edited["name"] = json!("API Ramp v2");
    edited["duration_s"] = json!(50.0);
    let (s, _) = call(&app, Method::PUT, &format!("/api/curves/{id}"), Some(edited)).await;
    assert_eq!(s, StatusCode::OK);
    let (_, got) = call(&app, Method::GET, &format!("/api/curves/{id}"), None).await;
    assert_eq!(got["name"], "API Ramp v2");
    assert_eq!(got["duration_s"], 50.0);
    // Import the share code as a new curve ("API Ramp 2" or similar).
    let (s, _) = call(&app, Method::POST, "/api/curves/import", Some(json!({ "code": code }))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, list) = call(&app, Method::GET, "/api/curves", None).await;
    let imported = list["curves"].as_array().unwrap().iter().find(|c| c["id"] == "api-ramp-2").expect("imported curve").clone();
    assert_ne!(imported["name"], "API Ramp v2");
    // Built-ins are protected.
    let (s, _) = call(&app, Method::DELETE, "/api/curves/step-down", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(&app, Method::DELETE, &format!("/api/curves/{id}"), None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&app, Method::DELETE, "/api/curves/api-ramp-2", None).await;
    assert_eq!(s, StatusCode::OK);

    // Edit a profile over REST.
    let (_, snap) = call(&app, Method::GET, "/api/snapshot", None).await;
    let mut prof = snap["profiles"][2].clone();
    prof["name"] = json!("REST Flavor");
    prof["temp_f"] = json!(460.0);
    let (s, _) = call(&app, Method::PUT, "/api/profiles/2", Some(prof)).await;
    assert_eq!(s, StatusCode::OK);
    let snap = wait_snapshot(&app, 3, |s| s["profiles"][2]["name"] == "REST Flavor").await;
    // The reported flash value is read back as f32 Celsius, then converted to Fahrenheit.
    assert!((snap["profiles"][2]["temp_f"].as_f64().unwrap() - 460.0).abs() < 0.001);

    // Start a session, boost it, stop it, and verify the scored record.
    let (s, _) = call(&app, Method::POST, "/api/session/start", Some(json!({ "slot": 0 }))).await;
    assert_eq!(s, StatusCode::OK);
    wait_snapshot(&app, 5, |s| s["session"]["active"] == true && s["live"]["heating"] == true).await;
    let (s, v) = call(&app, Method::POST, "/api/session/boost", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    wait_snapshot(&app, 14, |s| s["live"]["state"] == "active" && s["live"]["temp_f"].as_f64().unwrap() > 400.0).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (s, _) = call(&app, Method::POST, "/api/session/stop", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let snap = wait_snapshot(&app, 8, |s| s["sessions"].as_array().map(|a| !a.is_empty()).unwrap_or(false)).await;
    let score = &snap["last_result"]["score"];
    assert_eq!(score["scoring_version"], 3);
    assert_eq!(score["total"], 0.0);
    assert!(score["measurement"]["valid_samples"].as_u64().unwrap() > 0);
    assert_eq!(score["xp"], 0);
    assert!(snap["last_result"]["heater_power"].as_array().unwrap().iter().any(|p| p.is_number()));
    let sessions = snap["sessions"].as_array().unwrap().clone();
    assert_eq!(sessions.len(), 1);
    let sid = sessions[0]["id"].as_str().unwrap().to_string();
    let (s, detail) = call(&app, Method::GET, &format!("/api/sessions/{sid}"), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(detail["trace"].as_array().unwrap().len() >= 5);
    assert_eq!(detail["profile_name"], "Low & Slow");
    let (s, _) = call(&app, Method::GET, "/api/sessions/does-not-exist", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, Method::GET, "/api/curves/does-not-exist", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // CSV export of the recorded session.
    let (s, csv) = call(&app, Method::GET, "/api/sessions/export.csv", None).await;
    assert_eq!(s, StatusCode::OK);
    let text = csv["raw"].as_str().unwrap_or("");
    assert!(text.starts_with("id,started_at,ended_at,device,kind,title,grade,score"), "{text}");
    assert!(text.contains("Low & Slow"), "{text}");
    let mut lines = text.lines();
    let columns = lines.next().unwrap().split(',').collect::<Vec<_>>();
    let row = lines.next().unwrap().split(',').collect::<Vec<_>>();
    assert_eq!(columns.len(), row.len());
    let value = |name: &str| row[columns.iter().position(|c| *c == name).unwrap()];
    for field in ["grade", "score", "xp", "extraction_pct", "tags"] {
        assert_eq!(value(field), "", "legacy field: {field}");
    }
    assert_eq!(value("scoring_version"), "3");
    assert!(value("valid_samples").parse::<u32>().unwrap() > 0);
    let (_, ach) = call(&app, Method::GET, "/api/achievements", None).await;
    let first = ach["achievements"].as_array().unwrap().iter().find(|a| a["id"] == "first_dab").unwrap();
    assert_eq!(first["unlocked"], false);
    assert!(ach["level"]["level"].as_u64().unwrap() >= 1);
    assert_eq!(ach["stats"]["total_xp"], 0);

    // Dismiss the result modal.
    let (s, _) = call(&app, Method::POST, "/api/result/dismiss", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let snap = wait_snapshot(&app, 2, |s| s["last_result"].is_null()).await;
    assert!(snap["celebrations"].as_array().unwrap().is_empty());

    // Settings patch.
    let (s, _) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "auto_record": false }))).await;
    assert_eq!(s, StatusCode::OK);
    let (_, settings) = call(&app, Method::GET, "/api/settings", None).await;
    assert_eq!(settings["auto_record"], false);

    // Lantern endpoints and validation errors.
    let (s, _) = call(&app, Method::POST, "/api/lantern/start", Some(json!({ "kind": "nope" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(&app, Method::POST, "/api/lantern/start", Some(json!({ "kind": "aurora" }))).await;
    assert_eq!(s, StatusCode::OK);
    wait_snapshot(&app, 3, |s| s["lantern"]["active"] == true).await;
    let (s, _) = call(&app, Method::POST, "/api/lantern/stop", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&app, Method::POST, "/api/session/select", Some(json!({ "slot": 9 }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Delete a session and export.
    let (s, _) = call(&app, Method::DELETE, &format!("/api/sessions/{sid}"), None).await;
    assert_eq!(s, StatusCode::OK);
    let snap = wait_snapshot(&app, 2, |s| s["sessions"].as_array().unwrap().is_empty()).await;
    assert!(snap["last_result"].is_null());
    let (s, export) = call(&app, Method::GET, "/api/export", None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(export["version"].is_number());

    // Disconnect.
    let (s, _) = call(&app, Method::POST, "/api/device/disconnect", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    wait_snapshot(&app, 3, |s| s["connection"]["status"] == "disconnected").await;

    // Engine handle still works directly (shared store).
    engine.call(Op::ConnectSimulator { family: Family::Proxy }).await.unwrap();
    wait_snapshot(&app, 8, |s| s["connection"]["status"] == "connected" && s["device"]["family"] == "Proxy").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_server_binds_ephemeral_port_and_stops() {
    let engine = test_engine();
    let server = dewpoint_api::ApiServer::start(engine, 0).await.unwrap();
    let port = server.port();
    assert!(port > 0);
    // Raw HTTP/1.1 request against the live socket.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream
        .write_all(b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(text.contains("\"ok\":true"), "{text}");
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extended_read_and_curve_tools() {
    let engine = test_engine();
    let app = test_app(engine.clone());

    for path in ["/api/telemetry", "/api/stats", "/api/activity", "/api/devices", "/api/openapi.json", "/api/curves/stop"] {
        let method = if path == "/api/curves/stop" { Method::POST } else { Method::GET };
        let (s, v) = call(&app, method, path, if path == "/api/curves/stop" { Some(json!({})) } else { None }).await;
        if path == "/api/curves/stop" {
            // Not connected -> clean 409 error body.
            assert_eq!(s, StatusCode::CONFLICT, "{path}: {v}");
        } else {
            assert_eq!(s, StatusCode::OK, "{path}: {v}");
        }
    }
    let (_, t) = call(&app, Method::GET, "/api/telemetry", None).await;
    assert_eq!(t["connection"]["status"], "disconnected");
    assert!(t["live"]["state"].is_string());
    assert!(t.get("carta").is_some_and(serde_json::Value::is_null));
    let (_, st) = call(&app, Method::GET, "/api/stats", None).await;
    assert_eq!(st["stats"]["total_sessions"], 0);
    assert!(st["level"]["level"].as_u64().unwrap() >= 1);
    let (_, dev) = call(&app, Method::GET, "/api/devices", None).await;
    assert!(dev["connected"].is_null());
    assert!(dev.get("carta").is_some_and(serde_json::Value::is_null));
    let (_, spec) = call(&app, Method::GET, "/api/openapi.json", None).await;
    assert_eq!(spec["openapi"], "3.0.3");
    assert!(spec["paths"]["/api/ws"].is_object());
    assert!(spec["paths"]["/api/curves/validate"].is_object());
    let telemetry_help = spec["paths"]["/api/telemetry"]["get"]["description"].as_str().unwrap();
    assert!(telemetry_help.contains("carta.sample.battery_percent"));
    assert!(telemetry_help.contains("null for an unavailable value"));
    assert!(telemetry_help.contains("carta.sample.reported_setting_f"));
    assert!(telemetry_help.contains("carta.sample.charging"));
    assert!(telemetry_help.contains("carta.sample.selection"));

    // Curve validation
    let good = json!({
        "id": "", "name": "Valid", "keyframes": [{ "t": 0.0, "temp_f": 420.0, "interp": "smooth" }, { "t": 20.0, "temp_f": 500.0, "interp": "linear" }],
        "duration_s": 40.0, "tags": [], "builtin": false, "created_at": ""
    });
    let (s, v) = call(&app, Method::POST, "/api/curves/validate", Some(good.clone())).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["valid"], true);
    let mut bad = good.clone();
    bad["keyframes"][1]["temp_f"] = json!(700.0);
    let (s, v) = call(&app, Method::POST, "/api/curves/validate", Some(bad)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["valid"], false);
    assert!(v["error"].is_string());

    // Sampling a saved curve and an unsaved curve object.
    let (s, v) = call(&app, Method::GET, "/api/curves/cold-start/sample?points=11", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["points"].as_array().unwrap().len(), 11);
    assert_eq!(v["points"][0]["temp_f"], 430.0);
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "curve": good, "points": 5 }))).await;
    assert_eq!(s, StatusCode::OK);
    let pts = v["points"].as_array().unwrap();
    assert_eq!(pts.len(), 5);
    assert_eq!(pts[0]["temp_f"], 420.0);
    assert_eq!(pts[4]["t"], 40.0);
    assert_eq!(pts[4]["temp_f"], 500.0);
    let (s, _) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "id": "nope" }))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Duplicate a built-in preset into a custom copy with unique name and id.
    let (s, dup) = call(&app, Method::POST, "/api/curves/cold-start/duplicate", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(dup["name"], "Cold Start copy");
    assert_eq!(dup["id"], "cold-start-copy");
    assert_eq!(dup["builtin"], false);
    let (s, dup2) = call(&app, Method::POST, "/api/curves/cold-start/duplicate", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(dup2["name"], "Cold Start 2 copy");
    assert_eq!(dup2["id"], "cold-start-2-copy");
    let (s, _) = call(&app, Method::DELETE, "/api/curves/cold-start-copy", None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&app, Method::DELETE, "/api/curves/cold-start-2-copy", None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&app, Method::POST, "/api/curves/nope/duplicate", Some(json!({}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, Method::DELETE, "/api/curves/step-down", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(&app, Method::DELETE, "/api/curves/ghost-curve", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}


#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daily_challenge_endpoint_and_snapshot() {
    let engine = test_engine();
    let app = test_app(engine.clone());

    let (s, d) = call(&app, Method::GET, "/api/daily", None).await;
    assert_eq!(s, StatusCode::OK, "{d}");
    for key in ["date", "id", "title", "description", "icon"] {
        let val = d[key].as_str().unwrap_or_else(|| panic!("missing string field {key}: {d}"));
        assert!(!val.is_empty(), "empty field {key}: {d}");
        assert!(val.is_ascii(), "non-ASCII field {key}: {val}");
    }
    assert_eq!(d["date"].as_str().unwrap().len(), 10, "{d}");
    assert_eq!(d["date"].as_str().unwrap().chars().nth(4), Some('-'));
    let goal = d["goal"].as_f64().expect("goal number");
    assert_eq!(goal, 0.0, "{d}");
    assert_eq!(d["retired"], true);
    assert_eq!(d["unit"], "");
    assert_eq!(d["progress"].as_f64().unwrap(), 0.0);
    assert_eq!(d["completed"], false);
    assert_eq!(d["streak"].as_u64().unwrap(), 0);
    assert_eq!(d["reward_xp"].as_u64().unwrap(), 0, "{d}");
    assert!(d["icon"].as_str().unwrap().chars().all(|c| c.is_ascii_uppercase() || c == '_'));

    // Snapshot carries the same challenge, and /api/stats includes daily + completed dates.
    let (s, snap) = call(&app, Method::GET, "/api/snapshot", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(snap["daily"], d);
    let (s, st) = call(&app, Method::GET, "/api/stats", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(st["daily"], d);
    assert_eq!(st["challenges_completed"], json!([]));

    // New ritual achievements are exposed with zero progress on a fresh store.
    let (s, ach) = call(&app, Method::GET, "/api/achievements", None).await;
    assert_eq!(s, StatusCode::OK);
    let list = ach["achievements"].as_array().unwrap();
    let daily_ritual = list.iter().find(|a| a["id"] == "daily_ritual").expect("daily_ritual achievement");
    assert_eq!(daily_ritual["name"], "Daily Ritual");
    assert_eq!(daily_ritual["goal"], 1.0);
    assert_eq!(daily_ritual["unlocked"], false);
    let seven = list.iter().find(|a| a["id"] == "seven_day_ritual").expect("seven_day_ritual achievement");
    assert_eq!(seven["name"], "Seven Day Ritual");
    assert_eq!(seven["goal"], 7.0);

    // OpenAPI advertises the endpoint under the game tag.
    let (s, spec) = call(&app, Method::GET, "/api/openapi.json", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(spec["info"]["version"], "0.3.0");
    assert!(spec["paths"]["/api/daily"]["get"].is_object(), "{spec}");
    assert_eq!(spec["paths"]["/api/daily"]["get"]["tags"], json!(["game"]));
}


#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn origin_guard_and_quick_temp_field() {
    let engine = test_engine();
    let app = test_app(engine);
    // Non-browser request (no Origin) is allowed.
    let (s, _) = call(&app, Method::GET, "/api/health", None).await;
    assert_eq!(s, StatusCode::OK);
    // A hostile website origin is rejected before hitting any handler.
    let req = Request::builder().method(Method::GET).uri("/api/snapshot").header("origin", "https://evil.example").body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    // Localhost origins are allowed and receive CORS headers.
    let req = Request::builder().method(Method::GET).uri("/api/health").header("origin", "http://localhost:3000").body(Body::empty()).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get("access-control-allow-origin").and_then(|v| v.to_str().ok()), Some("http://localhost:3000"));
    // quick-temp rejects non-finite values (validation happens before the device check).
    let req = Request::builder().method(Method::POST).uri("/api/device/quick-temp").header("content-type", "application/json").body(Body::from("{\"temp_f\": null}")).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    // quick-temp accepts the documented temp_f key (fails with 409 not connected, not 400).
    let (s, v) = call(&app, Method::POST, "/api/device/quick-temp", Some(json!({ "temp_f": 490.0 }))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
}


async fn raw_call(app: &axum::Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

fn header_str<'a>(headers: &'a axum::http::HeaderMap, name: &str) -> &'a str {
    headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn reply(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not a JSON reply: {e}: {text}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_routes_and_methods_return_json_errors() {
    let engine = test_engine();
    let app = test_app(engine);

    let (s, v) = call(&app, Method::GET, "/api/does-not-exist", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(v, json!({ "error": "not found" }));

    let (s, v) = call(&app, Method::POST, "/api/health", None).await;
    assert_eq!(s, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(v, json!({ "error": "method not allowed" }));

    let (s, v) = call(&app, Method::DELETE, "/api/snapshot", None).await;
    assert_eq!(s, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(v["error"], "method not allowed");

    let (s, v) = call(&app, Method::POST, "/", None).await;
    assert_eq!(s, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(v["error"], "method not allowed");

    let (s, v) = call(&app, Method::GET, "/api/curves/cold-start/stop", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(v["error"], "not found");

    // 405 is JSON, typed as JSON and marked no-store.
    let req = Request::builder().method(Method::POST).uri("/api/health").body(Body::empty()).unwrap();
    let (status, headers, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(header_str(&headers, "content-type").starts_with("application/json"));
    assert_eq!(header_str(&headers, "cache-control"), "no-store");
    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["error"], "method not allowed");

    // GET / and /api/health are unchanged.
    let (s, v) = call(&app, Method::GET, "/", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["name"], "Dewpoint API");
    let (s, v) = call(&app, Method::GET, "/api/health", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["ok"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn json_body_rejections_are_json_and_responses_not_cached() {
    let engine = test_engine();
    let app = test_app(engine);

    // Success responses carry Cache-Control: no-store.
    let req = Request::builder().method(Method::GET).uri("/api/health").body(Body::empty()).unwrap();
    let (status, headers, _) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header_str(&headers, "cache-control"), "no-store");

    // Invalid JSON syntax -> 400 JSON.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/device/connect")
        .header("content-type", "application/json")
        .body(Body::from("{not json"))
        .unwrap();
    let (status, headers, bytes) = raw_call(&app, req).await;
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    assert!(header_str(&headers, "content-type").starts_with("application/json"));
    assert_eq!(header_str(&headers, "cache-control"), "no-store");
    let msg = v["error"].as_str().unwrap();
    assert!(msg.starts_with("invalid JSON: "), "{v}");
    assert!(!msg.contains("Failed to parse"), "{v}");

    // Wrong JSON type or missing field -> 422 JSON.
    let (s, v) = call(&app, Method::POST, "/api/device/connect", Some(json!({ "id": 42 }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].as_str().unwrap().starts_with("invalid request body: "), "{v}");
    let (s, v) = call(&app, Method::POST, "/api/device/connect", Some(json!({}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].as_str().unwrap().starts_with("invalid request body: "), "{v}");

    // Missing or wrong content type -> 415 JSON, even with a body.
    let req = Request::builder().method(Method::POST).uri("/api/device/connect").body(Body::from("{\"id\":\"x\"}")).unwrap();
    let (status, headers, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(header_str(&headers, "content-type").starts_with("application/json"));
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v["error"].as_str().unwrap().contains("application/json"), "{v}");
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/device/connect")
        .header("content-type", "text/plain")
        .body(Body::from("{\"id\":\"x\"}"))
        .unwrap();
    let (status, _, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert!(serde_json::from_slice::<Value>(&bytes).unwrap()["error"].is_string());

    // Empty body with a JSON content type -> 400 JSON.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/device/connect")
        .header("content-type", "application/json")
        .body(Body::empty())
        .unwrap();
    let (status, _, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(serde_json::from_slice::<Value>(&bytes).unwrap()["error"].as_str().unwrap().starts_with("invalid JSON: "));

    // Oversized body -> 413 JSON (over the 256 KiB limit).
    let big = format!("{{\"id\":\"{}\"}}", "a".repeat(300 * 1024));
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/device/connect")
        .header("content-type", "application/json")
        .body(Body::from(big))
        .unwrap();
    let (status, headers, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(header_str(&headers, "content-type").starts_with("application/json"));
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v["error"].as_str().unwrap().contains("too large"), "{v}");

    // Oversized raw curve body is rejected before parsing as well.
    let huge_curve = json!({
        "id": "", "name": "Huge", "duration_s": 60.0,
        "keyframes": [{ "t": 0.0, "temp_f": 450.0 }, { "t": 60.0, "temp_f": 480.0 }],
        "description": "x".repeat(300 * 1024)
    })
    .to_string();
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/curves")
        .header("content-type", "application/json")
        .body(Body::from(huge_curve))
        .unwrap();
    let (status, _, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(serde_json::from_slice::<Value>(&bytes).unwrap()["error"].as_str().unwrap().contains("too large"));

    // Numeric extremes: brightness 0..=255 and typed numeric fields.
    for body in [json!({ "value": 300 }), json!({ "value": -1 }), json!({ "value": "high" }), json!({ "value": 1.5 })] {
        let (s, v) = call(&app, Method::POST, "/api/device/brightness", Some(body.clone())).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {v}");
        assert!(v["error"].as_str().unwrap().contains("invalid request body"), "{body}: {v}");
    }
    let (s, v) = call(&app, Method::POST, "/api/device/quick-temp", Some(json!({ "temp_f": "hot" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    let (s, v) = call(&app, Method::POST, "/api/session/add-temp", Some(json!({ "delta_f": "x" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    let (s, v) = call(&app, Method::POST, "/api/session/add-time", Some(json!({}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("delta_s"), "{v}");

    // Overlong device id fits the body limit but fails id validation.
    let long_id = "a".repeat(300);
    let (s, v) = call(&app, Method::POST, "/api/device/connect", Some(json!({ "id": long_id }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("invalid device id"), "{v}");

    // connect-demo keeps accepting an omitted body when the simulator is enabled.
    let (s, _) = call(&app, Method::POST, "/api/device/connect-demo", None).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn path_query_validation_and_sampling_limits() {
    let engine = test_engine();
    let app = test_app(engine);

    let long_id = "a".repeat(65);
    let cases: Vec<(Method, String)> = vec![
        (Method::GET, format!("/api/curves/{long_id}")),
        (Method::DELETE, format!("/api/curves/{long_id}")),
        (Method::POST, format!("/api/curves/{long_id}/run")),
        (Method::GET, format!("/api/curves/{long_id}/share")),
        (Method::GET, format!("/api/sessions/{long_id}")),
        (Method::DELETE, format!("/api/sessions/{long_id}")),
        (Method::GET, "/api/curves/bad%01id".to_string()),
        (Method::GET, "/api/sessions/bad%01id".to_string()),
    ];
    for (method, path) in cases {
        let (s, v) = call(&app, method, &path, None).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{path}: {v}");
        assert!(v["error"].as_str().unwrap_or("").contains("invalid"), "{path}: {v}");
    }
    // 64 characters is within the limit and resolves as a normal not-found.
    let id64 = "a".repeat(64);
    let (s, v) = call(&app, Method::GET, &format!("/api/curves/{id64}"), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    let (s, v) = call(&app, Method::GET, &format!("/api/sessions/{id64}"), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");

    // Oversized id on a body-carrying PUT is rejected before the body is read.
    let req = Request::builder()
        .method(Method::PUT)
        .uri(format!("/api/curves/{}", "a".repeat(65)))
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let (status, headers, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(header_str(&headers, "content-type").starts_with("application/json"));
    assert!(serde_json::from_slice::<Value>(&bytes).unwrap()["error"].as_str().unwrap().contains("invalid id"));

    // Profile slot path: non-numeric or out of range -> JSON 400 before body parsing.
    for path in ["/api/profiles/abc", "/api/profiles/4", "/api/profiles/300"] {
        let req = Request::builder()
            .method(Method::PUT)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let (status, headers, bytes) = raw_call(&app, req).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
        assert!(header_str(&headers, "content-type").starts_with("application/json"));
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(v["error"].as_str().unwrap().contains("slot"), "{path}: {v}");
    }
    // Valid slot with an empty profile reaches body validation.
    let (s, v) = call(&app, Method::PUT, "/api/profiles/0", Some(json!({}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].as_str().unwrap().contains("invalid request body"));

    // Session and device slot bounds are validated by the API.
    for body in [json!({ "slot": 4 }), json!({ "slot": 9 }), json!({ "slot": -1 }), json!({ "slot": "x" })] {
        let (s, v) = call(&app, Method::POST, "/api/session/select", Some(body.clone())).await;
        assert!(s == StatusCode::BAD_REQUEST || s == StatusCode::UNPROCESSABLE_ENTITY, "{body}: {s} {v}");
        assert!(v["error"].is_string(), "{body}: {v}");
    }
    let (s, v) = call(&app, Method::POST, "/api/session/select", Some(json!({ "slot": 9 }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let (s, v) = call(&app, Method::POST, "/api/session/start", Some(json!({ "slot": 4 }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let (s, v) = call(&app, Method::POST, "/api/device/ready-slot", Some(json!({ "slot": 4 }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");

    // Sample point counts clamp to 2..=500 with a default of 60.
    let (s, v) = call(&app, Method::GET, "/api/curves/cold-start/sample", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["points"].as_array().unwrap().len(), 60);
    let (s, v) = call(&app, Method::GET, "/api/curves/cold-start/sample?points=1", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["points"].as_array().unwrap().len(), 2, "{v}");
    let (s, v) = call(&app, Method::GET, "/api/curves/cold-start/sample?points=9999", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["points"].as_array().unwrap().len(), 500, "{v}");
    let (s, v) = call(&app, Method::GET, "/api/curves/cold-start/sample?points=abc", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].is_string(), "{v}");

    let good = json!({
        "id": "", "name": "Clamp", "keyframes": [{ "t": 0.0, "temp_f": 420.0, "interp": "smooth" }, { "t": 20.0, "temp_f": 500.0, "interp": "linear" }],
        "duration_s": 40.0, "tags": [], "builtin": false, "created_at": ""
    });
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "curve": good, "points": 9999 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["points"].as_array().unwrap().len(), 500);
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "curve": good, "points": 0 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["points"].as_array().unwrap().len(), 2);
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "curve": good }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["points"].as_array().unwrap().len(), 60);
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "curve": good, "points": null }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["points"].as_array().unwrap().len(), 60);
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "curve": good, "points": "many" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("points"), "{v}");
    let bad_id = "bad\u{0001}id";
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "id": bad_id }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    let (s, v) = call(&app, Method::POST, "/api/curves/sample", Some(json!({ "id": "cold-start", "points": 3 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["points"].as_array().unwrap().len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completed_daily_reroll_dismiss_show_preserves_unique_rewards() {
    use dewpoint_core::scoring::{SessionKind, TracePoint};
    use dewpoint_core::session::SessionRecord;
    let mut store = Store::load_in_memory();
    let now = chrono::Local::now();
    store.data.counters.challenges_completed.push(now.format("%Y-%m-%d").to_string());
    // Fixture-only already recorded history. No live device or new session action.
    for (id, kind) in [("fixture-1", SessionKind::Profile), ("fixture-2", SessionKind::Curve)] {
        let at = now.to_rfc3339();
        let mut record = SessionRecord::new(id, &at, &at);
        record.kind = kind;
        record.planned_duration_s = 60.0;
        record.target_temp_f = 450.0;
        record.trace = (0..=60).map(|i| TracePoint { t: i as f64, target_f: 450.0, actual_f: 450.0 }).collect();
        // This deliberately represents a previously scored legacy record.
        record.score = Some(dewpoint_core::scoring::score_session(&record.trace, record.planned_duration_s, record.kind));
        store.data.sessions.push(record);
    }
    let engine = Engine::spawn(store);
    let app = test_app(engine.clone());
    let (s, first) = call(&app, Method::GET, "/api/daily", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(first["completed"], true);
    assert_eq!(first["round"], 1);
    assert_eq!(first["can_reroll"], true);
    let initial_xp = first["earned_xp_today"].as_u64().unwrap();
    assert!(initial_xp > 0);
    let level_before = engine.snapshot().stats.total_xp;
    let (s, reroll) = call(&app, Method::POST, "/api/daily/reroll", None).await;
    assert_eq!(s, StatusCode::OK, "{reroll}");
    let daily = &reroll["daily"];
    assert_eq!(daily["completed"], true);
    assert_eq!(daily["round"], 2);
    assert_ne!(daily["id"], first["id"]);
    let earned = daily["earned_xp_today"].as_u64().unwrap();
    assert_eq!(earned - initial_xp, daily["reward_xp"].as_u64().unwrap());
    assert_eq!(engine.snapshot().stats.total_xp as u64 - level_before as u64, earned - initial_xp);

    let hidden = handle_ws_command(&engine, "daily.dismiss", &json!({})).await.unwrap();
    assert_eq!(hidden["daily"]["dismissed"], true);
    assert_eq!(hidden["daily"]["earned_xp_today"], earned);
    let (s, shown) = call(&app, Method::POST, "/api/daily/show", None).await;
    assert_eq!(s, StatusCode::OK, "{shown}");
    assert_eq!(shown["daily"]["dismissed"], false);
    assert_eq!(shown["daily"]["earned_xp_today"], earned);

    let mut seen = std::collections::HashSet::new();
    seen.insert(first["id"].as_str().unwrap().to_owned());
    seen.insert(daily["id"].as_str().unwrap().to_owned());
    for _ in 0..6 {
        let (_, state) = call(&app, Method::GET, "/api/daily", None).await;
        if state["can_reroll"] != true { break; }
        let next = handle_ws_command(&engine, "daily.reroll", &json!({})).await.unwrap();
        assert!(seen.insert(next["daily"]["id"].as_str().unwrap().to_owned()));
    }
    let (_, final_state) = call(&app, Method::GET, "/api/daily", None).await;
    assert_eq!(final_state["can_reroll"], false);
    let final_xp = engine.snapshot().stats.total_xp;
    let _ = handle_ws_command(&engine, "daily.reroll", &json!({})).await;
    assert_eq!(engine.snapshot().stats.total_xp, final_xp);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn appearance_theme_round_trips_over_rest_and_websocket() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    let (_, initial) = call(&app, Method::GET, "/api/settings", None).await;
    assert_eq!(initial["theme"], "");

    let (status, body) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "theme": "nord" }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, settings) = call(&app, Method::GET, "/api/settings", None).await;
    assert_eq!(settings["theme"], "nord");

    let nested = handle_ws_command(&engine, "settings.patch", &json!({"settings": { "theme": "mocha" }})).await.unwrap();
    assert_eq!(nested["settings"]["theme"], "mocha");
    let inline = handle_ws_command(&engine, "settings.patch", &json!({"theme": "dracula"})).await.unwrap();
    assert_eq!(inline["settings"]["theme"], "dracula");
    let (status, _) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "theme": 123 }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(engine.snapshot().settings.theme, "dracula");

    let reset = handle_ws_command(&engine, "settings.patch", &json!({"theme": ""})).await.unwrap();
    assert_eq!(reset["settings"]["theme"], "");
    let (_, spec) = call(&app, Method::GET, "/api/openapi.json", None).await;
    assert!(spec["paths"]["/api/settings"]["patch"]["requestBody"]["description"].as_str().unwrap().contains("theme"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn telemetry_cadence_is_host_observed_and_cleared_on_disconnect() {
    let app = test_app(test_engine());
    let (status, before) = call(&app, Method::GET, "/api/telemetry", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(before["live"]["temp_cadence"].is_null());
    let (status, body) = call(&app, Method::POST, "/api/device/connect-demo", Some(json!({"family": "peak"}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    wait_snapshot(&app, 6, |v| v["live"]["temp_cadence"]["sample_interval_ms"].as_u64().is_some()).await;
    let (status, telemetry) = call(&app, Method::GET, "/api/telemetry", None).await;
    assert_eq!(status, StatusCode::OK);
    let cadence = &telemetry["live"]["temp_cadence"];
    assert!(cadence["received_unix_ms"].as_u64().unwrap() > 0);
    assert!(cadence["sample_interval_ms"].as_u64().unwrap() > 0);
    assert!(cadence["read_batch_ms"].as_u64().unwrap() >= cadence["temp_request_ms"].as_u64().unwrap());
    assert!(cadence["poll_cycle_ms"].as_u64().unwrap() >= cadence["read_batch_ms"].as_u64().unwrap());
    let (status, body) = call(&app, Method::POST, "/api/device/disconnect", Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, after) = call(&app, Method::GET, "/api/telemetry", None).await;
    assert!(after["live"]["temp_cadence"].is_null());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_patch_fields_and_validation() {
    let engine = test_engine();
    let app = test_app(engine);

    let (s, before) = call(&app, Method::GET, "/api/settings", None).await;
    assert_eq!(s, StatusCode::OK);
    let keys = [
        "api_enabled", "api_port", "auto_record", "emergency_cutoff", "notify_unlocks", "curve_driver_live",
        "live_scoring", "onboarding_done", "pairing_experienced", "pairing_tutorial_done", "minimize_to_tray",
    ];
    for key in keys {
        assert!(before.get(key).is_some(), "missing setting {key}: {before}");
    }
    assert!(before["api_port"].as_u64().unwrap() >= 1024);

    let patch = json!({
        "api_enabled": false,
        "auto_record": false,
        "emergency_cutoff": false,
        "notify_unlocks": false,
        "curve_driver_live": false,
        "live_scoring": false,
        "onboarding_done": true,
        "pairing_experienced": true,
        "pairing_tutorial_done": true,
        "minimize_to_tray": false
    });
    let (s, v) = call(&app, Method::PATCH, "/api/settings", Some(patch)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, after) = call(&app, Method::GET, "/api/settings", None).await;
    for key in ["api_enabled", "auto_record", "emergency_cutoff", "notify_unlocks", "curve_driver_live", "live_scoring", "minimize_to_tray"] {
        assert_eq!(after[key], json!(false), "{key}: {after}");
    }
    for key in ["onboarding_done", "pairing_experienced", "pairing_tutorial_done"] {
        assert_eq!(after[key], json!(true), "{key}: {after}");
    }

    // api_port bounds: below 1024 -> 400 JSON; above u16 / wrong type -> 422 JSON.
    let (s, v) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "api_port": 80 }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("api_port"), "{v}");
    let (s, v) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "api_port": 70000 }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].as_str().unwrap().contains("invalid request body"), "{v}");
    let (s, v) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "api_port": "8137" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    let (s, v) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "minimize_to_tray": "no" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");

    // In-range port applies; unknown keys are ignored.
    let (s, v) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "api_port": 9001, "minimize_to_tray": true }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (_, settings) = call(&app, Method::GET, "/api/settings", None).await;
    assert_eq!(settings["api_port"], 9001);
    assert_eq!(settings["minimize_to_tray"], true);
    let (s, _) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "not_a_setting": 1 }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&app, Method::PATCH, "/api/settings", Some(json!({ "api_port": 1024 }))).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_text_handling_and_command_dispatch() {
    let engine = test_engine();

    // Raw ping/pong stays a plain text frame.
    assert_eq!(ws_handle_text(&engine, "ping").await, "pong");
    assert_eq!(ws_handle_text(&engine, "  ping\n").await, "pong");

    // JSON ping replies with data "pong" and echoes the id type as-is.
    let v = reply(&ws_handle_text(&engine, r#"{"cmd":"ping","id":7}"#).await);
    assert_eq!(v["type"], "reply");
    assert_eq!(v["id"], 7);
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"], "pong");
    let v = reply(&ws_handle_text(&engine, r#"{"cmd":"ping","id":"abc-1"}"#).await);
    assert_eq!(v["id"], "abc-1");
    assert_eq!(v["data"], "pong");
    let v = reply(&ws_handle_text(&engine, r#"{"cmd":"ping"}"#).await);
    assert!(v.get("id").is_none(), "{v}");
    // The short alias "op" is accepted like "cmd".
    let v = reply(&ws_handle_text(&engine, r#"{"op":"ping","id":true}"#).await);
    assert_eq!(v["data"], "pong");
    assert_eq!(v["id"], true);

    // Invalid JSON -> error reply with id null, socket stays open.
    for raw in ["{not json", "hello", ""] {
        let v = reply(&ws_handle_text(&engine, raw).await);
        assert_eq!(v["type"], "reply", "{raw}: {v}");
        assert!(v.get("id").map(|x| x.is_null()).unwrap_or(false), "{raw}: {v}");
        assert_eq!(v["ok"], false, "{raw}: {v}");
        assert!(v["error"].as_str().unwrap().starts_with("invalid JSON: "), "{raw}: {v}");
    }

    // Valid JSON that is not an object -> error reply, no panic.
    for raw in ["[1,2,3]", "\"ping\"", "42", "null", "true"] {
        let v = reply(&ws_handle_text(&engine, raw).await);
        assert_eq!(v["ok"], false, "{raw}: {v}");
        assert!(v.get("id").map(|x| x.is_null()).unwrap_or(false), "{raw}: {v}");
        assert!(v["error"].as_str().unwrap().contains("JSON object"), "{raw}: {v}");
    }

    // Missing or wrong-typed cmd -> error pointing at help; provided ids are echoed.
    for raw in [r#"{}"#, r#"{"id":5}"#, r#"{"cmd":null}"#, r#"{"cmd":12}"#, r#"{"cmd":"   "}"#] {
        let v = reply(&ws_handle_text(&engine, raw).await);
        assert_eq!(v["ok"], false, "{raw}: {v}");
        assert!(v["error"].as_str().unwrap().contains("help"), "{raw}: {v}");
        if raw == r#"{"id":5}"# {
            assert_eq!(v["id"], 5, "{v}");
        }
    }

    // Unknown command -> clear error mentioning help and echoing id.
    let v = reply(&ws_handle_text(&engine, r#"{"cmd":"no.such","id":"u1"}"#).await);
    assert_eq!(v["ok"], false);
    assert_eq!(v["id"], "u1");
    let err = v["error"].as_str().unwrap();
    assert!(err.contains("unknown command 'no.such'") && err.contains("help"), "{err}");
    let e = handle_ws_command(&engine, "nope", &json!({})).await.unwrap_err();
    assert!(e.contains("help"), "{e}");
    let e = handle_ws_command(&engine, "", &json!({})).await.unwrap_err();
    assert!(e.contains("help"), "{e}");

    // Help lists every command, count matches, no duplicates.
    let help = handle_ws_command(&engine, "help", &json!({})).await.unwrap();
    let listed: Vec<String> = help["commands"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
    assert_eq!(listed.len(), WS_COMMANDS.len());
    assert_eq!(listed.len(), 55);
    assert_eq!(help["count"], 55);
    let mut uniq = listed.clone();
    uniq.sort();
    uniq.dedup();
    assert_eq!(uniq.len(), listed.len(), "duplicate commands");
    for cmd in ["ping", "help", "device.scan", "device.scan_status", "settings.patch", "curves.preview", "sessions.clear", "result.dismiss", "daily.reroll", "daily.dismiss", "daily.show",
        "led.get", "led.palettes", "led.shows", "led.scenes", "led.params.set", "led.start", "led.stop", "led.scene.start",
        "led.show.save", "led.show.delete", "led.show.run", "led.show.stop", "led.session_glow.set", "led.schedule.set"] {
        assert!(listed.iter().any(|c| c == cmd), "missing {cmd}");
    }
    assert!(help["usage"].as_str().unwrap().contains("minimize_to_tray"));
    assert!(help["usage"].as_str().unwrap().contains("led.show.save"));

    // Binary frames get a JSON error reply instead of closing.
    let v = reply(&ws_binary_reply());
    assert_eq!(v["type"], "reply");
    assert!(v["id"].is_null(), "{v}");
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("binary frames"), "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_command_parameter_validation_and_settings() {
    let engine = test_engine();
    let long_id = "a".repeat(65);
    let long_device_id = "a".repeat(257);

    let cases: Vec<(Value, &str)> = vec![
        (json!({ "cmd": "device.connect" }), "device_id"),
        (json!({ "cmd": "device.connect", "device_id": 5 }), "device_id"),
        (json!({ "cmd": "device.connect", "device_id": "" }), "device_id"),
        (json!({ "cmd": "device.connect", "device_id": long_device_id }), "device_id"),
        (json!({ "cmd": "device.brightness" }), "value"),
        (json!({ "cmd": "device.brightness", "value": 300 }), "0 and 255"),
        (json!({ "cmd": "device.brightness", "value": -1 }), "0 and 255"),
        (json!({ "cmd": "device.brightness", "value": "high" }), "0 and 255"),
        (json!({ "cmd": "device.stealth", "on": "yes" }), "on"),
        (json!({ "cmd": "device.ready_slot", "slot": 4 }), "slot"),
        (json!({ "cmd": "device.quick_temp" }), "temp_f"),
        (json!({ "cmd": "device.quick_temp", "temp_f": "hot" }), "temp_f"),
        (json!({ "cmd": "device.name" }), "name"),
        (json!({ "cmd": "session.start", "slot": 4 }), "slot"),
        (json!({ "cmd": "session.select" }), "slot"),
        (json!({ "cmd": "session.select", "slot": "x" }), "slot"),
        (json!({ "cmd": "session.add_temp", "delta_f": true }), "delta_f"),
        (json!({ "cmd": "session.add_time" }), "delta_s"),
        (json!({ "cmd": "session.delete" }), "session_id"),
        (json!({ "cmd": "session.delete", "session_id": long_id }), "session_id"),
        (json!({ "cmd": "curves.delete" }), "curve_id"),
        (json!({ "cmd": "curves.delete", "curve_id": long_id }), "curve_id"),
        (json!({ "cmd": "curves.run", "curve_id": 7 }), "curve_id"),
        (json!({ "cmd": "curve.save" }), "curve"),
        (json!({ "cmd": "curve.save", "curve": "nope" }), "curve"),
        (json!({ "cmd": "profile.save" }), "profile"),
        (json!({ "cmd": "lantern.select", "kind": "aurora", "color": "blue" }), "color"),
        (json!({ "cmd": "lantern.start", "kind": "nope" }), "lantern"),
        (json!({ "cmd": "curves.preview" }), "curve"),
        (json!({ "cmd": "curves.preview", "curve_id": "cold-start", "points": "x" }), "points"),
        (json!({ "cmd": "settings.patch", "settings": [] }), "settings"),
        (json!({ "cmd": "settings.patch", "settings": { "api_port": 80 } }), "api_port"),
        (json!({ "cmd": "settings.patch", "settings": { "api_port": 70000 } }), "settings patch"),
        (json!({ "cmd": "settings.patch", "settings": { "minimize_to_tray": "no" } }), "settings patch"),
        (json!({ "cmd": "led.params.set", "params": { "speed": "fast" } }), "params"),
        (json!({ "cmd": "led.params.set", "params": [] }), "params"),
        (json!({ "cmd": "led.params.set", "brightness": "high" }), "LED params"),
        (json!({ "cmd": "led.start", "kind": "nope" }), "lantern"),
        (json!({ "cmd": "led.start", "kind": "pulse", "color": "blue" }), "color"),
        (json!({ "cmd": "led.show.save" }), "show"),
        (json!({ "cmd": "led.show.save", "show": "nope" }), "show"),
        (json!({ "cmd": "led.show.delete" }), "show_id"),
        (json!({ "cmd": "led.show.delete", "show_id": long_id }), "show_id"),
        (json!({ "cmd": "led.show.run", "show_id": 5 }), "show_id"),
        (json!({ "cmd": "led.scene.start" }), "scene_id"),
        (json!({ "cmd": "led.session_glow.set", "enabled": "yes" }), "enabled"),
        (json!({ "cmd": "led.schedule.set" }), "schedule"),
        (json!({ "cmd": "led.schedule.set", "schedule": "x" }), "schedule"),
    ];
    for (req, needle) in cases {
        let cmd = req["cmd"].as_str().unwrap();
        let err = handle_ws_command(&engine, cmd, &req).await.expect_err(&format!("expected error for {req}"));
        assert!(err.to_lowercase().contains(&needle.to_lowercase()), "{req} -> {err}");
    }
    // Rejected settings patches left the engine settings untouched.
    let before = engine.snapshot();
    assert_eq!(before.settings.minimize_to_tray, true);
    assert!(before.settings.api_port >= 1024);

    // settings.patch accepts a settings object covering old and new fields.
    let req = json!({
        "cmd": "settings.patch",
        "id": 42,
        "settings": {
            "api_enabled": false,
            "api_port": 9100,
            "auto_record": false,
            "emergency_cutoff": false,
            "notify_unlocks": false,
            "curve_driver_live": false,
            "live_scoring": false,
            "onboarding_done": true,
            "pairing_experienced": true,
            "pairing_tutorial_done": true,
            "minimize_to_tray": false
        }
    });
    let out = handle_ws_command(&engine, "settings.patch", &req).await.unwrap();
    let s = &out["settings"];
    for key in ["api_enabled", "auto_record", "emergency_cutoff", "notify_unlocks", "curve_driver_live", "live_scoring", "minimize_to_tray"] {
        assert_eq!(s[key], json!(false), "{key}: {s}");
    }
    for key in ["onboarding_done", "pairing_experienced", "pairing_tutorial_done"] {
        assert_eq!(s[key], json!(true), "{key}: {s}");
    }
    assert_eq!(s["api_port"], 9100);

    // Inline (non-wrapped) fields work too and unknown keys are ignored.
    let out = handle_ws_command(&engine, "settings.patch", &json!({ "cmd": "settings.patch", "minimize_to_tray": true, "onboarding_done": false, "something_else": 1 })).await.unwrap();
    assert_eq!(out["settings"]["minimize_to_tray"], true);
    assert_eq!(out["settings"]["onboarding_done"], false);
    let snap = engine.snapshot();
    assert_eq!(snap.settings.minimize_to_tray, true);
    assert_eq!(snap.settings.onboarding_done, false);
    assert_eq!(snap.settings.pairing_tutorial_done, true);

    // Empty patch is a harmless no-op.
    let out = handle_ws_command(&engine, "settings.patch", &json!({})).await.unwrap();
    assert_eq!(out["settings"]["minimize_to_tray"], true);

    // curves.preview clamps sample points to 2..=500 and defaults to 60.
    let curve = json!({
        "id": "", "name": "WS Clamp", "keyframes": [{ "t": 0.0, "temp_f": 420.0, "interp": "smooth" }, { "t": 20.0, "temp_f": 500.0, "interp": "linear" }],
        "duration_s": 40.0, "tags": [], "builtin": false, "created_at": ""
    });
    let out = handle_ws_command(&engine, "curves.preview", &json!({ "curve": curve, "points": 9999 })).await.unwrap();
    assert_eq!(out["points"].as_array().unwrap().len(), 500);
    let out = handle_ws_command(&engine, "curves.preview", &json!({ "curve": curve, "points": 1 })).await.unwrap();
    assert_eq!(out["points"].as_array().unwrap().len(), 2);
    let out = handle_ws_command(&engine, "curves.preview", &json!({ "curve": curve })).await.unwrap();
    assert_eq!(out["points"].as_array().unwrap().len(), 60);
    let out = handle_ws_command(&engine, "curves.preview", &json!({ "curve_id": "cold-start", "points": 5 })).await.unwrap();
    assert_eq!(out["points"].as_array().unwrap().len(), 5);

    // curves.share and curves.duplicate work through the pure dispatcher.
    let out = handle_ws_command(&engine, "curves.share", &json!({ "curve_id": "cold-start" })).await.unwrap();
    assert!(out["code"].as_str().unwrap().starts_with("DEW1-"), "{out}");
    let out = handle_ws_command(&engine, "curves.duplicate", &json!({ "curve_id": "cold-start" })).await.unwrap();
    let dup_id = out["curve"]["id"].as_str().unwrap().to_string();
    assert_eq!(dup_id, "cold-start-copy");
    let out = handle_ws_command(&engine, "curves.delete", &json!({ "curve_id": dup_id })).await.unwrap();
    assert_eq!(out["deleted"], true);
}

async fn next_ws_text<S>(ws: &mut tokio_tungstenite::WebSocketStream<S>) -> String
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("ws read timed out")
            .expect("ws stream ended")
            .expect("ws read error");
        match msg {
            tokio_tungstenite::tungstenite::Message::Text(t) => {
                let s = t.to_string();
                if s == "pong" {
                    return s;
                }
                let v: Value = serde_json::from_str(&s).expect("ws text frame is JSON");
                if v.get("type").and_then(|x| x.as_str()) == Some("reply") {
                    return s;
                }
                // Snapshot push; keep reading until the reply.
            }
            other => panic!("unexpected ws frame: {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_socket_roundtrip_and_origin_guard() {
    use tokio_tungstenite::tungstenite::Message as WsMsg;

    let engine = test_engine();
    let server = dewpoint_api::ApiServer::start_with_writes(engine, 0, true).await.unwrap();
    let port = server.port();
    let url = format!("ws://127.0.0.1:{port}/api/ws");

    // Hostile browser origin is rejected before the upgrade (403).
    let evil_req = Request::builder()
        .method(Method::GET)
        .uri(&url)
        .header("host", format!("127.0.0.1:{port}"))
        .header("origin", "https://evil.example")
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .body(())
        .unwrap();
    let evil = tokio_tungstenite::connect_async(evil_req).await;
    match evil {
        Ok(_) => panic!("evil origin must not upgrade"),
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
        Err(other) => panic!("unexpected error for evil origin: {other}"),
    }

    // Localhost browser origin is accepted.
    let local_req = Request::builder()
        .method(Method::GET)
        .uri(&url)
        .header("host", format!("127.0.0.1:{port}"))
        .header("origin", "http://localhost:3000")
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .body(())
        .unwrap();
    let (mut ws, _resp) = tokio_tungstenite::connect_async(local_req).await.expect("ws connect with localhost origin");

    // First frame is the full snapshot.
    let first = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    let snap_text = match first {
        WsMsg::Text(t) => t.to_string(),
        other => panic!("expected snapshot text, got {other:?}"),
    };
    let snap: Value = serde_json::from_str(&snap_text).unwrap();
    assert!(snap.get("connection").is_some() && snap.get("live").is_some(), "first frame should be a snapshot");

    // Raw ping -> raw pong (snapshot pushes may arrive in between).
    ws.send(WsMsg::text("ping")).await.unwrap();
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
        match msg {
            WsMsg::Text(t) if t == "pong" => break,
            WsMsg::Text(t) => {
                let v: Value = serde_json::from_str(t.as_str()).expect("ws text is JSON");
                assert!(v.get("connection").is_some(), "unexpected text frame while waiting for pong: {t}");
            }
            other => panic!("unexpected frame while waiting for pong: {other:?}"),
        }
    }

    // Invalid JSON -> error reply with id null; the socket stays open.
    ws.send(WsMsg::text("{bad")).await.unwrap();
    let v = reply(&next_ws_text(&mut ws).await);
    assert_eq!(v["type"], "reply");
    assert!(v["id"].is_null(), "{v}");
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().starts_with("invalid JSON"), "{v}");

    // Unknown command echoes a string id and mentions help.
    ws.send(WsMsg::text(r#"{"cmd":"does.not.exist","id":"x1"}"#)).await.unwrap();
    let v = reply(&next_ws_text(&mut ws).await);
    assert_eq!(v["id"], "x1");
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("help"), "{v}");

    // Help over the wire lists all 55 commands and echoes numeric ids.
    ws.send(WsMsg::text(r#"{"cmd":"help","id":9}"#)).await.unwrap();
    let v = reply(&next_ws_text(&mut ws).await);
    assert_eq!(v["id"], 9);
    assert_eq!(v["ok"], true);
    assert_eq!(v["data"]["commands"].as_array().unwrap().len(), 55);
    assert_eq!(v["data"]["count"], 55);

    // JSON ping replies with data "pong".
    ws.send(WsMsg::text(r#"{"cmd":"ping","id":"p"}"#)).await.unwrap();
    let v = reply(&next_ws_text(&mut ws).await);
    assert_eq!(v["data"], "pong");
    assert_eq!(v["id"], "p");

    // Binary frames get an error reply and the connection stays open.
    ws.send(WsMsg::Binary(vec![1u8, 2, 3].into())).await.unwrap();
    let v = reply(&next_ws_text(&mut ws).await);
    assert!(v["id"].is_null(), "{v}");
    assert_eq!(v["ok"], false);
    assert!(v["error"].as_str().unwrap().contains("binary frames"), "{v}");

    // settings.patch over the socket still works after the protocol errors.
    ws.send(WsMsg::text(r#"{"cmd":"settings.patch","id":11,"settings":{"minimize_to_tray":false,"pairing_tutorial_done":true}}"#)).await.unwrap();
    let v = reply(&next_ws_text(&mut ws).await);
    assert_eq!(v["id"], 11);
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["data"]["settings"]["minimize_to_tray"], false);
    assert_eq!(v["data"]["settings"]["pairing_tutorial_done"], true);

    let _ = ws.close(None).await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openapi_matches_routes_and_router() {
    let engine = test_engine();
    let app = test_app(engine);
    let (s, spec) = call(&app, Method::GET, "/api/openapi.json", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(spec["openapi"], "3.0.3");
    assert_eq!(spec["info"]["version"], "0.3.0");

    let routes = dewpoint_api::server::ROUTES;
    let path_items = spec["paths"].as_object().expect("openapi paths");
    let mut route_paths: Vec<&str> = routes.iter().map(|(p, _)| *p).collect();
    let mut spec_paths: Vec<&str> = path_items.keys().map(|k| k.as_str()).collect();
    route_paths.sort();
    spec_paths.sort();
    assert_eq!(route_paths, spec_paths, "openapi paths drifted from ROUTES");

    for (path, methods) in routes {
        let item = path_items.get(*path).unwrap_or_else(|| panic!("missing openapi path {path}"));
        let mut ops: Vec<String> = item
            .as_object()
            .unwrap()
            .keys()
            .filter(|k| ["get", "put", "post", "delete", "patch"].contains(&k.as_str()))
            .map(|k| k.to_uppercase())
            .collect();
        ops.sort();
        let mut expected: Vec<String> = methods.iter().map(|m| m.to_string()).collect();
        expected.sort();
        assert_eq!(ops, expected, "method mismatch for {path}");
        for m in *methods {
            assert!(item[m.to_lowercase().as_str()].is_object(), "missing {m} {path}");
            assert!(item[m.to_lowercase().as_str()]["responses"]["default"].is_object(), "missing default error response for {m} {path}");
        }
    }

    // The documented WS command list matches WS_COMMANDS.
    let ws_summary = spec["paths"]["/api/ws"]["get"]["summary"].as_str().unwrap();
    for cmd in WS_COMMANDS {
        assert!(ws_summary.contains(cmd), "openapi ws summary missing command {cmd}");
    }
    assert!(ws_summary.contains(&format!("{} commands", WS_COMMANDS.len())));

    // Probe the live router: every declared method routes (not fallback 404 / 405).
    for (path, methods) in routes {
        let uri = path.replace("{id}", "probe-id").replace("{slot}", "0");
        for m in *methods {
            if (*path == "/api/device/scan" || *path == "/api/device/connect-demo") && *m == "POST" {
                // Side-effecting device routes are exercised by the demo flow test; verify path exists via wrong method.
                let (status, _) = call(&app, Method::DELETE, &uri, None).await;
                assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "DELETE {uri}");
                continue;
            }
            let method = Method::from_bytes(m.as_bytes()).unwrap();
            let body = if matches!(*m, "POST" | "PUT" | "PATCH") { Some(json!({})) } else { None };
            let (status, v) = call(&app, method, &uri, body).await;
            assert_ne!(status, StatusCode::METHOD_NOT_ALLOWED, "{m} {uri} -> {status} {v}");
            if status == StatusCode::NOT_FOUND {
                assert_ne!(v["error"], "not found", "{m} {uri} hit the fallback instead of a handler");
            }
        }
    }
}

// ------------------------------------------------------------------ LED system API

async fn connect_demo_sim(app: &axum::Router) {
    let (s, v) = call(app, Method::POST, "/api/device/connect-demo", Some(json!({ "family": "peak" }))).await;
    assert_eq!(s, StatusCode::OK, "connect-demo: {v}");
    wait_snapshot(app, 8, |s| s["connection"]["status"] == "connected").await;
}

fn demo_step(effect: &str, rgb: (u8, u8, u8), hold_s: f64) -> Value {
    json!({ "effect": effect, "color": { "r": rgb.0, "g": rgb.1, "b": rgb.2, "anim": 1 }, "hold_s": hold_s })
}

fn demo_show(name: &str) -> Value {
    json!({
        "id": "", "name": name, "description": "api test show",
        "steps": [demo_step("pulse", (255, 0, 0), 1.0), demo_step("glitter", (0, 255, 128), 0.5)],
        "loop_forever": true, "builtin": true, "tags": ["api"], "created_at": ""
    })
}

fn approx_f(v: &Value, want: f64) -> bool {
    v.as_f64().map(|x| (x - want).abs() < 1e-4).unwrap_or(false)
}

fn demo_schedule() -> Value {
    json!({
        "enabled": true, "start_hm": "22:00", "end_hm": "07:00",
        "kind": "night_light",
        "color": { "r": 255, "g": 150, "b": 70, "anim": 1 },
        "params": { "speed": 1.0, "intensity": 0.8, "brightness": 0.6, "palette": null, "secondary": null }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_state_palettes_scenes_and_shows_endpoints() {
    let engine = test_engine();
    let app = test_app(engine);
    let (s, snap) = call(&app, Method::GET, "/api/snapshot", None).await;
    assert_eq!(s, StatusCode::OK);

    // GET /api/led mirrors snapshot.led.
    let (s, led) = call(&app, Method::GET, "/api/led", None).await;
    assert_eq!(s, StatusCode::OK, "{led}");
    assert_eq!(led, snap["led"]);
    for key in ["kind", "color", "params", "palettes", "scenes", "shows", "auto_session_led", "schedule", "capabilities"] {
        assert!(led.get(key).is_some(), "led missing {key}: {led}");
    }

    // Palettes: at least 10, unique ids, non-empty hex colours.
    let (s, p) = call(&app, Method::GET, "/api/led/palettes", None).await;
    assert_eq!(s, StatusCode::OK, "{p}");
    let palettes = p["palettes"].as_array().expect("palettes array");
    assert!(palettes.len() >= 10, "expected >= 10 palettes, got {}", palettes.len());
    let mut ids: Vec<String> = Vec::new();
    for pal in palettes {
        let id = pal["id"].as_str().expect("palette id");
        assert!(!id.is_empty() && pal["name"].as_str().map(|n| !n.is_empty()).unwrap_or(false), "{pal}");
        let colors = pal["colors"].as_array().expect("palette colors");
        assert!(!colors.is_empty(), "{pal}");
        for c in colors {
            let c = c.as_str().unwrap_or_else(|| panic!("colour not a string: {pal}"));
            assert!(c.starts_with('#') && c.len() == 7, "bad colour {c}: {pal}");
        }
        assert!(!ids.contains(&id.to_string()), "duplicate palette id {id}");
        ids.push(id.to_string());
    }
    assert_eq!(p["palettes"], led["palettes"]);

    // Scenes: at least 18, well formed, unique ids.
    let (s, sc) = call(&app, Method::GET, "/api/led/scenes", None).await;
    assert_eq!(s, StatusCode::OK, "{sc}");
    let scenes = sc["scenes"].as_array().expect("scenes array");
    assert!(scenes.len() >= 18, "expected >= 18 scenes, got {}", scenes.len());
    let mut scene_ids: Vec<String> = Vec::new();
    for scene in scenes {
        for key in ["id", "name", "description", "category", "kind", "color", "params", "tags"] {
            assert!(scene.get(key).is_some(), "scene missing {key}: {scene}");
        }
        let id = scene["id"].as_str().unwrap();
        assert!(!id.is_empty(), "{scene}");
        assert!(!scene_ids.contains(&id.to_string()), "duplicate scene id {id}");
        scene_ids.push(id.to_string());
    }
    let led_scene_ids: Vec<&str> = led["scenes"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(scene_ids, led_scene_ids);

    // Built-in shows: at least 8, unique ids.
    let (s, sh) = call(&app, Method::GET, "/api/led/shows", None).await;
    assert_eq!(s, StatusCode::OK, "{sh}");
    let shows = sh["shows"].as_array().expect("shows array");
    assert!(shows.len() >= 8, "expected >= 8 shows, got {}", shows.len());
    let mut show_ids: Vec<String> = Vec::new();
    for show in shows {
        let id = show["id"].as_str().expect("show id");
        assert!(!id.is_empty() && show["steps"].as_array().map(|a| !a.is_empty()).unwrap_or(false), "{show}");
        assert_eq!(show["builtin"], true, "builtin show flagged custom: {show}");
        assert!(!show_ids.contains(&id.to_string()), "duplicate show id {id}");
        show_ids.push(id.to_string());
    }
    let led_show_ids: Vec<&str> = led["shows"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(show_ids, led_show_ids);

    // Root index and OpenAPI advertise the LED surface.
    let (s, root) = call(&app, Method::GET, "/", None).await;
    assert_eq!(s, StatusCode::OK);
    let endpoints: Vec<String> = root["endpoints"].as_array().unwrap().iter().map(|e| e.as_str().unwrap().to_string()).collect();
    assert!(endpoints.iter().any(|e| e == "/api/led"), "{root}");
    assert!(endpoints.iter().any(|e| e == "/api/led/*"), "{root}");
    let (_, spec) = call(&app, Method::GET, "/api/openapi.json", None).await;
    for path in ["/api/led", "/api/led/palettes", "/api/led/scenes", "/api/led/params", "/api/led/shows", "/api/led/shows/stop",
        "/api/led/shows/{id}", "/api/led/shows/{id}/run", "/api/led/scene/{id}/start", "/api/led/session-glow", "/api/led/schedule"] {
        assert!(spec["paths"][path].is_object(), "openapi missing {path}");
    }
    assert!(spec["tags"].as_array().unwrap().iter().any(|t| t["name"] == "led"), "openapi missing led tag");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_params_merge_clamp_and_persist() {
    let engine = test_engine();
    let app = test_app(engine.clone());

    // Out-of-range values clamp through normalized().
    let (s, v) = call(&app, Method::POST, "/api/led/params", Some(json!({ "speed": 99.0, "intensity": -5.0, "brightness": 0.0 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["params"]["speed"], 3.0, "{v}");
    assert_eq!(v["params"]["intensity"], 0.0, "{v}");
    assert!(approx_f(&v["params"]["brightness"], 0.2), "{v}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["params"]["speed"] == 3.0).await;
    assert_eq!(snap["led"]["params"]["intensity"], 0.0);
    assert!(approx_f(&snap["led"]["params"]["brightness"], 0.2), "{snap}");

    let (s, v) = call(&app, Method::POST, "/api/led/params", Some(json!({ "speed": 0.01, "intensity": 5.0, "brightness": 9.0 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["params"]["speed"], 0.25, "{v}");
    assert_eq!(v["params"]["intensity"], 1.0, "{v}");
    assert_eq!(v["params"]["brightness"], 1.0, "{v}");

    // Partial updates keep unspecified fields.
    let (s, _) = call(&app, Method::POST, "/api/led/params", Some(json!({ "speed": 2.0 }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, Method::POST, "/api/led/params", Some(json!({ "intensity": 0.4 }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["params"]["speed"], 2.0, "{v}");
    assert!(approx_f(&v["params"]["intensity"], 0.4), "{v}");
    assert_eq!(v["params"]["brightness"], 1.0, "{v}");

    // Palette and secondary colour (hex string accepted for secondary, anim optional).
    let (_, p) = call(&app, Method::GET, "/api/led/palettes", None).await;
    let pid = p["palettes"][0]["id"].as_str().unwrap().to_string();
    let (s, v) = call(&app, Method::POST, "/api/led/params", Some(json!({ "palette": pid, "secondary": { "r": 17, "g": 34, "b": 51 } }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["params"]["palette"], pid, "{v}");
    assert_eq!(v["params"]["secondary"]["r"], 17, "{v}");
    assert_eq!(v["params"]["secondary"]["g"], 34, "{v}");
    assert_eq!(v["params"]["secondary"]["b"], 51, "{v}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["params"]["palette"] == pid).await;
    assert_eq!(snap["led"]["params"]["secondary"]["r"], 17);
    assert_eq!(snap["led"]["params"]["speed"], 2.0);
    assert_eq!(engine.store_data().led.params.palette.as_deref(), Some(pid.as_str()));

    // Explicit null clears the optional fields.
    let (s, v) = call(&app, Method::POST, "/api/led/params", Some(json!({ "palette": null, "secondary": null }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["params"]["palette"].is_null(), "{v}");
    assert!(v["params"]["secondary"].is_null(), "{v}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["params"]["palette"].is_null()).await;
    assert!(approx_f(&snap["led"]["params"]["intensity"], 0.4), "{snap}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_params_invalid_returns_json_4xx() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    let before = engine.snapshot().led.params.clone();

    for body in [
        json!({ "speed": "fast" }),
        json!({ "intensity": [] }),
        json!({ "brightness": { "v": 1 } }),
        json!({ "palette": 5 }),
        json!({ "secondary": "not-a-color" }),
        json!({ "secondary": { "r": 300, "g": 0, "b": 0 } }),
    ] {
        let (s, v) = call(&app, Method::POST, "/api/led/params", Some(body.clone())).await;
        assert!(s.is_client_error(), "{body} -> {s} {v}");
        assert!(v["error"].is_string(), "{body} -> {v}");
    }
    let (s, v) = call(&app, Method::POST, "/api/led/params", Some(json!({ "speed": "fast" }))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].as_str().unwrap().starts_with("invalid request body: "), "{v}");

    // Malformed JSON -> 400 JSON.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/led/params")
        .header("content-type", "application/json")
        .body(Body::from("{not json"))
        .unwrap();
    let (status, headers, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(header_str(&headers, "content-type").starts_with("application/json"));
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v["error"].as_str().unwrap().starts_with("invalid JSON: "), "{v}");

    // Missing content type -> 415 JSON.
    let (s, v) = call(&app, Method::POST, "/api/led/session-glow", Some(json!({}))).await;
    assert!(s.is_client_error() && v["error"].is_string(), "{s} {v}");

    // Nothing was persisted by the rejected requests.
    let snap = wait_snapshot(&app, 2, |_| true).await;
    assert_eq!(snap["led"]["params"]["speed"], before.speed);
    assert_eq!(snap["led"]["params"]["intensity"], before.intensity);
    assert_eq!(snap["led"]["params"]["brightness"], before.brightness);
    assert!(snap["led"]["params"]["secondary"].is_null());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_scene_start_and_unknown_scene_404() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    connect_demo_sim(&app).await;

    let (_, sc) = call(&app, Method::GET, "/api/led/scenes", None).await;
    let scene = sc["scenes"][0].clone();
    let id = scene["id"].as_str().unwrap().to_string();
    let kind = scene["kind"].as_str().unwrap().to_string();

    let (s, v) = call(&app, Method::POST, &format!("/api/led/scene/{id}/start"), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["scene"], id);
    let snap = wait_snapshot(&app, 4, |s| s["lantern"]["active"] == true && s["lantern"]["kind"] == kind.as_str()).await;
    assert_eq!(snap["led"]["kind"], kind.as_str(), "{snap}");

    // Unknown scene -> 404 JSON body.
    let (s, v) = call(&app, Method::POST, "/api/led/scene/no-such-scene/start", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{v}");
    let err = v["error"].as_str().unwrap();
    assert!(err.contains("scene") && err.contains("no-such-scene"), "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_show_create_list_delete_custom() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    let (_, sh) = call(&app, Method::GET, "/api/led/shows", None).await;
    let builtin_ids: Vec<String> = sh["shows"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect();
    let builtin_count = builtin_ids.len();
    let first_builtin_name = sh["shows"][0]["name"].as_str().unwrap().to_string();

    // Create a custom show: empty id gets a slug, builtin is forced to false.
    let (s, v) = call(&app, Method::POST, "/api/led/shows", Some(demo_show("API Party!!"))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["id"], "api-party", "{v}");
    assert_eq!(v["show"]["id"], "api-party", "{v}");
    assert_eq!(v["show"]["builtin"], false, "{v}");
    assert_eq!(v["show"]["steps"].as_array().unwrap().len(), 2);

    // Same name again -> unique id.
    let (s, v2) = call(&app, Method::POST, "/api/led/shows", Some(demo_show("API Party!!"))).await;
    assert_eq!(s, StatusCode::OK, "{v2}");
    assert_eq!(v2["id"], "api-party-2", "{v2}");

    // A custom show named like a built-in never collides with the built-in id.
    let (s, v3) = call(&app, Method::POST, "/api/led/shows", Some(demo_show(&first_builtin_name))).await;
    assert_eq!(s, StatusCode::OK, "{v3}");
    let v3_id = v3["id"].as_str().unwrap().to_string();
    assert!(!builtin_ids.contains(&v3_id), "custom show reused builtin id {v3_id}");
    assert_eq!(v3["show"]["builtin"], false, "{v3}");

    let (_, sh) = call(&app, Method::GET, "/api/led/shows", None).await;
    let list = sh["shows"].as_array().unwrap();
    assert_eq!(list.len(), builtin_count + 3);
    for id in ["api-party", "api-party-2", &v3_id] {
        let found = list.iter().find(|x| x["id"] == id).unwrap_or_else(|| panic!("missing show {id}: {sh}"));
        assert_eq!(found["builtin"], false);
    }
    let snap = wait_snapshot(&app, 2, |s| s["led"]["shows"].as_array().unwrap().len() == builtin_count + 3).await;
    assert_eq!(snap["led"]["shows"].as_array().unwrap().len(), builtin_count + 3);

    // Delete custom shows.
    for id in ["api-party", "api-party-2", v3_id.as_str()] {
        let (s, v) = call(&app, Method::DELETE, &format!("/api/led/shows/{id}"), None).await;
        assert_eq!(s, StatusCode::OK, "{id}: {v}");
    }
    let (_, sh) = call(&app, Method::GET, "/api/led/shows", None).await;
    assert_eq!(sh["shows"].as_array().unwrap().len(), builtin_count);

    // Deleting again -> 4xx JSON error.
    let (s, v) = call(&app, Method::DELETE, "/api/led/shows/api-party", None).await;
    assert!(s.is_client_error(), "{v}");
    assert!(v["error"].is_string(), "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_show_validation_errors_4xx_json() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    let (_, sh) = call(&app, Method::GET, "/api/led/shows", None).await;
    let before = sh["shows"].as_array().unwrap().len();

    // Missing body fields -> 422 JSON.
    let (s, v) = call(&app, Method::POST, "/api/led/shows", Some(json!({}))).await;
    assert!(s.is_client_error(), "{v}");
    assert!(v["error"].as_str().unwrap().contains("invalid request body"), "{v}");
    let (s, v) = call(&app, Method::POST, "/api/led/shows", Some(json!({ "id": "", "name": "Bad", "steps": "nope" }))).await;
    assert!(s.is_client_error() && v["error"].is_string(), "{v}");

    // Unknown effect in a step -> 4xx JSON.
    let mut bad_effect = demo_show("Bad Effect");
    bad_effect["steps"][0]["effect"] = json!("not_an_effect");
    let (s, v) = call(&app, Method::POST, "/api/led/shows", Some(bad_effect)).await;
    assert!(s.is_client_error(), "{v}");
    assert!(v["error"].is_string(), "{v}");

    // Validation errors from LedShow::validate -> 4xx JSON with an error message.
    let mut no_steps = demo_show("Empty Show");
    no_steps["steps"] = json!([]);
    let (s, v) = call(&app, Method::POST, "/api/led/shows", Some(no_steps)).await;
    assert!(s.is_client_error(), "empty steps: {s} {v}");
    let msg = v["error"].as_str().unwrap_or_else(|| panic!("error not a string: {v}"));
    assert!(!msg.is_empty() && !msg.contains("invalid request body"), "expected validation error, got: {msg}");

    let mut no_name = demo_show("");
    no_name["name"] = json!("");
    let (s, v) = call(&app, Method::POST, "/api/led/shows", Some(no_name)).await;
    assert!(s.is_client_error(), "empty name: {s} {v}");
    assert!(v["error"].is_string(), "{v}");

    // Malformed JSON -> 400 JSON.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/led/shows")
        .header("content-type", "application/json")
        .body(Body::from("{oops"))
        .unwrap();
    let (status, headers, bytes) = raw_call(&app, req).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(header_str(&headers, "content-type").starts_with("application/json"));
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v["error"].as_str().unwrap().starts_with("invalid JSON: "), "{v}");

    let (_, sh) = call(&app, Method::GET, "/api/led/shows", None).await;
    assert_eq!(sh["shows"].as_array().unwrap().len(), before, "rejected shows must not be stored");
    assert!(sh["shows"].as_array().unwrap().iter().all(|x| x["name"] != "Empty Show" && x["name"] != "Bad Effect"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_show_run_stop_and_unknown_show_error() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    connect_demo_sim(&app).await;

    let (_, sh) = call(&app, Method::GET, "/api/led/shows", None).await;
    let id = sh["shows"][0]["id"].as_str().unwrap().to_string();

    let (s, v) = call(&app, Method::POST, &format!("/api/led/shows/{id}/run"), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 4, |s| s["led"]["active_show"] == id.as_str()).await;
    assert_eq!(snap["led"]["active_show"], id.as_str());
    assert_eq!(snap["lantern"]["active"], true, "{snap}");

    let (s, v) = call(&app, Method::POST, "/api/led/shows/stop", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 4, |s| s["led"]["active_show"].is_null()).await;
    assert!(snap["led"]["active_show"].is_null());

    // Unknown show cannot run: 4xx JSON error naming the show.
    let (s, v) = call(&app, Method::POST, "/api/led/shows/no-such-show/run", Some(json!({}))).await;
    assert!(s.is_client_error(), "{s} {v}");
    let msg = v["error"].as_str().unwrap_or_else(|| panic!("expected error string: {v}")).to_lowercase();
    assert!(msg.contains("show"), "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn led_session_glow_and_schedule_roundtrip() {
    let engine = test_engine();
    let app = test_app(engine.clone());

    // Auto session glow toggle.
    assert_eq!(engine.snapshot().led.auto_session_led, false);
    let (s, v) = call(&app, Method::POST, "/api/led/session-glow", Some(json!({ "enabled": true }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["auto_session_led"] == true).await;
    assert_eq!(snap["led"]["auto_session_led"], true);
    let (s, _) = call(&app, Method::POST, "/api/led/session-glow", Some(json!({ "enabled": false }))).await;
    assert_eq!(s, StatusCode::OK);
    let snap = wait_snapshot(&app, 2, |s| s["led"]["auto_session_led"] == false).await;
    assert_eq!(snap["led"]["auto_session_led"], false);

    // Missing enabled -> 422 JSON.
    let (s, v) = call(&app, Method::POST, "/api/led/session-glow", Some(json!({}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v["error"].as_str().unwrap().contains("invalid request body"), "{v}");

    // PUT schedule.
    let (s, v) = call(&app, Method::PUT, "/api/led/schedule", Some(demo_schedule())).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["schedule"]["enabled"] == true).await;
    let sched = &snap["led"]["schedule"];
    assert_eq!(sched["start_hm"], "22:00", "{sched}");
    assert_eq!(sched["end_hm"], "07:00", "{sched}");
    assert_eq!(sched["kind"], "night_light", "{sched}");
    assert_eq!(sched["color"]["r"], 255, "{sched}");
    assert!(engine.store_data().led.schedule.enabled);

    // PUT schedule with null clears it (disabled default schedule).
    let (s, v) = call(&app, Method::PUT, "/api/led/schedule", Some(Value::Null)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["schedule"]["enabled"] == false).await;
    assert_eq!(snap["led"]["schedule"]["enabled"], false, "{snap}");
    assert!(!engine.store_data().led.schedule.enabled);

    // PUT again, then DELETE clears it.
    let (s, _) = call(&app, Method::PUT, "/api/led/schedule", Some(demo_schedule())).await;
    assert_eq!(s, StatusCode::OK);
    wait_snapshot(&app, 2, |s| s["led"]["schedule"]["enabled"] == true).await;
    let (s, v) = call(&app, Method::DELETE, "/api/led/schedule", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["schedule"]["enabled"] == false).await;
    assert_eq!(snap["led"]["schedule"]["enabled"], false, "{snap}");

    // Invalid schedule body -> 4xx JSON.
    let mut bad = demo_schedule();
    bad["kind"] = json!("not_a_kind");
    let (s, v) = call(&app, Method::PUT, "/api/led/schedule", Some(bad)).await;
    assert!(s.is_client_error(), "{s} {v}");
    assert!(v["error"].is_string(), "{v}");
    let mut bad_hm = demo_schedule();
    bad_hm["start_hm"] = json!("25:99");
    bad_hm["end_hm"] = json!("99:99");
    let (s, v) = call(&app, Method::PUT, "/api/led/schedule", Some(bad_hm)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(v["error"].as_str().unwrap().contains("Schedule start"), "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_led_state_and_params_commands() {
    let engine = test_engine();
    let app = test_app(engine.clone());

    // Read commands mirror snapshot.led.
    let got = handle_ws_command(&engine, "led.get", &json!({})).await.unwrap();
    let (s, rest_led) = call(&app, Method::GET, "/api/led", None).await;
    assert_eq!(s, StatusCode::OK);
    for key in ["kind", "auto_session_led", "brightness", "stealth", "active_show"] {
        assert_eq!(got[key], rest_led[key], "led.get[{key}] should match GET /api/led");
    }
    for key in ["palettes", "scenes", "shows"] {
        assert_eq!(got[key].as_array().unwrap().len(), rest_led[key].as_array().unwrap().len(), "led.get[{key}] len");
    }
    let palettes = handle_ws_command(&engine, "led.palettes", &json!({})).await.unwrap();
    assert!(palettes["palettes"].as_array().unwrap().len() >= 10, "{palettes}");
    let scenes = handle_ws_command(&engine, "led.scenes", &json!({})).await.unwrap();
    assert!(scenes["scenes"].as_array().unwrap().len() >= 18, "{scenes}");
    let shows = handle_ws_command(&engine, "led.shows", &json!({})).await.unwrap();
    assert!(shows["shows"].as_array().unwrap().len() >= 8, "{shows}");

    // led.params.set merges nested params and clamps.
    let out = handle_ws_command(&engine, "led.params.set", &json!({ "params": { "speed": 99.0, "intensity": 0.35 } })).await.unwrap();
    assert_eq!(out["params"]["speed"], 3.0, "{out}");
    assert!(approx_f(&out["params"]["intensity"], 0.35), "{out}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["params"]["speed"] == 3.0).await;
    assert!(approx_f(&snap["led"]["params"]["intensity"], 0.35), "{snap}");

    // Inline fields also work and keep the rest.
    let out = handle_ws_command(&engine, "led.params.set", &json!({ "cmd": "led.params.set", "brightness": 0.45, "intensity": 5.0 })).await.unwrap();
    assert_eq!(out["params"]["speed"], 3.0, "{out}");
    assert_eq!(out["params"]["intensity"], 1.0, "{out}");
    assert!(approx_f(&out["params"]["brightness"], 0.45), "{out}");

    let pid = palettes["palettes"][1]["id"].as_str().unwrap().to_string();
    let out = handle_ws_command(&engine, "led.params.set", &json!({ "params": { "palette": pid, "secondary": "#0a0b0c" } })).await.unwrap();
    assert_eq!(out["params"]["palette"], pid, "{out}");
    assert_eq!(out["params"]["secondary"]["r"], 10, "{out}");
    assert_eq!(out["params"]["secondary"]["g"], 11, "{out}");
    assert_eq!(out["params"]["secondary"]["b"], 12, "{out}");
    let out = handle_ws_command(&engine, "led.params.set", &json!({ "params": { "palette": null, "secondary": null } })).await.unwrap();
    assert!(out["params"]["palette"].is_null(), "{out}");
    assert!(out["params"]["secondary"].is_null(), "{out}");

    // Error replies: ok=false, id echoed, message names the field; state unchanged.
    let v = reply(&ws_handle_text(&engine, r#"{"cmd":"led.params.set","params":{"speed":"fast"},"id":5}"#).await);
    assert_eq!(v["type"], "reply");
    assert_eq!(v["id"], 5, "{v}");
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["error"].as_str().unwrap().contains("params"), "{v}");
    let v = reply(&ws_handle_text(&engine, r#"{"cmd":"led.params.set","params":[1,2],"id":"x"}"#).await);
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(v["id"], "x", "{v}");
    assert!(v["error"].as_str().unwrap().contains("params"), "{v}");
    let v = reply(&ws_handle_text(&engine, r#"{"cmd":"led.start","kind":"pulse","color":"blue"}"#).await);
    assert_eq!(v["ok"], false, "{v}");
    assert!(v["error"].as_str().unwrap().contains("color"), "{v}");

    let snap = engine.snapshot();
    assert_eq!(snap.led.params.speed, 3.0);
    assert!((snap.led.params.brightness - 0.45).abs() < 1e-4);
    assert!(snap.led.params.palette.is_none());
    assert!(snap.led.params.secondary.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_led_start_scene_show_glow_and_schedule_commands() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    connect_demo_sim(&app).await;

    let (_, sc) = call(&app, Method::GET, "/api/led/scenes", None).await;
    let scene = sc["scenes"][1].clone();
    let scene_id = scene["id"].as_str().unwrap().to_string();
    let scene_kind = scene["kind"].as_str().unwrap().to_string();

    // led.scene.start by scene_id and by string id.
    let out = handle_ws_command(&engine, "led.scene.start", &json!({ "scene_id": scene_id })).await.unwrap();
    assert_eq!(out["scene"], scene_id.as_str(), "{out}");
    assert_eq!(out["kind"], scene_kind.as_str(), "{out}");
    assert_eq!(out["active"], true, "{out}");
    wait_snapshot(&app, 4, |s| s["lantern"]["active"] == true && s["lantern"]["kind"] == scene_kind.as_str()).await;
    let out = handle_ws_command(&engine, "led.scene.start", &json!({ "id": scene_id })).await.unwrap();
    assert_eq!(out["scene"], scene_id.as_str(), "{out}");
    let err = handle_ws_command(&engine, "led.scene.start", &json!({ "scene_id": "no-such-scene" })).await.unwrap_err();
    assert!(err.contains("scene") && err.contains("no-such-scene"), "{err}");
    let err = handle_ws_command(&engine, "led.scene.start", &json!({})).await.unwrap_err();
    assert!(err.contains("scene_id"), "{err}");

    // led.start: kind or effect, hex or object colour, optional params.
    let out = handle_ws_command(&engine, "led.start", &json!({ "kind": "pulse", "color": "#ff8800" })).await.unwrap();
    assert_eq!(out["kind"], "pulse", "{out}");
    assert_eq!(out["active"], true, "{out}");
    let snap = wait_snapshot(&app, 4, |s| s["lantern"]["kind"] == "pulse" && s["lantern"]["active"] == true).await;
    assert_eq!(snap["lantern"]["color"]["r"], 255);
    assert_eq!(snap["lantern"]["color"]["g"], 136);
    assert_eq!(snap["lantern"]["color"]["b"], 0);

    let out = handle_ws_command(&engine, "led.start", &json!({ "effect": "breathing", "color": { "r": 1, "g": 2, "b": 3 }, "params": { "speed": 0.5, "intensity": 0.7 } })).await.unwrap();
    assert_eq!(out["kind"], "breathing", "{out}");
    assert_eq!(out["params"]["speed"], 0.5, "{out}");
    assert!(approx_f(&out["params"]["intensity"], 0.7), "{out}");
    wait_snapshot(&app, 4, |s| s["lantern"]["kind"] == "breathing").await;

    let err = handle_ws_command(&engine, "led.start", &json!({ "kind": "nope" })).await.unwrap_err();
    assert!(err.contains("lantern"), "{err}");
    handle_ws_command(&engine, "led.stop", &json!({})).await.unwrap();
    let snap = wait_snapshot(&app, 4, |s| s["lantern"]["active"] == false).await;
    assert_eq!(snap["lantern"]["active"], false);

    // led.show.save / run / stop / delete.
    let show = demo_show("WS Show");
    let out = handle_ws_command(&engine, "led.show.save", &json!({ "show": show })).await.unwrap();
    assert_eq!(out["saved"], true, "{out}");
    assert_eq!(out["id"], "ws-show", "{out}");
    assert_eq!(out["show"]["builtin"], false, "{out}");
    let out = handle_ws_command(&engine, "led.show.run", &json!({ "show_id": "ws-show" })).await.unwrap();
    assert_eq!(out["running"], true, "{out}");
    wait_snapshot(&app, 4, |s| s["led"]["active_show"] == "ws-show").await;
    let out = handle_ws_command(&engine, "led.show.stop", &json!({})).await.unwrap();
    assert_eq!(out["stopped"], true, "{out}");
    wait_snapshot(&app, 4, |s| s["led"]["active_show"].is_null()).await;
    let err = handle_ws_command(&engine, "led.show.run", &json!({ "show_id": "no-such-show" })).await.unwrap_err();
    assert!(err.to_lowercase().contains("show"), "{err}");
    let out = handle_ws_command(&engine, "led.show.delete", &json!({ "show_id": "ws-show" })).await.unwrap();
    assert_eq!(out["deleted"], true, "{out}");
    let shows = handle_ws_command(&engine, "led.shows", &json!({})).await.unwrap();
    assert!(shows["shows"].as_array().unwrap().iter().all(|s| s["id"] != "ws-show"), "{shows}");

    // led.session_glow.set.
    let out = handle_ws_command(&engine, "led.session_glow.set", &json!({ "enabled": true })).await.unwrap();
    assert_eq!(out["auto_session_led"], true, "{out}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["auto_session_led"] == true).await;
    assert_eq!(snap["led"]["auto_session_led"], true);
    let err = handle_ws_command(&engine, "led.session_glow.set", &json!({})).await.unwrap_err();
    assert!(err.contains("enabled"), "{err}");

    // led.schedule.set object and null.
    let out = handle_ws_command(&engine, "led.schedule.set", &json!({ "schedule": demo_schedule() })).await.unwrap();
    assert_eq!(out["schedule"]["enabled"], true, "{out}");
    assert_eq!(out["schedule"]["start_hm"], "22:00", "{out}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["schedule"]["enabled"] == true).await;
    assert_eq!(snap["led"]["schedule"]["kind"], "night_light");
    let out = handle_ws_command(&engine, "led.schedule.set", &json!({ "schedule": null })).await.unwrap();
    assert_eq!(out["schedule"]["enabled"], false, "{out}");
    let snap = wait_snapshot(&app, 2, |s| s["led"]["schedule"]["enabled"] == false).await;
    assert_eq!(snap["led"]["schedule"]["enabled"], false, "{snap}");
    let err = handle_ws_command(&engine, "led.schedule.set", &json!({ "schedule": { "enabled": true, "start_hm": "xx", "end_hm": "07:00", "kind": "static", "color": { "r": 1, "g": 2, "b": 3, "anim": 1 }, "params": {} } })).await.unwrap_err();
    assert!(err.contains("Schedule"), "{err}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lantern_start_accepts_hex_color_and_params() {
    let engine = test_engine();
    let app = test_app(engine.clone());
    connect_demo_sim(&app).await;

    // Hex string colour + nested params object.
    let (s, v) = call(&app, Method::POST, "/api/lantern/start", Some(json!({
        "kind": "pulse", "color": "#ff8800", "params": { "speed": 1.5, "intensity": 0.6 }
    }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 4, |s| s["lantern"]["active"] == true && s["lantern"]["kind"] == "pulse").await;
    assert_eq!(snap["lantern"]["color"]["r"], 255, "{snap}");
    assert_eq!(snap["lantern"]["color"]["g"], 136, "{snap}");
    assert_eq!(snap["lantern"]["color"]["b"], 0, "{snap}");

    // Top-level params are merged onto the current LED params.
    let (s, _) = call(&app, Method::POST, "/api/led/params", Some(json!({ "speed": 2.0, "intensity": 0.5, "brightness": 0.8 }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, Method::POST, "/api/lantern/start", Some(json!({ "kind": "glitter", "speed": 0.75, "palette": null }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 4, |s| s["lantern"]["kind"] == "glitter").await;
    let led = &snap["led"]["params"];
    assert_eq!(led["speed"], 0.75, "{led}");
    assert_eq!(led["intensity"], 0.5, "{led}");
    assert_eq!(led["brightness"], 0.8, "{led}");

    // Old object colour shape still works ({r,g,b,anim}); anim may be omitted.
    let (s, v) = call(&app, Method::POST, "/api/lantern/start", Some(json!({
        "kind": "aurora", "color": { "r": 10, "g": 20, "b": 30, "anim": 1 }
    }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let snap = wait_snapshot(&app, 4, |s| s["lantern"]["kind"] == "aurora").await;
    assert_eq!(snap["lantern"]["color"]["r"], 10);
    assert_eq!(snap["lantern"]["color"]["g"], 20);
    assert_eq!(snap["lantern"]["color"]["b"], 30);
    let (s, _) = call(&app, Method::POST, "/api/lantern/start", Some(json!({ "kind": "static", "color": { "r": 5, "g": 6, "b": 7 } }))).await;
    assert_eq!(s, StatusCode::OK);
    let snap = wait_snapshot(&app, 4, |s| s["lantern"]["kind"] == "static").await;
    assert_eq!(snap["lantern"]["color"]["b"], 7);

    // Invalid colour / kind / params -> 400 JSON.
    for (body, needle) in [
        (json!({ "kind": "static", "color": "blue" }), "color"),
        (json!({ "kind": "static", "color": "#12345" }), "color"),
        (json!({ "kind": "static", "color": 42 }), "color"),
        (json!({ "kind": "nope" }), "lantern"),
        (json!({ "kind": "static", "params": { "speed": "fast" } }), "params"),
        (json!({ "kind": "static", "params": [] }), "params"),
    ] {
        let (s, v) = call(&app, Method::POST, "/api/lantern/start", Some(body.clone())).await;
        assert!(s.is_client_error(), "{body} -> {s} {v}");
        let msg = v["error"].as_str().unwrap_or("").to_lowercase();
        assert!(msg.contains(needle), "{body} -> {v}");
    }

    // /api/lantern/stop still works.
    let (s, _) = call(&app, Method::POST, "/api/lantern/stop", Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    wait_snapshot(&app, 4, |s| s["lantern"]["active"] == false).await;
}

#[tokio::test]
async fn local_api_authority_and_origin_are_strict_and_unambiguous() {
    use axum::http::{header, HeaderValue};
    let app = test_app(test_engine());
    for (host, origin) in [
        ("localhost:8137", "http://localhost:3000"),
        ("127.0.0.1:8137", "https://127.0.0.1"),
        ("[::1]:8137", "http://[::1]:5500"),
        ("LOCALHOST", "http://LOCALHOST"),
    ] {
        let req = Request::builder().uri("/api/health").header(header::HOST, host)
            .header(header::ORIGIN, origin).body(Body::empty()).unwrap();
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::OK);
    }
    // Rebinding-style same-origin HTTP requests can omit Origin. Malformed,
    // duplicate, and non-loopback authorities must fail before any handler.
    for host in ["example.invalid", "localhost:bad", "localhost:65536", "localhost:0",
        "localhost:80@example.invalid", "127.0.0.1:1/query", "[::1]extra"] {
        let req = Request::builder().uri("/api/health").header(header::HOST, host)
            .body(Body::empty()).unwrap();
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN, "{host}");
    }
    for origin in ["http://localhost:bad", "http://localhost:80@example.invalid",
        "http://localhost/path", "http://127.0.0.1:0", "http://[::1]:65536", "null"] {
        let req = Request::builder().uri("/api/health").header(header::ORIGIN, origin)
            .body(Body::empty()).unwrap();
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN, "{origin}");
    }
    let mut req = Request::builder().uri("/api/health").body(Body::empty()).unwrap();
    req.headers_mut().insert(header::ORIGIN, HeaderValue::from_bytes(&[0xff]).unwrap());
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
    let req = Request::builder().uri("/api/health").header(header::ORIGIN, "http://localhost")
        .header(header::ORIGIN, "https://example.invalid").body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
    let req = Request::builder().uri("/api/health").header(header::HOST, "localhost")
        .header(header::HOST, "example.invalid").body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
    let req = Request::builder().uri("http://example.invalid/api/health")
        .header(header::HOST, "localhost").body(Body::empty()).unwrap();
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
    // Existing native/in-process clients remain supported.
    let (status, _) = call(&app, Method::GET, "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn absent_secondary_heater_telemetry_is_not_zero_in_rest_or_snapshot() {
    let app = test_app(test_engine());
    for path in ["/api/telemetry", "/api/snapshot"] {
        let (status, body) = call(&app, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body["live"]["heater_raw_f"].is_null());
        assert_eq!(body["live"]["heater_raw_status"], "unobserved");
    }
}
