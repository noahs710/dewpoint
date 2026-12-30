use axum::body::Body;
use axum::extract::rejection::JsonRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, FromRequest, FromRequestParts, OptionalFromRequest, Path, Query, State};
use axum::extract::Request;
use axum::http::request::Parts;
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use dewpoint_core::codec::Rgb;
use dewpoint_core::daily::DailyInfo;
use dewpoint_core::engine::{Engine, Op, SettingsPatch};
use dewpoint_core::error::{ApiErrorBody, CoreError};
use dewpoint_core::fields::Family;
use dewpoint_core::lantern::{LanternKind, LedParams};
use dewpoint_core::led_show::LedShow;
use dewpoint_core::profile::Profile;
use dewpoint_core::store::LedSchedule;
use dewpoint_core::snapshot::{ConnStatus, Snapshot};
use dewpoint_core::curve::{slug, Curve};
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use axum::Extension;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};

/// Maximum accepted request body size for JSON endpoints.
pub const MAX_JSON_BODY: usize = 256 * 1024;
/// Maximum accepted length for curve and session ids.
pub const MAX_ID_LEN: usize = 64;
const MAX_DEVICE_ID_LEN: usize = 256;
const CURVE_SAMPLE_MIN: usize = 2;
const CURVE_SAMPLE_MAX: usize = 500;
const CURVE_SAMPLE_DEFAULT: usize = 60;
const SLOT_COUNT: u8 = 4;

use std::future::Future;
use std::sync::Mutex;
use tokio::sync::watch;

/// Separate ownership from the public ApiState and the independently usable router(engine).
#[derive(Debug)]
struct WsShutdown {
    gate: Mutex<WsGate>,
    cancel: watch::Sender<bool>,
    active: watch::Sender<usize>,
}

#[derive(Debug, Default)]
struct WsGate {
    closing: bool,
    active: usize,
}

impl WsShutdown {
    fn new() -> Arc<Self> {
        let (cancel, _) = watch::channel(false);
        let (active, _) = watch::channel(0);
        Arc::new(Self { gate: Mutex::new(WsGate::default()), cancel, active })
    }

    /// Register at HTTP upgrade admission, not in the later spawned callback.
    /// A shutdown racing an admitted callback therefore cannot report a false empty set.
    fn admit(self: &Arc<Self>) -> Option<WsLease> {
        let mut gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        if gate.closing {
            return None;
        }
        gate.active = gate.active.checked_add(1)?;
        self.active.send_replace(gate.active);
        Some(WsLease { service: self.clone() })
    }

    fn begin_shutdown(&self) {
        let mut gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        gate.closing = true;
        self.cancel.send_replace(true);
    }

    async fn cancelled(&self) {
        let mut rx = self.cancel.subscribe();
        while !*rx.borrow_and_update() {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    fn drained(&self) -> bool {
        self.gate.lock().unwrap_or_else(|e| e.into_inner()).active == 0
    }

    async fn wait_drained(&self) {
        let mut rx = self.active.subscribe();
        // Caller has closed admission, so zero cannot become nonzero.
        while *rx.borrow_and_update() != 0 {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }
}

struct WsLease {
    service: Arc<WsShutdown>,
}
impl Drop for WsLease {
    fn drop(&mut self) {
        let mut gate = self.service.gate.lock().unwrap_or_else(|e| e.into_inner());
        gate.active = gate.active.checked_sub(1).expect("one registered lease per drop");
        self.service.active.send_replace(gate.active);
    }
}

/// An absent controller is the ordinary independent public Router; it has no
/// ApiServer lifecycle owner. A present controller cancels blocked send, receive,
/// snapshot waits and command reply waits, all through one outer biased select.
async fn run_ws_until_shutdown(
    service: Option<&WsShutdown>,
    work: impl Future<Output = ()>,
) -> bool {
    if let Some(service) = service {
        tokio::select! {
            biased;
            _ = service.cancelled() => true,
            _ = work => false,
        }
    } else {
        work.await;
        false
    }
}

/// Tracks only this ApiServer's own upgrade callbacks. Never added to public ApiState.
#[derive(Clone)]
struct WsLifecycle(Option<Arc<WsShutdown>>);

pub struct ApiState {
    pub engine: Engine,
}

type ApiResult = Result<Json<serde_json::Value>, ApiError>;

pub struct ApiError {
    err: CoreError,
    status: Option<StatusCode>,
}

impl ApiError {
    pub fn not_found(what: &str) -> Self {
        ApiError { err: CoreError::Invalid(format!("{what} not found")), status: Some(StatusCode::NOT_FOUND) }
    }

    pub fn bad_request(msg: impl Into<String>) -> Self {
        ApiError { err: CoreError::Invalid(msg.into()), status: None }
    }

    pub fn with_status(status: StatusCode, msg: impl Into<String>) -> Self {
        ApiError { err: CoreError::Invalid(msg.into()), status: Some(status) }
    }

    fn from_json_rejection(rej: JsonRejection) -> Self {
        match &rej {
            JsonRejection::JsonSyntaxError(e) => ApiError::with_status(
                StatusCode::BAD_REQUEST,
                format!("invalid JSON: {}", trim_rejection(&e.body_text(), "Failed to parse the request body as JSON: ")),
            ),
            JsonRejection::JsonDataError(e) => ApiError::with_status(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("invalid request body: {}", trim_rejection(&e.body_text(), "Failed to deserialize the JSON body into the target type: ")),
            ),
            JsonRejection::MissingJsonContentType(_) => {
                ApiError::with_status(StatusCode::UNSUPPORTED_MEDIA_TYPE, "expected Content-Type: application/json")
            }
            JsonRejection::BytesRejection(e) => {
                if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
                    ApiError::with_status(StatusCode::PAYLOAD_TOO_LARGE, format!("request body too large (max {MAX_JSON_BODY} bytes)"))
                } else {
                    let status = if e.status().is_client_error() { e.status() } else { StatusCode::BAD_REQUEST };
                    ApiError::with_status(status, format!("could not read request body: {}", trim_rejection(&e.body_text(), "Failed to buffer the request body: ")))
                }
            }
            other => {
                let status = other.status();
                let status = if status.is_client_error() { status } else { StatusCode::BAD_REQUEST };
                ApiError::with_status(status, other.body_text())
            }
        }
    }
}

fn trim_rejection<'a>(text: &'a str, prefix: &str) -> &'a str {
    text.strip_prefix(prefix).unwrap_or(text)
}

impl From<CoreError> for ApiError {
    fn from(e: CoreError) -> Self {
        ApiError { err: e, status: None }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = self.status.unwrap_or(match &self.err {
            CoreError::Invalid(_) => StatusCode::BAD_REQUEST,
            CoreError::NotConnected => StatusCode::CONFLICT,
            CoreError::NotPaired(_) | CoreError::Unsupported(_) => StatusCode::PRECONDITION_FAILED,
            CoreError::Timeout => StatusCode::GATEWAY_TIMEOUT,
            CoreError::Lorax(_) | CoreError::StartRejected { .. } | CoreError::Ble(_) | CoreError::Protocol(_) => StatusCode::BAD_GATEWAY,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        });
        (status, Json(ApiErrorBody { error: dewpoint_core::engine::friendly_error(&self.err) })).into_response()
    }
}

fn ok() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

/// JSON body extractor that reports every rejection as an {"error": "..."} JSON body.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(v)) => Ok(ApiJson(v)),
            Err(rej) => Err(ApiError::from_json_rejection(rej)),
        }
    }
}

impl<S, T> OptionalFromRequest<S> for ApiJson<T>
where
    Json<T>: OptionalFromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Option<Self>, Self::Rejection> {
        match <Json<T> as OptionalFromRequest<S>>::from_request(req, state).await {
            Ok(v) => Ok(v.map(|j| ApiJson(j.0))),
            Err(rej) => Err(ApiError::from_json_rejection(rej)),
        }
    }
}

fn is_valid_id(id: &str, max_len: usize) -> bool {
    !id.is_empty() && id.len() <= max_len && !id.chars().any(|c| c.is_control())
}

/// Path id ({id}) validated for length and control characters before the handler runs.
struct ValidPathId(String);

impl<S: Send + Sync> FromRequestParts<S> for ValidPathId {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(id) = Path::<String>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::bad_request("invalid id in path"))?;
        if !is_valid_id(&id, MAX_ID_LEN) {
            return Err(ApiError::bad_request(format!("invalid id: must be 1-{MAX_ID_LEN} characters without control characters")));
        }
        Ok(ValidPathId(id))
    }
}

/// Profile slot path ({slot}) constrained to 0-3.
struct SlotPath(u8);

impl<S: Send + Sync> FromRequestParts<S> for SlotPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Path(slot) = Path::<u8>::from_request_parts(parts, state)
            .await
            .map_err(|_| ApiError::bad_request("slot must be an integer between 0 and 3"))?;
        if slot >= SLOT_COUNT {
            return Err(ApiError::bad_request("slot must be between 0 and 3"));
        }
        Ok(SlotPath(slot))
    }
}

/// Gate for the test-only simulator endpoint: 404 before the body is read unless DEWPOINT_ENABLE_SIMULATOR=1.
struct SimulatorEnabled;

impl<S: Send + Sync> FromRequestParts<S> for SimulatorEnabled {
    type Rejection = ApiError;

    async fn from_request_parts(_parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        if std::env::var("DEWPOINT_ENABLE_SIMULATOR").map(|v| v == "1").unwrap_or(false) {
            Ok(SimulatorEnabled)
        } else {
            Err(ApiError::not_found("endpoint"))
        }
    }
}

async fn not_found() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" })))
}

async fn method_not_allowed() -> (StatusCode, Json<serde_json::Value>) {
    (StatusCode::METHOD_NOT_ALLOWED, Json(json!({ "error": "method not allowed" })))
}

/// Marks API responses as non-cacheable and turns any remaining framework-generated plain-text error into JSON.
async fn finalize_response(req: Request, next: Next) -> Response {
    let res = next.run(req).await;
    if res.status() == StatusCode::SWITCHING_PROTOCOLS {
        return res;
    }
    let status = res.status();
    let (mut parts, body) = res.into_parts();
    parts.headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let is_json = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.trim_start().to_ascii_lowercase().starts_with("application/json"))
        .unwrap_or(false);
    if (status.is_client_error() || status.is_server_error()) && !is_json {
        let bytes = axum::body::to_bytes(body, 16 * 1024).await.unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes).trim().to_string();
        let msg = if text.is_empty() { status.canonical_reason().unwrap_or("request failed").to_string() } else { text };
        let payload = serde_json::to_vec(&json!({ "error": msg })).unwrap_or_else(|_| b"{\"error\":\"request failed\"}".to_vec());
        parts.headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::from(payload));
    }
    Response::from_parts(parts, body)
}

/// Every route exposed by router, as (path, methods). Tests keep the OpenAPI document in sync with this list.
pub const ROUTES: &[(&str, &[&str])] = &[
    ("/", &["GET"]),
    ("/api/health", &["GET"]),
    ("/api/snapshot", &["GET"]),
    ("/api/telemetry", &["GET"]),
    ("/api/stats", &["GET"]),
    ("/api/daily", &["GET"]),
    ("/api/daily/reroll", &["POST"]),
    ("/api/daily/dismiss", &["POST"]),
    ("/api/daily/show", &["POST"]),
    ("/api/activity", &["GET"]),
    ("/api/devices", &["GET"]),
    ("/api/device/info", &["GET"]),
    ("/api/openapi.json", &["GET"]),
    ("/api/ws", &["GET"]),
    ("/api/device/scan", &["GET", "POST"]),
    ("/api/device/connect", &["POST"]),
    ("/api/device/connect-demo", &["POST"]),
    ("/api/device/disconnect", &["POST"]),
    ("/api/device/refresh", &["POST"]),
    ("/api/device/power-off", &["POST"]),
    ("/api/device/sleep", &["POST"]),
    ("/api/device/wake", &["POST"]),
    ("/api/device/quick-temp", &["POST"]),
    ("/api/device/brightness", &["POST"]),
    ("/api/device/stealth", &["POST"]),
    ("/api/device/ready-slot", &["POST"]),
    ("/api/device/name", &["POST"]),
    ("/api/session/start", &["POST"]),
    ("/api/session/stop", &["POST"]),
    ("/api/session/boost", &["POST"]),
    ("/api/session/add-temp", &["POST"]),
    ("/api/session/add-time", &["POST"]),
    ("/api/session/select", &["POST"]),
    ("/api/profiles/reload", &["POST"]),
    ("/api/profiles", &["GET"]),
    ("/api/profiles/{slot}", &["GET", "PUT"]),
    ("/api/curves", &["GET", "POST"]),
    ("/api/curves/import", &["POST"]),
    ("/api/curves/stop", &["POST"]),
    ("/api/curves/validate", &["POST"]),
    ("/api/curves/sample", &["POST"]),
    ("/api/curves/{id}", &["GET", "PUT", "DELETE"]),
    ("/api/curves/{id}/share", &["GET"]),
    ("/api/curves/{id}/shared", &["POST"]),
    ("/api/curves/{id}/run", &["POST"]),
    ("/api/curves/{id}/duplicate", &["POST"]),
    ("/api/curves/{id}/sample", &["GET"]),
    ("/api/lantern/select", &["POST"]),
    ("/api/lantern/start", &["POST"]),
    ("/api/lantern/stop", &["POST"]),
    ("/api/led", &["GET"]),
    ("/api/led/palettes", &["GET"]),
    ("/api/led/shows", &["GET", "POST"]),
    ("/api/led/scenes", &["GET"]),
    ("/api/led/params", &["POST"]),
    ("/api/led/scene/{id}/start", &["POST"]),
    ("/api/led/shows/stop", &["POST"]),
    ("/api/led/shows/{id}", &["DELETE"]),
    ("/api/led/shows/{id}/run", &["POST"]),
    ("/api/led/session-glow", &["POST"]),
    ("/api/led/schedule", &["PUT", "DELETE"]),
    ("/api/sessions", &["GET", "DELETE"]),
    ("/api/sessions/export.csv", &["GET"]),
    ("/api/sessions/{id}", &["GET", "DELETE"]),
    ("/api/achievements", &["GET"]),
    ("/api/settings", &["GET", "PATCH"]),
    ("/api/result/dismiss", &["POST"]),
    ("/api/export", &["GET"]),
];

/// Read-only by default. A service owner must explicitly opt in to writes;
/// no remote request, persisted API setting, or websocket command can enable them.
pub fn router(engine: Engine) -> Router {
    router_with_writes(engine, false)
}

pub fn router_with_writes(engine: Engine, writes_enabled: bool) -> Router {
    router_with_lifecycle(engine, WsLifecycle(None), ApiWritePolicy(writes_enabled))
}

#[derive(Clone, Copy)]
struct ApiWritePolicy(bool);

const WRITES_DISABLED: &str = "API is read-only. Stop the service and explicitly enable writes locally.";

async fn write_policy_guard(req: Request, next: Next) -> Response {
    use axum::http::Method;
    // Nonmutating curve calculation uses POST intentionally; retain it.
    let readonly = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS)
        || (req.method() == Method::POST && matches!(req.uri().path(), "/api/curves/validate" | "/api/curves/sample"));
    if !readonly && !req.extensions().get::<ApiWritePolicy>().is_some_and(|policy| policy.0) {
        return (StatusCode::FORBIDDEN, Json(json!({"error": WRITES_DISABLED}))).into_response();
    }
    next.run(req).await
}

fn router_with_lifecycle(engine: Engine, lifecycle: WsLifecycle, writes: ApiWritePolicy) -> Router {
    let state = Arc::new(ApiState { engine });
    Router::new()
        .route("/", get(root))
        .route("/api/health", get(health))
        .route("/api/snapshot", get(snapshot))
        .route("/api/telemetry", get(telemetry))
        .route("/api/stats", get(stats))
        .route("/api/daily", get(daily_handler))
        .route("/api/daily/reroll", post(reroll_daily))
        .route("/api/daily/dismiss", post(dismiss_daily))
        .route("/api/daily/show", post(show_daily))
        .route("/api/activity", get(activity))
        .route("/api/devices", get(devices))
        .route("/api/device/info", get(device_info))
        .route("/api/openapi.json", get(openapi))
        .route("/api/ws", get(ws))
        .route("/api/device/scan", post(scan).get(get_scan))
        .route("/api/device/connect", post(connect))
        .route("/api/device/connect-demo", post(connect_demo))
        .route("/api/device/disconnect", post(disconnect))
        .route("/api/device/refresh", post(refresh))
        .route("/api/device/power-off", post(power_off))
        .route("/api/device/sleep", post(sleep))
        .route("/api/device/wake", post(wake))
        .route("/api/device/quick-temp", post(quick_temp))
        .route("/api/device/brightness", post(set_brightness))
        .route("/api/device/stealth", post(set_stealth))
        .route("/api/device/ready-slot", post(set_ready_slot))
        .route("/api/device/name", post(set_device_name))
        .route("/api/session/start", post(session_start))
        .route("/api/session/stop", post(session_stop))
        .route("/api/session/boost", post(session_boost))
        .route("/api/session/add-temp", post(session_add_temp))
        .route("/api/session/add-time", post(session_add_time))
        .route("/api/session/select", post(session_select))
        .route("/api/profiles/reload", post(profiles_reload))
        .route("/api/profiles", get(list_profiles))
        .route("/api/profiles/{slot}", get(get_profile).put(save_profile))
        .route("/api/curves", get(list_curves).post(create_curve))
        .route("/api/curves/import", post(import_curve))
        .route("/api/curves/stop", post(stop_curve))
        .route("/api/curves/validate", post(validate_curve))
        .route("/api/curves/sample", post(sample_body))
        .route("/api/curves/{id}", get(get_curve).put(update_curve).delete(delete_curve))
        .route("/api/curves/{id}/share", get(share_curve))
        .route("/api/curves/{id}/shared", post(mark_shared))
        .route("/api/curves/{id}/run", post(run_curve))
        .route("/api/curves/{id}/duplicate", post(duplicate_curve_endpoint))
        .route("/api/curves/{id}/sample", get(sample_curve_endpoint))
        .route("/api/lantern/select", post(lantern_select))
        .route("/api/lantern/start", post(lantern_start))
        .route("/api/lantern/stop", post(lantern_stop))
        .route("/api/led", get(get_led))
        .route("/api/led/palettes", get(get_led_palettes))
        .route("/api/led/scenes", get(get_led_scenes))
        .route("/api/led/params", post(set_led_params))
        .route("/api/led/scene/{id}/start", post(start_led_scene))
        .route("/api/led/shows", get(list_led_shows).post(create_led_show))
        .route("/api/led/shows/stop", post(led_show_stop))
        .route("/api/led/shows/{id}", axum::routing::delete(delete_led_show))
        .route("/api/led/shows/{id}/run", post(run_led_show))
        .route("/api/led/session-glow", post(set_session_glow))
        .route("/api/led/schedule", put(put_led_schedule).delete(delete_led_schedule))
        .route("/api/sessions", get(list_sessions).delete(clear_sessions))
        .route("/api/sessions/export.csv", get(export_sessions_csv))
        .route("/api/sessions/{id}", get(get_session).delete(delete_session))
        .route("/api/achievements", get(achievements))
        .route("/api/settings", get(get_settings).patch(patch_settings))
        .route("/api/result/dismiss", post(dismiss_result))
        .route("/api/export", get(export_data))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(DefaultBodyLimit::max(MAX_JSON_BODY))
        .layer(middleware::from_fn(write_policy_guard))
        .layer(middleware::from_fn(finalize_response))
        .layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::mirror_request())
                .allow_methods(Any)
                .allow_headers(Any),
        )
        .layer(middleware::from_fn(origin_guard))
        .layer(Extension(lifecycle))
        .layer(Extension(writes))
        .with_state(state)
}

/// Accept only literal loopback authorities. A suffix is a decimal port,
/// not an arbitrary string; no userinfo, path, query, or DNS name aliases.
fn is_local_authority(authority: &str) -> bool {
    for host in ["localhost", "127.0.0.1", "[::1]"] {
        if authority.eq_ignore_ascii_case(host) {
            return true;
        }
        let Some((prefix, rest)) = authority.split_at_checked(host.len()) else { continue; };
        let Some(port) = rest.strip_prefix(':') else { continue; };
        if prefix.eq_ignore_ascii_case(host) && !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|n| n != 0)
        {
            return true;
        }
    }
    false
}

/// Browser Origin is a serialized origin, not a URL with a path or userinfo.
fn is_local_origin(origin: &str) -> bool {
    let Some(authority) = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")) else {
        return false;
    };
    is_local_authority(authority)
}

fn guarded_header(headers: &axum::http::HeaderMap, name: axum::http::HeaderName, check: impl Fn(&str) -> bool) -> bool {
    let values = headers.get_all(name);
    let mut values = values.iter();
    let Some(value) = values.next() else { return true; }; // native/in-process clients
    values.next().is_none() && value.to_str().is_ok_and(check)
}

async fn origin_guard(req: Request, next: Next) -> Response {
    // A loopback listener alone does not prevent DNS rebinding: the browser
    // may send a non-local Host with no Origin on a same-origin GET/upgrade.
    let host_ok = guarded_header(req.headers(), header::HOST, is_local_authority)
        && req.uri().authority().is_none_or(|authority| is_local_authority(authority.as_str()));
    let origin_ok = guarded_header(req.headers(), header::ORIGIN, is_local_origin);
    if !host_ok || !origin_ok {
        return (
            StatusCode::FORBIDDEN,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({ "error": "API requests must use a literal loopback host and, when present, a loopback browser origin" })),
        ).into_response();
    }
    next.run(req).await
}

async fn root(Extension(writes): Extension<ApiWritePolicy>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "writes_enabled": writes.0,
        "name": "Dewpoint API",
        "version": env!("CARGO_PKG_VERSION"),
        "endpoints": ["/api/health", "/api/snapshot", "/api/telemetry", "/api/stats", "/api/activity", "/api/devices", "/api/openapi.json", "/api/ws", "/api/device/info", "/api/device/*", "/api/session/*", "/api/profiles", "/api/profiles/*", "/api/curves/*", "/api/lantern/*", "/api/led", "/api/led/*", "/api/sessions/*", "/api/sessions/export.csv", "/api/achievements", "/api/settings", "/api/export"]
    }))
}

async fn health(Extension(writes): Extension<ApiWritePolicy>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true, "name": "Dewpoint", "version": env!("CARGO_PKG_VERSION"), "writes_enabled": writes.0 }))
}

async fn snapshot(State(st): State<Arc<ApiState>>) -> Json<Snapshot> {
    Json((*st.engine.snapshot()).clone())
}

/// Cached Puffco profile views are not readback receipts. The Host may retain
/// display defaults if reads fail. Never present disconnected or CARTA placeholder
/// profiles as real Peak/Proxy slots, and do not issue new BLE transactions here.
fn cached_puffco_family(snapshot: &Snapshot) -> Option<Family> {
    if snapshot.connection.status != ConnStatus::Connected || snapshot.carta.is_some() {
        return None;
    }
    snapshot.device.as_ref().map(|device| device.family)
}

fn cached_profile_capabilities(family: Option<Family>) -> serde_json::Value {
    family.map_or(serde_json::Value::Null, |family| {
        let caps = family.profile_caps();
        json!({
            "temperature": caps.temperature, "duration": caps.duration,
            "vapor_intensity": caps.vapor_intensity, "intensity_step": caps.intensity_step,
            "boost_edit": caps.boost, "native_mood": caps.native_mood,
            "color": caps.color, "raw_animation": caps.raw_animation,
            "animations": caps.animations,
            "source": "family_capability_table",
        })
    })
}

async fn device_info(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    let puffco = cached_puffco_family(&s);
    Json(json!({
        "source": "cached_application_snapshot",
        "readback_verified": false,
        "connection": s.connection,
        "connected_family": if s.connection.status == ConnStatus::Connected { s.connected_device_family() } else { None },
        "device": s.device,
        "carta": s.carta,
        "active_slot": puffco.and(s.active_slot),
        "profile_capabilities": cached_profile_capabilities(puffco),
    }))
}

async fn list_profiles(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    let family = cached_puffco_family(&s);
    let profiles = if family.is_some() { s.profiles.as_slice() } else { &[] };
    Json(json!({
        "source": "cached_application_snapshot",
        "readback_verified": false,
        "available": family.is_some(),
        "family": family,
        "active_slot": family.and(s.active_slot),
        "profiles": profiles,
        "capabilities": cached_profile_capabilities(family),
    }))
}

async fn get_profile(State(st): State<Arc<ApiState>>, SlotPath(slot): SlotPath) -> ApiResult {
    let s = st.engine.snapshot();
    let family = cached_puffco_family(&s).ok_or_else(|| ApiError::not_found("connected Puffco profile"))?;
    let mut matches = s.profiles.iter().filter(|profile| profile.slot == slot);
    let profile = matches.next().ok_or_else(|| ApiError::not_found(&format!("profile slot {slot}")))?;
    if matches.next().is_some() { return Err(ApiError::with_status(StatusCode::CONFLICT, "duplicate cached profile slot")); }
    Ok(Json(json!({
        "source": "cached_application_snapshot", "readback_verified": false,
        "family": family, "active": s.active_slot == Some(slot), "profile": profile,
        "capabilities": cached_profile_capabilities(Some(family)),
    })))
}

async fn ws(ws: WebSocketUpgrade, State(st): State<Arc<ApiState>>, Extension(lifecycle): Extension<WsLifecycle>, Extension(writes): Extension<ApiWritePolicy>) -> Response {
    let lease = match lifecycle.0.as_ref() {
        Some(service) => match service.admit() {
            Some(lease) => Some(lease),
            None => return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "API server is shutting down"}))).into_response(),
        },
        None => None,
    };
    let engine = st.engine.clone();
    // The lease is captured before Axum spawns the upgrade task. If the upgrade
    // fails, Axum drops the never-invoked callback and this lease is released.
    ws.max_message_size(256 * 1024).max_frame_size(64 * 1024).on_upgrade(move |socket| ws_loop(socket, engine, lease, writes))
}

async fn ws_loop(mut socket: WebSocket, engine: Engine, lease: Option<WsLease>, writes: ApiWritePolicy) {
    let cancelled = run_ws_until_shutdown(
        lease.as_ref().map(|l| &*l.service),
        ws_work(&mut socket, &engine, writes),
    ).await;
    if cancelled {
        // Best-effort Going Away signal, bounded even for a nonreading peer.
        // It is not a handshake proof; dropping the socket is the release.
        let _ = tokio::time::timeout(WS_CLOSE_WAIT, socket.send(Message::Close(Some(
            axum::extract::ws::CloseFrame { code: 1001, reason: "server shutting down".into() },
        )))).await;
    }
    // A drained lease proves the upgraded socket is already dropped.
    drop(socket);
    drop(lease);
}

async fn ws_work(socket: &mut WebSocket, engine: &Engine, writes: ApiWritePolicy) {
    let mut rx = engine.subscribe();
    if let Ok(txt) = serde_json::to_string(&*engine.snapshot()) {
        if socket.send(Message::Text(txt.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            changed = rx.changed() => {
                if changed.is_err() {
                    break;
                }
                let snap = rx.borrow_and_update().clone();
                if let Ok(txt) = serde_json::to_string(&*snap) {
                    if socket.send(Message::Text(txt.into())).await.is_err() {
                        break;
                    }
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(t))) => {
                        let reply = ws_handle_text_with_policy(engine, t.as_str(), writes).await;
                        if socket.send(Message::Text(reply.into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(_))) => {
                        if socket.send(Message::Text(ws_binary_reply().into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                }
            }
        }
    }
}

pub const WS_COMMANDS: &[&str] = &[
    "ping", "help", "device.scan", "device.scan_status", "device.connect", "device.disconnect",
    "device.refresh", "device.power_off", "device.sleep", "device.wake", "device.brightness", "device.stealth",
    "device.ready_slot", "device.name", "device.quick_temp", "session.start", "session.stop", "session.boost",
    "session.add_temp", "session.add_time", "session.select", "profile.save", "profiles.reload", "curve.save",
    "curves.delete", "curves.import", "curves.run", "curves.stop", "curves.share", "curves.duplicate",
    "curves.preview", "lantern.select", "lantern.start", "lantern.stop", "led.get", "led.palettes", "led.shows",
    "led.scenes", "led.params.set", "led.start", "led.stop", "led.scene.start", "led.show.save", "led.show.delete",
    "led.show.run", "led.show.stop", "led.session_glow.set", "led.schedule.set", "settings.patch", "session.delete",
    "sessions.clear", "result.dismiss", "daily.reroll", "daily.dismiss", "daily.show",
];

fn ws_error_reply(id: Option<serde_json::Value>, error: impl Into<String>) -> String {
    json!({
        "type": "reply",
        "id": id.unwrap_or(serde_json::Value::Null),
        "ok": false,
        "error": error.into(),
    })
    .to_string()
}

/// Reply for a binary WebSocket frame: binary payloads get a JSON error instead of closing the socket.
pub fn ws_binary_reply() -> String {
    ws_error_reply(None, "binary frames are not supported; send UTF-8 text JSON commands (e.g. {\"cmd\":\"help\"})")
}

/// Handle one WebSocket text frame and return the text frame to send back.
pub async fn ws_handle_text(engine: &Engine, text: &str) -> String {
    // Direct in-process helper, not an exposed network admission path.
    ws_handle_text_with_policy(engine, text, ApiWritePolicy(true)).await
}

async fn ws_handle_text_with_policy(engine: &Engine, text: &str, writes: ApiWritePolicy) -> String {
    let trimmed = text.trim();
    if trimmed == "ping" {
        return "pong".to_string();
    }
    let msg: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(e) => return ws_error_reply(None, format!("invalid JSON: {e}")),
    };
    if !msg.is_object() {
        return ws_error_reply(None, "command must be a JSON object, e.g. {\"cmd\":\"help\"}");
    }
    let id = msg.get("id").cloned();
    match ws_command(engine, &msg, writes).await {
        Ok(data) => {
            let mut resp = json!({ "type": "reply", "ok": true, "data": data });
            if let Some(i) = id {
                resp["id"] = i;
            }
            resp.to_string()
        }
        Err(e) => ws_error_reply(id, dewpoint_core::engine::friendly_error(&e)),
    }
}

/// Run one WebSocket command against the engine. The args value is the command object carrying the parameters.
pub async fn handle_ws_command(engine: &Engine, cmd: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let cmd = cmd.trim();
    let res = if cmd.is_empty() {
        Err(ws_missing_cmd())
    } else {
        dispatch_ws(engine, cmd, args).await
    };
    res.map_err(|e| dewpoint_core::engine::friendly_error(&e))
}

fn ws_missing_cmd() -> CoreError {
    CoreError::Invalid("missing 'cmd' (string); send {\"cmd\":\"help\"} for the list".into())
}

async fn ws_command(engine: &Engine, msg: &serde_json::Value, writes: ApiWritePolicy) -> Result<serde_json::Value, CoreError> {
    let cmd = match msg.get("cmd").or_else(|| msg.get("op")) {
        Some(serde_json::Value::String(s)) => s.trim(),
        None | Some(serde_json::Value::Null) => return Err(ws_missing_cmd()),
        Some(_) => return Err(CoreError::Invalid("'cmd' must be a string; send {\"cmd\":\"help\"} for the list".into())),
    };
    if cmd.is_empty() {
        return Err(ws_missing_cmd());
    }
    // An explicit read-only allowlist includes only commands without Store,
    // device, or service mutation. Unknown commands keep the existing error.
    if !writes.0 && !matches!(cmd,
        "ping" | "help" | "device.scan_status" | "curves.preview" | "led.get"
        | "led.palettes" | "led.scenes" | "led.shows") {
        // Unknown names must not reach a future unlisted mutating handler.
        return Err(CoreError::Invalid(if WS_COMMANDS.contains(&cmd) {
            WRITES_DISABLED.into()
        } else {
            format!("unknown command '{cmd}' (send the help command for the list)")
        }));
    }
    let mut result = dispatch_ws(engine, cmd, msg).await?;
    if cmd == "help" { result["writes_enabled"] = json!(writes.0); }
    Ok(result)
}

fn ws_str<'a>(msg: &'a serde_json::Value, key: &str) -> Result<&'a str, CoreError> {
    msg.get(key).and_then(|v| v.as_str()).ok_or_else(|| CoreError::Invalid(format!("'{key}' (string) is required")))
}

fn ws_f64(msg: &serde_json::Value, key: &str) -> Result<f64, CoreError> {
    let v = msg.get(key).and_then(|v| v.as_f64()).ok_or_else(|| CoreError::Invalid(format!("'{key}' (number) is required")))?;
    if !v.is_finite() {
        return Err(CoreError::Invalid(format!("'{key}' must be a finite number")));
    }
    Ok(v)
}

fn ws_id<'a>(msg: &'a serde_json::Value, key: &str, what: &str) -> Result<&'a str, CoreError> {
    let id = ws_str(msg, key)?;
    if !is_valid_id(id, MAX_ID_LEN) {
        return Err(CoreError::Invalid(format!("invalid {what}: must be 1-{MAX_ID_LEN} characters without control characters")));
    }
    Ok(id)
}

fn ws_slot(msg: &serde_json::Value, key: &str) -> Result<Option<u8>, CoreError> {
    match msg.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => {
            let n = v.as_u64().filter(|n| *n < SLOT_COUNT as u64).ok_or_else(|| CoreError::Invalid(format!("'{key}' must be 0-3 or null")))?;
            Ok(Some(n as u8))
        }
    }
}

fn ws_points(msg: &serde_json::Value) -> Result<usize, CoreError> {
    match msg.get("points") {
        None | Some(serde_json::Value::Null) => Ok(CURVE_SAMPLE_DEFAULT),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| CoreError::Invalid("'points' must be an integer between 2 and 500".into()))?;
            Ok(clamp_points(n))
        }
    }
}

fn parse_hex_color(s: &str) -> Option<Rgb> {
    let t = s.trim();
    let h = t.strip_prefix('#').unwrap_or(t);
    if h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
        Rgb::from_hex(h)
    } else {
        None
    }
}

/// Accepts "#rrggbb", {r,g,b,anim?} or null (default colour).
fn parse_color_value(v: &serde_json::Value) -> Result<Rgb, CoreError> {
    match v {
        serde_json::Value::Null => Ok(Rgb::default()),
        serde_json::Value::String(s) => parse_hex_color(s)
            .ok_or_else(|| CoreError::Invalid(format!("invalid 'color': '{s}' is not a #rrggbb hex color"))),
        serde_json::Value::Object(map) => {
            let mut map = map.clone();
            if !map.contains_key("anim") {
                map.insert("anim".to_string(), serde_json::Value::from(Rgb::default().anim));
            }
            serde_json::from_value::<Rgb>(serde_json::Value::Object(map))
                .map_err(|e| CoreError::Invalid(format!("invalid 'color': {e}")))
        }
        _ => Err(CoreError::Invalid("invalid 'color': expected a #rrggbb string or {r,g,b,anim?} object".into())),
    }
}

fn deserialize_nullable<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(d)?))
}

fn deserialize_secondary<'de, D>(d: D) -> Result<Option<Option<Rgb>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match Option::<serde_json::Value>::deserialize(d)? {
        None | Some(serde_json::Value::Null) => Ok(Some(None)),
        Some(other) => parse_color_value(&other).map(|c| Some(Some(c))).map_err(serde::de::Error::custom),
    }
}

/// Partial LED parameter update; absent fields keep their current value, null clears optional ones.
#[derive(Deserialize, Default)]
struct LedParamsPatch {
    #[serde(default)]
    speed: Option<f32>,
    #[serde(default)]
    intensity: Option<f32>,
    #[serde(default)]
    brightness: Option<f32>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    palette: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_secondary")]
    secondary: Option<Option<Rgb>>,
}

impl LedParamsPatch {
    fn is_empty(&self) -> bool {
        self.speed.is_none() && self.intensity.is_none() && self.brightness.is_none() && self.palette.is_none() && self.secondary.is_none()
    }

    fn over(self, base: LedParamsPatch) -> LedParamsPatch {
        LedParamsPatch {
            speed: self.speed.or(base.speed),
            intensity: self.intensity.or(base.intensity),
            brightness: self.brightness.or(base.brightness),
            palette: self.palette.or(base.palette),
            secondary: self.secondary.or(base.secondary),
        }
    }

    fn apply(&self, base: &LedParams) -> Result<LedParams, CoreError> {
        let mut out = base.clone();
        if let Some(v) = self.speed {
            if !v.is_finite() {
                return Err(CoreError::Invalid("'speed' must be a finite number".into()));
            }
            out.speed = v;
        }
        if let Some(v) = self.intensity {
            if !v.is_finite() {
                return Err(CoreError::Invalid("'intensity' must be a finite number".into()));
            }
            out.intensity = v;
        }
        if let Some(v) = self.brightness {
            if !v.is_finite() {
                return Err(CoreError::Invalid("'brightness' must be a finite number".into()));
            }
            out.brightness = v;
        }
        if let Some(p) = &self.palette {
            out.palette = p.clone();
        }
        if let Some(s) = self.secondary {
            out.secondary = s;
        }
        Ok(out.normalized())
    }
}

fn ws_kind(msg: &serde_json::Value) -> Result<LanternKind, CoreError> {
    let kind_id = msg
        .get("kind")
        .or_else(|| msg.get("effect"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| CoreError::Invalid("'kind' (string) is required".into()))?;
    LanternKind::from_id(kind_id).ok_or_else(|| CoreError::Invalid(format!("unknown lantern effect '{kind_id}'")))
}

fn ws_params_patch(msg: &serde_json::Value) -> Result<LedParamsPatch, CoreError> {
    let nested = match msg.get("params") {
        None | Some(serde_json::Value::Null) => LedParamsPatch::default(),
        Some(v @ serde_json::Value::Object(_)) => {
            serde_json::from_value::<LedParamsPatch>(v.clone()).map_err(|e| CoreError::Invalid(format!("invalid 'params': {e}")))?
        }
        Some(_) => return Err(CoreError::Invalid("'params' must be an object".into())),
    };
    let top = serde_json::from_value::<LedParamsPatch>(msg.clone()).map_err(|e| CoreError::Invalid(format!("invalid LED params: {e}")))?;
    Ok(top.over(nested))
}

fn show_slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if out.len() >= 44 {
            break;
        }
        let lc = c.to_ascii_lowercase();
        if lc.is_ascii_alphanumeric() {
            out.push(lc);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "led-show".to_string() } else { out }
}

fn unique_show_id(engine: &Engine, name: &str) -> String {
    let shows = engine.snapshot().led.shows.clone();
    let taken = |id: &str| shows.iter().any(|s| s.id == id);
    let base = show_slug(name);
    if !taken(&base) {
        return base;
    }
    for n in 2..=9999u32 {
        let cand = format!("{base}-{n}");
        if !taken(&cand) {
            return cand;
        }
    }
    format!("{base}-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0))
}

fn prepare_show_for_save(engine: &Engine, show: &mut LedShow) -> Result<(), CoreError> {
    show.builtin = false;
    if show.id.trim().is_empty() {
        show.id = unique_show_id(engine, &show.name);
    } else if !is_valid_id(&show.id, MAX_ID_LEN) {
        return Err(CoreError::Invalid(format!("invalid show id: must be 1-{MAX_ID_LEN} characters without control characters")));
    }
    show.validate()
}

fn parse_lantern_req(msg: &serde_json::Value) -> Result<(LanternKind, Rgb), CoreError> {
    let kind_id = ws_str(msg, "kind")?;
    let kind = LanternKind::from_id(kind_id).ok_or_else(|| CoreError::Invalid(format!("unknown lantern effect '{kind_id}'")))?;
    let color = match msg.get("color") {
        None | Some(serde_json::Value::Null) => Rgb::default(),
        Some(c) => parse_color_value(c)?,
    };
    Ok((kind, color))
}

async fn dispatch_ws(engine: &Engine, cmd: &str, msg: &serde_json::Value) -> Result<serde_json::Value, CoreError> {
    match cmd {
        "ping" => Ok(json!("pong")),
        "help" => Ok(json!({
            "commands": WS_COMMANDS,
            "count": WS_COMMANDS.len(),
            "usage": "Send a JSON object like {\"cmd\":\"session.start\",\"slot\":0,\"id\":1}. 'id' is echoed as the request id only (number or string). Curve commands take 'curve_id', device.connect takes 'device_id', session.delete takes 'session_id'. settings.patch takes a 'settings' object or inline fields: api_enabled, api_port, auto_record, emergency_cutoff, notify_unlocks, curve_driver_live, live_scoring, onboarding_done, pairing_experienced, pairing_tutorial_done, minimize_to_tray, window_opacity, hud_opacity, theme (appearance catalogue id). LED commands: led.start takes 'kind' (or 'effect'), 'color' (#rrggbb or {r,g,b,anim?}) and optional 'params' (or inline speed, intensity, brightness, palette, secondary); led.params.set takes 'params' or inline fields; led.scene.start takes 'scene_id'; led.show.save takes 'show'; led.show.run and led.show.delete take 'show_id'; led.session_glow.set takes 'enabled'; led.schedule.set takes 'schedule' (object or null). Replies: {type:reply, id, ok, data|error}. Raw text 'ping' replies 'pong'; {\"cmd\":\"ping\"} replies with data \"pong\"."
        })),
        "device.scan" => {
            engine.call(Op::Scan).await?;
            Ok(json!({ "scanning": true }))
        }
        "device.scan_status" => {
            let s = engine.snapshot();
            Ok(json!({ "scanning": s.scan.scanning, "bluetooth_on": s.scan.bluetooth_on, "devices": s.scan.devices, "error": s.scan.error, "last_scan": s.scan.last_scan }))
        }
        "device.connect" => {
            let id = ws_str(msg, "device_id")?;
            if !is_valid_id(id, MAX_DEVICE_ID_LEN) {
                return Err(CoreError::Invalid(format!("invalid device_id: must be 1-{MAX_DEVICE_ID_LEN} characters without control characters")));
            }
            engine.call(Op::Connect { id: id.to_string() }).await?;
            Ok(json!({ "connected": true }))
        }
        "device.disconnect" => { engine.call(Op::Disconnect).await?; Ok(json!({ "connected": false })) }
        "device.refresh" => { engine.call(Op::RefreshAll).await?; Ok(json!({ "refreshed": true })) }
        "device.power_off" => { engine.call(Op::PowerOff).await?; Ok(json!({ "ok": true })) }
        "device.sleep" => { engine.call(Op::Sleep).await?; Ok(json!({ "ok": true })) }
        "device.wake" => { engine.call(Op::Wake).await?; Ok(json!({ "ok": true })) }
        "device.brightness" => {
            let raw = msg.get("value").ok_or_else(|| CoreError::Invalid("'value' (integer 0-255) is required".into()))?;
            let value = raw.as_u64().and_then(|v| u8::try_from(v).ok()).ok_or_else(|| CoreError::Invalid("'value' must be an integer between 0 and 255".into()))?;
            engine.call(Op::SetBrightness { value }).await?;
            Ok(json!({ "brightness": value }))
        }
        "device.stealth" => {
            let on = msg.get("on").and_then(|v| v.as_bool()).ok_or_else(|| CoreError::Invalid("'on' (bool) is required".into()))?;
            engine.call(Op::SetStealth { on }).await?;
            Ok(json!({ "stealth": on }))
        }
        "device.ready_slot" => {
            let slot = ws_slot(msg, "slot")?;
            engine.call(Op::SetReadySlot { slot }).await?;
            Ok(json!({ "ready_slot": slot }))
        }
        "device.name" => {
            let name = ws_str(msg, "name")?;
            engine.call(Op::SetDeviceName { name: name.to_string() }).await?;
            Ok(json!({ "name": name }))
        }
        "device.quick_temp" => {
            let raw = msg.get("temp_f").or_else(|| msg.get("delta_f")).ok_or_else(|| CoreError::Invalid("'temp_f' (number) is required".into()))?;
            let temp_f = raw.as_f64().filter(|f| f.is_finite()).ok_or_else(|| CoreError::Invalid("'temp_f' (finite number) is required".into()))?;
            engine.call(Op::QuickTemp { temp_f }).await?;
            Ok(json!({ "temp_f": temp_f }))
        }
        "session.start" => {
            let slot = ws_slot(msg, "slot")?;
            engine.call(Op::Start { slot }).await?;
            Ok(json!({ "started": true }))
        }
        "session.stop" => { engine.call(Op::Stop).await?; Ok(json!({ "stopped": true })) }
        "session.boost" => { engine.call(Op::Boost).await?; Ok(json!({ "boosted": true })) }
        "session.add_temp" => { engine.call(Op::AddTemp { delta_f: ws_f64(msg, "delta_f")? }).await?; Ok(json!({ "ok": true })) }
        "session.add_time" => { engine.call(Op::AddTime { delta_s: ws_f64(msg, "delta_s")? }).await?; Ok(json!({ "ok": true })) }
        "session.select" => {
            let slot = ws_slot(msg, "slot")?.ok_or_else(|| CoreError::Invalid("'slot' (0-3) is required".into()))?;
            engine.call(Op::SelectSlot { slot }).await?;
            Ok(json!({ "slot": slot }))
        }
        "session.delete" => { engine.call(Op::DeleteSession { id: ws_id(msg, "session_id", "session_id")?.to_string() }).await?; Ok(json!({ "deleted": true })) }
        "sessions.clear" => { engine.call(Op::ClearSessions).await?; Ok(json!({ "cleared": true })) }
        "profile.save" => {
            let mut profile: Profile = serde_json::from_value(msg.get("profile").cloned().ok_or_else(|| CoreError::Invalid("'profile' object is required".into()))?)
                .map_err(|e| CoreError::Invalid(format!("invalid profile: {e}")))?;
            if let Some(s) = ws_slot(msg, "slot")? {
                profile.slot = s;
            }
            if profile.slot >= SLOT_COUNT {
                return Err(CoreError::Invalid("'slot' must be 0-3".into()));
            }
            engine.call(Op::SaveProfile { profile: profile.clone() }).await?;
            Ok(json!({ "saved": true, "slot": profile.slot }))
        }
        "profiles.reload" => { engine.call(Op::ReloadProfiles).await?; Ok(json!({ "reloaded": true })) }
        "curve.save" => {
            let curve: Curve = serde_json::from_value(msg.get("curve").cloned().ok_or_else(|| CoreError::Invalid("'curve' object is required".into()))?)
                .map_err(|e| CoreError::Invalid(format!("invalid curve: {e}")))?;
            engine.call(Op::SaveCurve { curve }).await?;
            Ok(json!({ "saved": true }))
        }
        "curves.delete" => { engine.call(Op::DeleteCurve { id: ws_id(msg, "curve_id", "curve_id")?.to_string() }).await?; Ok(json!({ "deleted": true })) }
        "curves.import" => { engine.call(Op::ImportCurve { code: ws_str(msg, "code")?.to_string() }).await?; Ok(json!({ "imported": true })) }
        "curves.run" => { engine.call(Op::RunCurve { id: ws_id(msg, "curve_id", "curve_id")?.to_string() }).await?; Ok(json!({ "running": true })) }
        "curves.stop" => { engine.call(Op::StopCurve).await?; Ok(json!({ "stopped": true })) }
        "curves.share" => {
            let id = ws_id(msg, "curve_id", "curve_id")?;
            let curve = engine.store_data().find_curve(id).ok_or_else(|| CoreError::Invalid("curve not found".into()))?;
            engine.call(Op::MarkCurveShared { id: curve.id.clone() }).await?;
            Ok(json!({ "id": curve.id, "name": curve.name, "code": curve.share_code() }))
        }
        "curves.duplicate" => {
            let c = duplicate_curve(engine, ws_id(msg, "curve_id", "curve_id")?).await?;
            Ok(json!({ "curve": c }))
        }
        "curves.preview" => {
            let curve: Curve = if let Some(c) = msg.get("curve").filter(|v| !v.is_null()) {
                serde_json::from_value(c.clone()).map_err(|e| CoreError::Invalid(format!("invalid curve: {e}")))?
            } else if let Some(id) = msg.get("curve_id").and_then(|v| v.as_str()) {
                if !is_valid_id(id, MAX_ID_LEN) {
                    return Err(CoreError::Invalid(format!("invalid curve_id: must be 1-{MAX_ID_LEN} characters without control characters")));
                }
                engine.store_data().find_curve(id).ok_or_else(|| CoreError::Invalid("curve not found".into()))?
            } else {
                return Err(CoreError::Invalid("send 'curve' object or 'curve_id'".into()));
            };
            curve.validate()?;
            let points = ws_points(msg)?;
            Ok(json!({ "name": curve.name, "duration_s": curve.duration_s, "points": sample_points(&curve, points) }))
        }
        "lantern.select" => {
            let (kind, color) = parse_lantern_req(msg)?;
            engine.call(Op::LanternSelect { kind, color }).await?;
            Ok(json!({ "kind": kind.id(), "color": color }))
        }
        "lantern.start" => {
            let (kind, color) = parse_lantern_req(msg)?;
            engine.call(Op::LanternStart { kind, color }).await?;
            Ok(json!({ "kind": kind.id(), "active": true }))
        }
        "lantern.stop" => { engine.call(Op::LanternStop).await?; Ok(json!({ "active": false })) }
        "led.get" => Ok(json!(engine.snapshot().led.clone())),
        "led.palettes" => Ok(json!({ "palettes": engine.snapshot().led.palettes })),
        "led.shows" => Ok(json!({ "shows": engine.snapshot().led.shows })),
        "led.scenes" => Ok(json!({ "scenes": engine.snapshot().led.scenes })),
        "led.params.set" => {
            let patch = ws_params_patch(msg)?;
            let params = patch.apply(&engine.snapshot().led.params)?;
            engine.call(Op::SetLedParams { params }).await?;
            let snap = engine.snapshot();
            Ok(json!({ "params": snap.led.params }))
        }
        "led.start" => {
            let kind = ws_kind(msg)?;
            let color = match msg.get("color") {
                None | Some(serde_json::Value::Null) => Rgb::default(),
                Some(c) => parse_color_value(c)?,
            };
            let patch = ws_params_patch(msg)?;
            if patch.is_empty() {
                engine.call(Op::LanternStart { kind, color }).await?;
                Ok(json!({ "kind": kind.id(), "active": true }))
            } else {
                let params = patch.apply(&engine.snapshot().led.params)?;
                engine.call(Op::LanternStartWith { kind, color, params: params.clone() }).await?;
                Ok(json!({ "kind": kind.id(), "active": true, "params": params }))
            }
        }
        "led.stop" => { engine.call(Op::LanternStop).await?; Ok(json!({ "active": false })) }
        "led.scene.start" => {
            let id = match msg.get("scene_id").and_then(|v| v.as_str()) {
                Some(s) => s.to_string(),
                None => match msg.get("id").and_then(|v| v.as_str()) {
                    Some(s) => s.to_string(),
                    None => return Err(CoreError::Invalid("'scene_id' (string) is required".into())),
                },
            };
            if !is_valid_id(&id, MAX_ID_LEN) {
                return Err(CoreError::Invalid(format!("invalid scene_id: must be 1-{MAX_ID_LEN} characters without control characters")));
            }
            let scene = engine.snapshot().led.scenes.iter().find(|s| s.id == id).cloned()
                .ok_or_else(|| CoreError::Invalid(format!("scene '{id}' not found")))?;
            engine.call(Op::LanternStartWith { kind: scene.kind, color: scene.color, params: scene.params.clone() }).await?;
            Ok(json!({ "scene": scene.id, "kind": scene.kind.id(), "active": true }))
        }
        "led.show.save" => {
            let val = msg.get("show").filter(|v| !v.is_null()).ok_or_else(|| CoreError::Invalid("'show' object is required".into()))?;
            let mut show: LedShow = serde_json::from_value(val.clone()).map_err(|e| CoreError::Invalid(format!("invalid show: {e}")))?;
            prepare_show_for_save(engine, &mut show)?;
            engine.call(Op::SaveLedShow { show: show.clone() }).await?;
            let saved = engine.snapshot().led.shows.iter().find(|s| s.id == show.id).cloned().unwrap_or(show);
            Ok(json!({ "saved": true, "id": saved.id, "show": saved }))
        }
        "led.show.delete" => {
            let id = ws_id(msg, "show_id", "show_id")?.to_string();
            engine.call(Op::DeleteLedShow { id }).await?;
            Ok(json!({ "deleted": true }))
        }
        "led.show.run" => {
            let id = ws_id(msg, "show_id", "show_id")?.to_string();
            engine.call(Op::RunLedShow { id: id.clone() }).await?;
            Ok(json!({ "running": true, "show_id": id }))
        }
        "led.show.stop" => { engine.call(Op::StopLedShow).await?; Ok(json!({ "stopped": true })) }
        "led.session_glow.set" => {
            let enabled = msg.get("enabled").and_then(|v| v.as_bool()).ok_or_else(|| CoreError::Invalid("'enabled' (bool) is required".into()))?;
            engine.call(Op::SetAutoSessionLed { on: enabled }).await?;
            Ok(json!({ "auto_session_led": engine.snapshot().led.auto_session_led }))
        }
        "led.schedule.set" => {
            let schedule = match msg.get("schedule") {
                None => return Err(CoreError::Invalid("'schedule' (object or null) is required".into())),
                Some(serde_json::Value::Null) => LedSchedule::default(),
                Some(v @ serde_json::Value::Object(_)) => {
                    serde_json::from_value::<LedSchedule>(v.clone()).map_err(|e| CoreError::Invalid(format!("invalid schedule: {e}")))?
                }
                Some(_) => return Err(CoreError::Invalid("'schedule' must be an object or null".into())),
            };
            engine.call(Op::SetLedSchedule { schedule }).await?;
            Ok(json!({ "schedule": engine.snapshot().led.schedule }))
        }
        "settings.patch" => {
            let body = match msg.get("settings") {
                Some(v) => v.clone(),
                None => msg.clone(),
            };
            if !body.is_object() {
                return Err(CoreError::Invalid("'settings' must be an object of settings fields".into()));
            }
            let patch: SettingsPatch = serde_json::from_value(body).map_err(|e| CoreError::Invalid(format!("invalid settings patch: {e}")))?;
            if let Some(port) = patch.api_port {
                if port < 1024 {
                    return Err(CoreError::Invalid("'api_port' must be between 1024 and 65535".into()));
                }
            }
            engine.call(Op::UpdateSettings(Box::new(patch))).await?;
            Ok(json!({ "settings": engine.snapshot().settings }))
        }
        "result.dismiss" => { engine.call(Op::DismissResult).await?; Ok(json!({ "dismissed": true })) }
        "daily.reroll" | "daily.dismiss" | "daily.show" => {
            let op = match cmd {
                "daily.reroll" => Op::RerollDaily,
                "daily.dismiss" => Op::DismissDaily,
                _ => Op::ShowDaily,
            };
            engine.call(op).await?;
            Ok(json!({ "daily": engine.snapshot().daily }))
        }
        other => Err(CoreError::Invalid(format!("unknown command '{other}' (send the help command for the list)"))),
    }
}

async fn run_op(st: &ApiState, op: Op) -> Result<Json<serde_json::Value>, ApiError> {
    st.engine.call(op).await?;
    Ok(ok())
}

async fn scan(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::Scan).await
}

async fn get_scan(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    Json(serde_json::json!({ "scanning": s.scan.scanning, "bluetooth_on": s.scan.bluetooth_on, "devices": s.scan.devices, "error": s.scan.error, "last_scan": s.scan.last_scan }))
}

#[derive(Deserialize)]
struct ConnectReq {
    id: String,
}

async fn connect(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<ConnectReq>) -> ApiResult {
    if !is_valid_id(&req.id, MAX_DEVICE_ID_LEN) {
        return Err(ApiError::bad_request(format!("invalid device id: must be 1-{MAX_DEVICE_ID_LEN} characters without control characters")));
    }
    run_op(&st, Op::Connect { id: req.id }).await
}

#[derive(Deserialize, Default)]
struct ConnectDemoReq {
    #[serde(default)]
    family: Option<String>,
}

async fn connect_demo(State(st): State<Arc<ApiState>>, _gate: SimulatorEnabled, body: Option<ApiJson<ConnectDemoReq>>) -> ApiResult {
    // Test-harness only: SimulatorEnabled rejects with 404 before the body is read unless DEWPOINT_ENABLE_SIMULATOR=1.
    let req = body.map(|b| b.0).unwrap_or_default();
    let family = match req.family.as_deref().map(|f| f.to_ascii_lowercase()).as_deref() {
        Some("proxy") => Family::Proxy,
        _ => Family::Peak,
    };
    run_op(&st, Op::ConnectSimulator { family }).await
}

async fn disconnect(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::Disconnect).await
}

async fn refresh(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::RefreshAll).await
}

async fn power_off(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::PowerOff).await
}

async fn sleep(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::Sleep).await
}

async fn wake(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::Wake).await
}

#[derive(Deserialize)]
struct StartReq {
    #[serde(default)]
    slot: Option<u8>,
}

async fn session_start(State(st): State<Arc<ApiState>>, body: Option<ApiJson<StartReq>>) -> ApiResult {
    let slot = body.and_then(|b| b.0.slot);
    if let Some(s) = slot {
        if s >= SLOT_COUNT {
            return Err(ApiError::bad_request("slot must be between 0 and 3"));
        }
    }
    run_op(&st, Op::Start { slot }).await
}

async fn session_stop(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::Stop).await
}

async fn session_boost(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::Boost).await
}

#[derive(Deserialize)]
struct DeltaReq {
    #[serde(default)]
    temp_f: Option<f64>,
    #[serde(default)]
    delta_f: Option<f64>,
    #[serde(default)]
    delta_s: Option<f64>,
}

async fn session_add_temp(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<DeltaReq>) -> ApiResult {
    let d = req.delta_f.ok_or_else(|| ApiError::bad_request("delta_f is required"))?;
    if !d.is_finite() {
        return Err(ApiError::bad_request("delta_f must be a finite number"));
    }
    run_op(&st, Op::AddTemp { delta_f: d }).await
}

async fn session_add_time(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<DeltaReq>) -> ApiResult {
    let d = req.delta_s.ok_or_else(|| ApiError::bad_request("delta_s is required"))?;
    if !d.is_finite() {
        return Err(ApiError::bad_request("delta_s must be a finite number"));
    }
    run_op(&st, Op::AddTime { delta_s: d }).await
}

#[derive(Deserialize)]
struct SlotReq {
    slot: u8,
}

async fn session_select(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<SlotReq>) -> ApiResult {
    if req.slot >= SLOT_COUNT {
        return Err(ApiError::bad_request("slot must be between 0 and 3"));
    }
    run_op(&st, Op::SelectSlot { slot: req.slot }).await
}

async fn quick_temp(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<DeltaReq>) -> ApiResult {
    let t = req.temp_f.or(req.delta_f).ok_or_else(|| ApiError::bad_request("temp_f is required"))?;
    if !t.is_finite() {
        return Err(ApiError::bad_request("temp_f must be a finite number"));
    }
    run_op(&st, Op::QuickTemp { temp_f: t }).await
}

async fn profiles_reload(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::ReloadProfiles).await
}

async fn save_profile(State(st): State<Arc<ApiState>>, SlotPath(slot): SlotPath, ApiJson(mut profile): ApiJson<Profile>) -> ApiResult {
    profile.slot = slot;
    run_op(&st, Op::SaveProfile { profile }).await
}

async fn list_curves(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "curves": st.engine.snapshot().curves }))
}

async fn get_curve(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> Result<Json<Curve>, ApiError> {
    st.engine.store_data().find_curve(&id).map(Json).ok_or_else(|| ApiError::not_found(&format!("curve '{id}'")))
}

async fn create_curve(State(st): State<Arc<ApiState>>, ApiJson(mut curve): ApiJson<Curve>) -> ApiResult {
    curve.builtin = false;
    curve.id.clear();
    run_op(&st, Op::SaveCurve { curve }).await
}

async fn update_curve(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId, ApiJson(mut curve): ApiJson<Curve>) -> ApiResult {
    curve.id = id;
    curve.builtin = false;
    run_op(&st, Op::SaveCurve { curve }).await
}

async fn import_curve(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<serde_json::Value>) -> ApiResult {
    let code = req.get("code").and_then(|v| v.as_str()).ok_or_else(|| ApiError::bad_request("code is required"))?;
    run_op(&st, Op::ImportCurve { code: code.to_string() }).await
}

async fn delete_curve(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> ApiResult {
    run_op(&st, Op::DeleteCurve { id }).await
}

async fn share_curve(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> Result<Json<serde_json::Value>, ApiError> {
    let curve = st.engine.store_data().find_curve(&id).ok_or_else(|| ApiError::not_found("curve"))?;
    Ok(Json(serde_json::json!({ "id": curve.id, "name": curve.name, "code": curve.share_code() })))
}

async fn mark_shared(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> ApiResult {
    run_op(&st, Op::MarkCurveShared { id }).await
}

async fn run_curve(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> ApiResult {
    run_op(&st, Op::RunCurve { id }).await
}

async fn stop_curve(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::StopCurve).await
}

#[derive(Deserialize)]
struct LanternReq {
    kind: String,
    #[serde(default)]
    color: Option<serde_json::Value>,
    #[serde(default)]
    params: Option<serde_json::Value>,
    #[serde(default)]
    speed: Option<f32>,
    #[serde(default)]
    intensity: Option<f32>,
    #[serde(default)]
    brightness: Option<f32>,
    #[serde(default, deserialize_with = "deserialize_nullable")]
    palette: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_secondary")]
    secondary: Option<Option<Rgb>>,
}

impl LanternReq {
    fn parse_kind(&self) -> Result<LanternKind, ApiError> {
        LanternKind::from_id(&self.kind).ok_or_else(|| ApiError::bad_request(format!("unknown lantern effect '{}'", self.kind)))
    }

    fn parse_color(&self) -> Result<Rgb, ApiError> {
        match &self.color {
            None => Ok(Rgb::default()),
            Some(v) => Ok(parse_color_value(v)?),
        }
    }

    fn params_patch(&self) -> Result<LedParamsPatch, ApiError> {
        let nested = match &self.params {
            None | Some(serde_json::Value::Null) => LedParamsPatch::default(),
            Some(v @ serde_json::Value::Object(_)) => {
                serde_json::from_value::<LedParamsPatch>(v.clone()).map_err(|e| ApiError::bad_request(format!("invalid params: {e}")))?
            }
            Some(_) => return Err(ApiError::bad_request("params must be an object")),
        };
        let top = LedParamsPatch {
            speed: self.speed,
            intensity: self.intensity,
            brightness: self.brightness,
            palette: self.palette.clone(),
            secondary: self.secondary,
        };
        Ok(top.over(nested))
    }
}

async fn lantern_select(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<LanternReq>) -> ApiResult {
    let kind = req.parse_kind()?;
    let color = req.parse_color()?;
    run_op(&st, Op::LanternSelect { kind, color }).await
}

async fn lantern_start(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<LanternReq>) -> ApiResult {
    let kind = req.parse_kind()?;
    let color = req.parse_color()?;
    let patch = req.params_patch()?;
    if patch.is_empty() {
        run_op(&st, Op::LanternStart { kind, color }).await
    } else {
        let params = patch.apply(&st.engine.snapshot().led.params)?;
        run_op(&st, Op::LanternStartWith { kind, color, params }).await
    }
}

async fn lantern_stop(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::LanternStop).await
}

// ------------------------------------------------------------------ LED system endpoints

async fn get_led(State(st): State<Arc<ApiState>>) -> Json<dewpoint_core::snapshot::LedInfo> {
    Json(st.engine.snapshot().led.clone())
}

async fn get_led_palettes(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    Json(json!({ "palettes": st.engine.snapshot().led.palettes }))
}

async fn get_led_scenes(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    Json(json!({ "scenes": st.engine.snapshot().led.scenes }))
}

async fn list_led_shows(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    Json(json!({ "shows": st.engine.snapshot().led.shows }))
}

async fn set_led_params(State(st): State<Arc<ApiState>>, ApiJson(patch): ApiJson<LedParamsPatch>) -> ApiResult {
    let params = patch.apply(&st.engine.snapshot().led.params)?;
    st.engine.call(Op::SetLedParams { params }).await?;
    let snap = st.engine.snapshot();
    Ok(Json(json!({ "ok": true, "params": snap.led.params })))
}

async fn start_led_scene(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> ApiResult {
    let scene = st
        .engine
        .snapshot()
        .led
        .scenes
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .ok_or_else(|| ApiError::not_found(&format!("scene '{id}'")))?;
    st.engine
        .call(Op::LanternStartWith { kind: scene.kind, color: scene.color, params: scene.params.clone() })
        .await?;
    Ok(Json(json!({ "ok": true, "scene": scene.id, "kind": scene.kind.id() })))
}

async fn create_led_show(State(st): State<Arc<ApiState>>, ApiJson(mut show): ApiJson<LedShow>) -> ApiResult {
    prepare_show_for_save(&st.engine, &mut show)?;
    st.engine.call(Op::SaveLedShow { show: show.clone() }).await?;
    let saved = st.engine.snapshot().led.shows.iter().find(|s| s.id == show.id).cloned().unwrap_or(show);
    Ok(Json(json!({ "ok": true, "id": saved.id, "show": saved })))
}

async fn delete_led_show(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> ApiResult {
    run_op(&st, Op::DeleteLedShow { id }).await
}

async fn run_led_show(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> ApiResult {
    run_op(&st, Op::RunLedShow { id }).await
}

async fn led_show_stop(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::StopLedShow).await
}

#[derive(Deserialize)]
struct SessionGlowReq {
    enabled: bool,
}

async fn set_session_glow(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<SessionGlowReq>) -> ApiResult {
    run_op(&st, Op::SetAutoSessionLed { on: req.enabled }).await
}

async fn put_led_schedule(State(st): State<Arc<ApiState>>, ApiJson(schedule): ApiJson<Option<LedSchedule>>) -> ApiResult {
    run_op(&st, Op::SetLedSchedule { schedule: schedule.unwrap_or_default() }).await
}

async fn delete_led_schedule(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::SetLedSchedule { schedule: LedSchedule::default() }).await
}

#[derive(Deserialize)]
struct BrightnessReq {
    value: u8,
}

async fn set_brightness(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<BrightnessReq>) -> ApiResult {
    run_op(&st, Op::SetBrightness { value: req.value }).await
}

#[derive(Deserialize)]
struct StealthReq {
    on: bool,
}

async fn set_stealth(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<StealthReq>) -> ApiResult {
    run_op(&st, Op::SetStealth { on: req.on }).await
}

#[derive(Deserialize)]
struct ReadySlotReq {
    #[serde(default)]
    slot: Option<u8>,
}

async fn set_ready_slot(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<ReadySlotReq>) -> ApiResult {
    if let Some(s) = req.slot {
        if s >= SLOT_COUNT {
            return Err(ApiError::bad_request("slot must be 0-3 or null"));
        }
    }
    run_op(&st, Op::SetReadySlot { slot: req.slot }).await
}

#[derive(Deserialize)]
struct NameReq {
    name: String,
}

async fn set_device_name(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<NameReq>) -> ApiResult {
    run_op(&st, Op::SetDeviceName { name: req.name }).await
}

async fn list_sessions(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    Json(serde_json::json!({ "sessions": s.sessions, "stats": s.stats, "level": s.level }))
}

async fn get_session(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> Result<Json<dewpoint_core::session::SessionRecord>, ApiError> {
    st.engine.session_detail(&id).map(Json).ok_or_else(|| ApiError::not_found("session"))
}

async fn delete_session(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> ApiResult {
    run_op(&st, Op::DeleteSession { id }).await
}

async fn clear_sessions(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::ClearSessions).await
}

async fn achievements(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    Json(serde_json::json!({ "achievements": s.achievements, "level": s.level, "stats": s.stats }))
}

async fn get_settings(State(st): State<Arc<ApiState>>) -> Json<dewpoint_core::store::Settings> {
    Json(st.engine.snapshot().settings.clone())
}

async fn patch_settings(State(st): State<Arc<ApiState>>, ApiJson(patch): ApiJson<SettingsPatch>) -> ApiResult {
    if let Some(port) = patch.api_port {
        if port < 1024 {
            return Err(ApiError::bad_request("api_port must be between 1024 and 65535"));
        }
    }
    run_op(&st, Op::UpdateSettings(Box::new(patch))).await
}

async fn dismiss_result(State(st): State<Arc<ApiState>>) -> ApiResult {
    run_op(&st, Op::DismissResult).await
}

async fn export_data(State(st): State<Arc<ApiState>>) -> Json<dewpoint_core::store::StoreData> {
    Json(st.engine.store_data())
}

// ------------------------------------------------------------------ extended read endpoints

async fn telemetry(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    Json(telemetry_value(&st.engine.snapshot()))
}

fn telemetry_value(s: &Snapshot) -> serde_json::Value {
    json!({
        "connection": s.connection,
        "device": s.device,
        "carta": s.carta,
        "live": s.live,
        "session": s.session,
        "curve_run": s.curve_run,
        "active_slot": s.active_slot,
        "trace": s.trace,
    })
}

async fn stats(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    let mut grades = std::collections::BTreeMap::<String, u32>::new();
    let ranked = s.sessions.iter().filter(|x| x.grade != "-");
    for sess in ranked.clone() {
        *grades.entry(sess.grade.clone()).or_insert(0) += 1;
    }
    Json(json!({
        "stats": s.stats,
        "level": s.level,
        "grade_distribution": grades,
        "recent_average": ranked.clone().take(10).map(|x| x.total).sum::<f64>() / ranked.take(10).count().max(1) as f64,
        "daily": s.daily,
        "challenges_completed": s.stats.counters.challenges_completed,
    }))
}

async fn daily_handler(State(st): State<Arc<ApiState>>) -> Json<DailyInfo> {
    let s = st.engine.snapshot();
    Json(s.daily.clone())
}

async fn daily_action(st: &ApiState, op: Op) -> ApiResult {
    st.engine.call(op).await?;
    Ok(Json(json!({ "daily": st.engine.snapshot().daily })))
}

async fn reroll_daily(State(st): State<Arc<ApiState>>) -> ApiResult {
    daily_action(&st, Op::RerollDaily).await
}

async fn dismiss_daily(State(st): State<Arc<ApiState>>) -> ApiResult {
    daily_action(&st, Op::DismissDaily).await
}

async fn show_daily(State(st): State<Arc<ApiState>>) -> ApiResult {
    daily_action(&st, Op::ShowDaily).await
}

async fn activity(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    Json(json!({ "activity": s.activity }))
}

async fn devices(State(st): State<Arc<ApiState>>) -> Json<serde_json::Value> {
    let s = st.engine.snapshot();
    Json(json!({
        "connected": s.device,
        "carta": s.carta,
        "connection": s.connection,
        "scanning": s.scan.scanning,
        "bluetooth_on": s.scan.bluetooth_on,
        "devices": s.scan.devices,
        "error": s.scan.error,
        "last_scan": s.scan.last_scan,
    }))
}

fn clamp_points(n: u64) -> usize {
    n.min(CURVE_SAMPLE_MAX as u64).max(CURVE_SAMPLE_MIN as u64) as usize
}

fn parse_points(v: Option<&serde_json::Value>) -> Result<usize, ApiError> {
    match v {
        None | Some(serde_json::Value::Null) => Ok(CURVE_SAMPLE_DEFAULT),
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| ApiError::bad_request("'points' must be an integer between 2 and 500"))?;
            Ok(clamp_points(n))
        }
    }
}

fn sample_points(curve: &Curve, points: usize) -> Vec<serde_json::Value> {
    let n = points.clamp(CURVE_SAMPLE_MIN, CURVE_SAMPLE_MAX);
    let dur = curve.duration_s.max(1.0);
    (0..n)
        .map(|i| {
            let t = dur * i as f64 / (n - 1) as f64;
            json!({ "t": (t * 100.0).round() / 100.0, "temp_f": (curve.sample(t) * 10.0).round() / 10.0 })
        })
        .collect()
}

async fn sample_body(State(st): State<Arc<ApiState>>, ApiJson(req): ApiJson<serde_json::Value>) -> Result<Json<serde_json::Value>, ApiError> {
    let points = parse_points(req.get("points"))?;
    let curve: Curve = if let Some(c) = req.get("curve").filter(|v| !v.is_null()) {
        serde_json::from_value(c.clone()).map_err(|e| ApiError::bad_request(format!("invalid curve: {e}")))?
    } else if let Some(id) = req.get("id").and_then(|v| v.as_str()) {
        if !is_valid_id(id, MAX_ID_LEN) {
            return Err(ApiError::bad_request(format!("invalid curve id: must be 1-{MAX_ID_LEN} characters without control characters")));
        }
        st.engine.store_data().find_curve(id).ok_or_else(|| ApiError::not_found("curve"))?
    } else {
        return Err(ApiError::bad_request("send a 'curve' object or an 'id'"));
    };
    curve.validate()?;
    Ok(Json(json!({
        "id": curve.id,
        "name": curve.name,
        "duration_s": curve.duration_s,
        "keyframes": curve.keyframes,
        "points": sample_points(&curve, points),
    })))
}

#[derive(Deserialize, Default)]
struct SampleQuery {
    #[serde(default)]
    points: Option<usize>,
}

async fn sample_curve_endpoint(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId, Query(q): Query<SampleQuery>) -> Result<Json<serde_json::Value>, ApiError> {
    let curve = st.engine.store_data().find_curve(&id).ok_or_else(|| ApiError::not_found("curve"))?;
    let points = q.points.unwrap_or(CURVE_SAMPLE_DEFAULT).clamp(CURVE_SAMPLE_MIN, CURVE_SAMPLE_MAX);
    Ok(Json(json!({
        "id": curve.id,
        "name": curve.name,
        "duration_s": curve.duration_s,
        "keyframes": curve.keyframes,
        "points": sample_points(&curve, points),
    })))
}

async fn validate_curve(State(_st): State<Arc<ApiState>>, ApiJson(curve): ApiJson<Curve>) -> Json<serde_json::Value> {
    match curve.validate().and_then(|_| curve.validate_and_fix()) {
        Ok(fixed) => Json(json!({ "valid": true, "curve": fixed })),
        Err(e) => Json(json!({ "valid": false, "error": dewpoint_core::engine::friendly_error(&e) })),
    }
}

async fn duplicate_curve(engine: &Engine, id: &str) -> Result<Curve, CoreError> {
    let existing = engine.store_data();
    let src = existing.find_curve(id).ok_or(CoreError::Invalid(format!("curve '{id}' not found")))?;
    let taken_name = |nm: &str| existing.all_curves().iter().any(|c| c.name.eq_ignore_ascii_case(nm));
    let base_name = format!("{} copy", src.name);
    let mut name: String = base_name.chars().take(48).collect();
    if taken_name(&name) {
        for n in 2..500 {
            let cand: String = format!("{} {} copy", src.name, n).chars().take(48).collect();
            if !taken_name(&cand) {
                name = cand;
                break;
            }
        }
    }
    let taken_id = |cid: &str| existing.all_curves().iter().any(|c| c.id == cid);
    let base_id = slug(&name);
    let mut cid = base_id.clone();
    if taken_id(&cid) {
        for n in 2..500 {
            let cand = format!("{base_id}-{n}");
            if !taken_id(&cand) {
                cid = cand;
                break;
            }
        }
    }
    let mut c = src.clone();
    c.builtin = false;
    c.name = name;
    c.id = cid;
    c.created_at = String::new();
    engine.call(Op::SaveCurve { curve: c.clone() }).await?;
    let saved = engine.store_data().find_curve(&c.id).unwrap_or(c);
    Ok(saved)
}

async fn duplicate_curve_endpoint(State(st): State<Arc<ApiState>>, ValidPathId(id): ValidPathId) -> Result<Json<Curve>, ApiError> {
    let c = duplicate_curve(&st.engine, &id).await.map_err(|e| match e {
        CoreError::Invalid(_) => ApiError::not_found("curve"),
        other => ApiError::from(other),
    })?;
    Ok(Json(c))
}

async fn export_sessions_csv(State(st): State<Arc<ApiState>>) -> Response {
    fn esc(s: &str) -> String {
        if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_string()
        }
    }
    fn number(value: Option<f64>) -> String {
        value.filter(|v| v.is_finite()).map(|v| format!("{v:.1}")).unwrap_or_default()
    }
    let data = st.engine.store_data();
    let mut out = String::from("id,started_at,ended_at,device,kind,title,grade,score,xp,duration_s,planned_s,target_temp_f,avg_temp_f,max_temp_f,mean_abs_error_f,extraction_pct,tags,scoring_version,valid_samples,observed_window_s,covered_s,coverage_pct,min_temp_f,error_stddev_f,samples_in_target_band_pct,overshoot_f,reported_power_samples,observed_elapsed_s,planned_elapsed_pct\n");
    for r in &data.sessions {
        let score = r.score.as_ref();
        let legacy = score.filter(|s| s.scoring_version < dewpoint_core::scoring::SCORING_VERSION);
        let measurement = score.and_then(|s| s.measurement);
        let m = measurement.as_ref();
        let legacy_metrics = legacy.map(|s| s.metrics);
        let row = [
            esc(&r.id),
            esc(&r.started_at),
            esc(&r.ended_at),
            esc(&r.device_name),
            match r.kind { dewpoint_core::scoring::SessionKind::Curve => "curve", _ => "profile" }.into(),
            esc(&r.display_title()),
            legacy.map(|s| esc(&s.grade)).unwrap_or_default(),
            number(legacy.map(|s| s.total)),
            legacy.map(|s| s.xp.to_string()).unwrap_or_default(),
            number(if legacy.is_some() { Some(r.duration_s()) } else { m.and_then(|v| v.observed_elapsed_s) }),
            number(if legacy.is_some() { Some(r.planned_duration_s) } else { m.and_then(|v| v.planned_s) }),
            number(Some(r.target_temp_f)),
            number(legacy_metrics.map(|v| v.avg_temp_f).or_else(|| m.and_then(|v| v.avg_temp_f))),
            number(legacy_metrics.map(|v| v.max_temp_f).or_else(|| m.and_then(|v| v.max_temp_f))),
            number(legacy_metrics.map(|v| v.mean_abs_error_f).or_else(|| m.and_then(|v| v.mean_abs_error_f))),
            number(legacy_metrics.map(|v| v.extraction_pct)),
            legacy.map(|s| esc(&s.tags.join("; "))).unwrap_or_default(),
            score.map(|s| s.scoring_version.to_string()).unwrap_or_default(),
            m.map(|v| v.valid_samples.to_string()).unwrap_or_default(),
            number(m.and_then(|v| v.observed_window_s)),
            number(m.and_then(|v| v.covered_s)),
            number(m.and_then(|v| v.coverage_pct)),
            number(m.and_then(|v| v.min_temp_f)),
            number(m.and_then(|v| v.stability_f)),
            number(m.and_then(|v| v.target_tracking_pct)),
            number(m.and_then(|v| v.overshoot_f)),
            m.map(|v| v.reported_power_samples.to_string()).unwrap_or_default(),
            number(m.and_then(|v| v.observed_elapsed_s)),
            number(m.and_then(|v| v.planned_elapsed_pct)),
        ];
        out.push_str(&row.join(","));
        out.push('\n');
    }
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, "attachment; filename=\"dewpoint-sessions.csv\"".to_string()),
        ],
        out,
    )
        .into_response()
}

const OPENAPI_JSON: &str = r###"{"openapi":"3.0.3","info":{"title":"Dewpoint API","version":"0.3.0","description":"Local REST + WebSocket API for the Dewpoint Puffco companion. Read-only by default; only the local service owner may enable writes for the running listener. Physical session controls require a current verified device and exact captured control state. WebSocket clients receive a full snapshot on connect and on every change. Send {\"cmd\":\"<name>\", ..., \"id\": optional} to run commands (send {\"cmd\":\"help\"} for the list); replies look like {\"type\":\"reply\",\"id\":...,\"ok\":true,\"data\":...}. Errors are JSON {\"error\":\"...\"} for every status, including 404 unknown route and 405 wrong method. JSON request bodies are limited to 256 KiB; responses carry Cache-Control: no-store."},"servers":[{"url":"http://127.0.0.1:8137"}],"tags":[{"name":"system"},{"name":"device"},{"name":"session"},{"name":"profiles"},{"name":"curves"},{"name":"lantern"},{"name":"led"},{"name":"sessions"},{"name":"game"},{"name":"settings"}],"paths":{"/":{"get":{"summary":"API index with name, version and endpoint list","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/health":{"get":{"summary":"Service health","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/snapshot":{"get":{"summary":"Complete application snapshot","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/telemetry":{"get":{"summary":"Connection, device, read-only CARTA preview, live telemetry, session and trace","description":"live.temp_cadence reports host-observed temperature reply timing and accepted sample intervals when available; it is not an asserted device firmware sensor refresh rate. live.heater_raw_f is a measured value or null; live.heater_raw_status distinguishes measured, device-reported unavailable, read_failed and unobserved. Null is never a zero-degree reading. Proxy can explicitly report unavailable secondary telemetry while the primary chamber reading is monitored. carta.sample.battery_percent is a reported integer 0 to 100, or null for an unavailable value; zero remains a valid reported percentage. carta.sample.reported_setting_f is a reported value or null, never an active-session target. carta.sample.charging is true, false, or null for unknown. carta.sample.preset retains a numeric 1 to 5 or null; carta.sample.selection separately reports manual, preset, standby, or unknown. CARTA status remains monitor-only.","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/stats":{"get":{"summary":"Aggregate stats, level and grade distribution","tags":["game"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/activity":{"get":{"summary":"Recent activity feed","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/info":{"get":{"summary":"Cached device identity and family profile capabilities","description":"No device I/O. Includes connected identity, CARTA read-only preview and active Puffco slot when available; profile capabilities are family-level, not hardware admission.", "tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/devices":{"get":{"summary":"Connected device, scan status and discovered BLE devices","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/openapi.json":{"get":{"summary":"OpenAPI 3.0 specification for this API","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/ws":{"get":{"summary":"WebSocket stream of snapshots. Text 'ping' -> 'pong'; JSON {\"cmd\":\"ping\"} replies with data \"pong\". JSON commands: ping, help, device.scan, device.scan_status, device.connect, device.disconnect, device.refresh, device.power_off, device.sleep, device.wake, device.brightness, device.stealth, device.ready_slot, device.name, device.quick_temp, session.start, session.stop, session.boost, session.add_temp, session.add_time, session.select, profile.save, profiles.reload, curve.save, curves.delete, curves.import, curves.run, curves.stop, curves.share, curves.duplicate, curves.preview, lantern.select, lantern.start, lantern.stop, led.get, led.palettes, led.shows, led.scenes, led.params.set, led.start, led.stop, led.scene.start, led.show.save, led.show.delete, led.show.run, led.show.stop, led.session_glow.set, led.schedule.set, settings.patch, session.delete, sessions.clear, result.dismiss, daily.reroll, daily.dismiss, daily.show. Send {\"cmd\":\"help\"} for the command list (55 commands). Invalid JSON, non-object frames, binary frames and unknown commands return {\"type\":\"reply\",\"id\":null|id,\"ok\":false,\"error\":\"...\"} without closing the connection.","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/scan":{"post":{"summary":"Start a 5 second BLE scan","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"get":{"summary":"Scan status and results","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/connect":{"post":{"summary":"Connect to a scanned device by peripheral id","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/device/connect-demo":{"post":{"summary":"Test harness only: connect the in-process simulator (404 unless DEWPOINT_ENABLE_SIMULATOR=1)","tags":["device"],"requestBody":{"required":false,"description":"Optional simulator family: peak (default) or proxy.","content":{"application/json":{"schema":{"type":"object"}}}},"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/disconnect":{"post":{"summary":"Disconnect","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/refresh":{"post":{"summary":"Reload profiles and diagnostics","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/power-off":{"post":{"summary":"Power the device off","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/sleep":{"post":{"summary":"Put the device to sleep","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/wake":{"post":{"summary":"Wake the device","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/device/quick-temp":{"post":{"summary":"Write the active slot temperature (temp_f)","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/device/brightness":{"post":{"summary":"Set LED brightness (value 38-255)","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/device/stealth":{"post":{"summary":"Toggle stealth mode (on)","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/device/ready-slot":{"post":{"summary":"Ready mode slot (slot 0-3 or null)","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/device/name":{"post":{"summary":"Rename the device (name, 1-29 chars)","tags":["device"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/session/start":{"post":{"summary":"Start the verified active profile (optional slot must match)","tags":["session"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/session/stop":{"post":{"summary":"Stop the active session","tags":["session"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/session/boost":{"post":{"summary":"Boost using the active profile boost settings","tags":["session"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/session/add-temp":{"post":{"summary":"Add one bounded temperature step (physical delta_f must be -10 or 10)","tags":["session"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/session/add-time":{"post":{"summary":"Add one bounded time step (physical delta_s must be -10 or 10)","tags":["session"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/session/select":{"post":{"summary":"Select a profile slot (slot)","tags":["session"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/profiles":{"get":{"summary":"List cached Peak or Proxy profile slots","description":"Read-only application snapshot, not verified device readback. Disconnected and CARTA states return an empty list.","tags":["profiles"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/profiles/reload":{"post":{"summary":"Reload profiles from the device","tags":["profiles"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/profiles/{slot}":{"parameters":[{"name":"slot","in":"path","required":true,"schema":{"type":"integer","minimum":0,"maximum":3}}],"get":{"summary":"Read one cached Puffco profile slot 0–3","description":"No device I/O; cached/default values may be incomplete and not verified readback.","tags":["profiles"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"put":{"summary":"Save a profile to a slot","tags":["profiles"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/curves":{"get":{"summary":"List built-in and custom curves","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"post":{"summary":"Create a custom curve","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/curves/import":{"post":{"summary":"Import a DAB1- share code","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/curves/validate":{"post":{"summary":"Validate and normalise a curve without saving","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/curves/sample":{"post":{"summary":"Sample points of a curve object or saved curve id","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/curves/stop":{"post":{"summary":"Abort the running curve","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/curves/{id}":{"get":{"summary":"Get a curve","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"put":{"summary":"Update a custom curve","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}},"delete":{"summary":"Delete a custom curve","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/curves/{id}/share":{"get":{"summary":"Get a share code","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/curves/{id}/shared":{"post":{"summary":"Count a share (achievements)","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/curves/{id}/duplicate":{"post":{"summary":"Duplicate any curve into a custom copy","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/curves/{id}/sample":{"get":{"summary":"Sample points of a saved curve (?points=60)","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/curves/{id}/run":{"post":{"summary":"Run a curve with the thermal governor","tags":["curves"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/lantern/select":{"post":{"summary":"Select lantern effect and colour","tags":["lantern"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/lantern/start":{"post":{"summary":"Start a lantern effect on the device (kind, color as #rrggbb or {r,g,b,anim?}, optional params object or top-level speed/intensity/brightness/palette/secondary)","tags":["lantern"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/lantern/stop":{"post":{"summary":"Stop the lantern","tags":["lantern"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/sessions":{"get":{"summary":"Session summaries and stats","tags":["sessions"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"delete":{"summary":"Clear all session history","tags":["sessions"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/sessions/export.csv":{"get":{"summary":"Export sessions as CSV","tags":["sessions"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/sessions/{id}":{"get":{"summary":"Full session with trace","tags":["sessions"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"delete":{"summary":"Delete a session","tags":["sessions"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/achievements":{"get":{"summary":"Achievements, level and stats","tags":["game"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/settings":{"get":{"summary":"Read settings","tags":["settings"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"patch":{"summary":"Patch settings","tags":["settings"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"description":"Any subset of settings fields: api_enabled, api_port (1024-65535), auto_record, emergency_cutoff, notify_unlocks, curve_driver_live, live_scoring, onboarding_done, pairing_experienced, pairing_tutorial_done, minimize_to_tray, window_opacity (0.35-1), hud_opacity (0.35-1), theme (appearance catalogue id, empty restores the default). Unknown keys are ignored.","content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/result/dismiss":{"post":{"summary":"Dismiss the result card and celebrations","tags":["session"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/export":{"get":{"summary":"Export the full local store","tags":["system"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/daily":{"get":{"summary":"Today's challenge with progress, streak, round, earned XP and available actions","tags":["game"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led":{"get":{"summary":"LED state: active effect, colour, params, palettes, scenes, shows, schedule and capabilities (snapshot.led)","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led/palettes":{"get":{"summary":"List built-in LED colour palettes","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led/scenes":{"get":{"summary":"List built-in LED scenes","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led/params":{"post":{"summary":"Merge LED parameters (speed, intensity, brightness, palette, secondary) onto the current params and persist","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"},"description":"Partial LedParams; null palette or secondary clears it"}}}}},"/api/led/scene/{id}/start":{"post":{"summary":"Start the LED scene with this id (404 when unknown)","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led/shows":{"get":{"summary":"List built-in and custom LED shows","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}},"post":{"summary":"Create or update a custom LED show (id is generated from the name when empty; builtin is forced to false)","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"},"description":"LedShow"}}}}},"/api/led/shows/stop":{"post":{"summary":"Stop the running LED show","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led/shows/{id}":{"delete":{"summary":"Delete a custom LED show","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led/shows/{id}/run":{"post":{"summary":"Run a saved LED show","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/led/session-glow":{"post":{"summary":"Enable or disable the automatic session LED glow (enabled)","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object"}}}}}},"/api/led/schedule":{"put":{"summary":"Set the LED schedule (LedSchedule object with enabled, start_hm, end_hm, kind, color, params; or null to disable)","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}},"requestBody":{"required":true,"content":{"application/json":{"schema":{"type":"object","nullable":true}}}}},"delete":{"summary":"Clear the LED schedule","tags":["led"],"responses":{"200":{"description":"OK"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/daily/reroll":{"post":{"summary":"Claim another distinct challenge already satisfied in today's recorded history","tags":["game"],"responses":{"200":{"description":"OK, updated daily state"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/daily/dismiss":{"post":{"summary":"Dismiss the completed daily challenge for today","tags":["game"],"responses":{"200":{"description":"OK, updated daily state"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}},"/api/daily/show":{"post":{"summary":"Restore the dismissed daily challenge","tags":["game"],"responses":{"200":{"description":"OK, updated daily state"},"default":{"description":"Error","content":{"application/json":{"schema":{"$ref":"#/components/schemas/Error"}}}}}}}},"components":{"schemas":{"Error":{"type":"object","properties":{"error":{"type":"string"}}}}}}"###;

async fn openapi() -> Json<serde_json::Value> {
    Json(serde_json::from_str(OPENAPI_JSON).unwrap_or_else(|_| json!({ "openapi": "3.0.3" })))
}

/// A shutdown result is explicit; Released means graceful HTTP serve completed
/// normally AND every admitted WebSocket callback (including pending upgrades)
/// dropped its lease after the admission gate closed. A timeout is never success.
///
/// This does not certify a port rebind across independent processes or cancellation
/// of engine operations already accepted before shutdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiStopOutcome {
    Released,
    TimedOut { listener_task_joined: bool, websocket_drained: bool },
    Failed { reason: String, websocket_drained: bool },
}

const API_STOP_GRACE: Duration = Duration::from_secs(2);
const API_STOP_ABORT_WAIT: Duration = Duration::from_millis(250);
const WS_CLOSE_WAIT: Duration = Duration::from_millis(100);

async fn finish_service(
    control: &WsShutdown,
    handle: &mut tokio::task::JoinHandle<std::io::Result<()>>,
    grace: Duration,
    abort_wait: Duration,
) -> ApiStopOutcome {
    control.begin_shutdown();
    // Observe the join result separately inside the future so a timeout while
    // awaiting pending upgrades cannot make us poll a completed JoinHandle twice.
    let mut joined = None;
    let graceful = tokio::time::timeout(grace, async {
        joined = Some((&mut *handle).await);
        control.wait_drained().await;
    }).await;
    if graceful.is_err() {
        if joined.is_none() {
            // Existing stop silently detached the listener task at 2s; now request
            // forced abort and bound the additional wait. Do not claim graceful
            // HTTP connection release from a forced abort of Axum's parent task.
            handle.abort();
            if let Ok(result) = tokio::time::timeout(abort_wait, &mut *handle).await {
                joined = Some(result);
            }
        }
        return ApiStopOutcome::TimedOut {
            listener_task_joined: joined.is_some(),
            websocket_drained: control.drained(),
        };
    }
    match joined.expect("completed graceful wait records join result") {
        Ok(Ok(())) if control.drained() => ApiStopOutcome::Released,
        Ok(Ok(())) => ApiStopOutcome::Failed { reason: "WebSocket drain incomplete".into(), websocket_drained: false },
        Ok(Err(e)) => ApiStopOutcome::Failed { reason: format!("API serve: {e}"), websocket_drained: control.drained() },
        Err(e) => ApiStopOutcome::Failed { reason: format!("API listener task: {e}"), websocket_drained: control.drained() },
    }
}

/// A running API server bound to 127.0.0.1.
pub struct ApiServer {
    pub addr: SocketAddr,
    writes_enabled: bool,
    control: Arc<WsShutdown>,
    handle: tokio::task::JoinHandle<std::io::Result<()>>,
}

/// Disable Nagle on every accepted loopback connection so small command and
/// reply frames are not held for delayed-ACK coalescing.
fn api_listener(
    listener: tokio::net::TcpListener,
) -> impl axum::serve::Listener<Addr = SocketAddr, Io = tokio::net::TcpStream> {
    use axum::serve::ListenerExt;
    listener.tap_io(|stream| {
        let _ = stream.set_nodelay(true);
    })
}

impl ApiServer {
    pub async fn start(engine: Engine, port: u16) -> Result<ApiServer, CoreError> {
        Self::start_with_writes(engine, port, false).await
    }

    /// Only the local service owner can select this policy at construction;
    /// restarting read-only revokes the old listener and upgraded sockets.
    pub async fn start_with_writes(engine: Engine, port: u16, writes_enabled: bool) -> Result<ApiServer, CoreError> {
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|e| CoreError::Other(format!("could not bind API port {port}: {e}")))?;
        let addr = listener.local_addr().map_err(|e| CoreError::Io(e.to_string()))?;
        let control = WsShutdown::new();
        let server_control = control.clone();
        let app = router_with_lifecycle(engine, WsLifecycle(Some(control.clone())), ApiWritePolicy(writes_enabled));
        let handle = tokio::spawn(async move {
            axum::serve(api_listener(listener), app)
                .with_graceful_shutdown(async move { server_control.cancelled().await; })
                .await
        });
        Ok(ApiServer { addr, writes_enabled, control, handle })
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }
    pub fn writes_enabled(&self) -> bool { self.writes_enabled }

    /// Compatibility wrapper retains the original unit return. New supervisors
    /// should consume stop_checked() and never publish release on timeout.
    pub async fn stop(self) {
        let outcome = self.stop_checked().await;
        if outcome != ApiStopOutcome::Released {
            tracing::warn!(?outcome, "API shutdown did not complete gracefully");
        }
    }

    #[must_use]
    pub async fn stop_checked(mut self) -> ApiStopOutcome {
        finish_service(&self.control, &mut self.handle, API_STOP_GRACE, API_STOP_ABORT_WAIT).await
    }
}

impl Drop for ApiServer {
    fn drop(&mut self) {
        // Preserve existing drop-starts-graceful semantics, including early task cancellation.
        // Only stop_checked awaits/proves the result.
        self.control.begin_shutdown();
    }
}

#[cfg(test)]
mod shutdown_tests {
    use super::*;
    use std::future::pending;

    #[test]
    fn carta_telemetry_response_preserves_unknown_fields_and_known_zero() {
        use dewpoint_core::snapshot::{CartaPreviewInfo, CartaSelection, CartaStatusView};
        let mut snapshot = Snapshot::default();
        snapshot.carta = Some(CartaPreviewInfo {
            name: "Synthetic monitor".into(), model_hint: None, connected: true, stale: false,
            sample: Some(CartaStatusView {
                current_temp_f: None, reported_setting_f: None, battery_percent: Some(0),
                charging: None, atomizer_present: true, remaining_s: 0,
                preset: None, selection: CartaSelection::Standby, age_ms: 0,
            }),
        });
        let value = telemetry_value(&snapshot);
        let sample = &value["carta"]["sample"];
        assert_eq!(sample["battery_percent"], 0);
        assert!(sample["reported_setting_f"].is_null());
        assert!(sample["charging"].is_null());
        assert!(sample["preset"].is_null());
        assert_eq!(sample["selection"], "standby");
        let roundtrip: CartaStatusView = serde_json::from_value(sample.clone()).unwrap();
        assert_eq!(&roundtrip, snapshot.carta.as_ref().unwrap().sample.as_ref().unwrap());
        let known = snapshot.carta.as_mut().unwrap().sample.as_mut().unwrap();
        known.reported_setting_f = Some(400.0);
        known.battery_percent = Some(100);
        known.charging = Some(false);
        known.preset = Some(3);
        known.selection = CartaSelection::Preset;
        let value = telemetry_value(&snapshot);
        let sample = &value["carta"]["sample"];
        assert_eq!(sample["reported_setting_f"], 400.0);
        assert_eq!(sample["battery_percent"], 100);
        assert_eq!(sample["charging"], false);
        assert_eq!(sample["preset"], 3);
        assert_eq!(sample["selection"], "preset");
    }

    #[tokio::test]
    async fn accepted_api_connections_disable_nagle() {
        use axum::serve::Listener as _;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mut listener = api_listener(listener);
        let client = tokio::spawn(async move { tokio::net::TcpStream::connect(addr).await.unwrap() });
        let (stream, _) = listener.accept().await;
        let _client = client.await.unwrap();
        assert!(stream.nodelay().unwrap());
    }

    #[tokio::test]
    async fn admission_is_closed_and_late_callback_is_counted() {
        let c = WsShutdown::new();
        let pending_upgrade = c.admit().unwrap();
        assert!(!c.drained());
        c.begin_shutdown();
        assert!(c.admit().is_none());
        assert!(run_ws_until_shutdown(Some(&c), pending::<()>()).await);
        let blocked = tokio::time::timeout(Duration::from_millis(1), c.wait_drained()).await;
        assert!(blocked.is_err());
        drop(pending_upgrade);
        c.wait_drained().await;
        assert!(c.drained());
    }

    #[tokio::test]
    async fn cancellation_preempts_blocked_io_and_prevents_starting_ready_work() {
        let c = WsShutdown::new();
        let worker = c.clone();
        let lease = c.admit().unwrap();
        let task = tokio::spawn(async move {
            let _lease = lease;
            assert!(run_ws_until_shutdown(Some(&worker), pending::<()>()).await);
        });
        c.begin_shutdown();
        task.await.unwrap();
        c.wait_drained().await;
        let work_started = std::sync::atomic::AtomicBool::new(false);
        assert!(run_ws_until_shutdown(Some(&c), async {
            work_started.store(true, std::sync::atomic::Ordering::SeqCst);
        }).await);
        assert!(!work_started.load(std::sync::atomic::Ordering::SeqCst));
        assert!(!run_ws_until_shutdown(None, async {}).await);
    }

    #[tokio::test]
    async fn pending_command_reply_waiter_is_cancelled_and_dropped() {
        let c = WsShutdown::new();
        let worker = c.clone();
        let lease = c.admit().unwrap();
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel::<()>();
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let socket = tokio::spawn(async move {
            let _lease = lease;
            assert!(run_ws_until_shutdown(Some(&worker), async move {
                let _ = entered_tx.send(());
                let _ = reply_rx.await;
            }).await);
        });
        entered_rx.await.unwrap(); // Reply future now entered and pending.
        c.begin_shutdown();
        socket.await.unwrap();
        assert!(reply_tx.send(()).is_err(), "reply receiver dropped on shutdown");
        c.wait_drained().await;
        assert!(c.drained());
    }

    #[tokio::test]
    async fn graceful_join_plus_drain_is_the_only_success() {
        let c = WsShutdown::new();
        let worker = c.clone();
        let lease = c.admit().unwrap();
        let socket = tokio::spawn(async move {
            let _lease = lease;
            worker.cancelled().await;
        });
        let server = c.clone();
        let mut handle = tokio::spawn(async move { server.cancelled().await; Ok(()) });
        assert_eq!(finish_service(&c, &mut handle, Duration::from_millis(200), Duration::from_millis(100)).await, ApiStopOutcome::Released);
        socket.await.unwrap();
    }

    #[tokio::test]
    async fn joined_listener_with_pending_upgrade_reports_timeout_not_release() {
        let c = WsShutdown::new();
        let lease = c.admit().unwrap();
        let mut handle = tokio::spawn(async { Ok(()) });
        assert_eq!(finish_service(&c, &mut handle, Duration::from_millis(30), Duration::from_millis(50)).await,
            ApiStopOutcome::TimedOut { listener_task_joined: true, websocket_drained: false });
        drop(lease);
        assert!(c.drained());
    }

    #[tokio::test]
    async fn stuck_listener_is_aborted_but_not_claimed_released() {
        let c = WsShutdown::new();
        let mut handle = tokio::spawn(pending::<std::io::Result<()>>());
        assert_eq!(finish_service(&c, &mut handle, Duration::from_millis(30), Duration::from_millis(200)).await,
            ApiStopOutcome::TimedOut { listener_task_joined: true, websocket_drained: true });
    }

    #[tokio::test]
    async fn completed_serve_failure_does_not_report_success() {
        let c = WsShutdown::new();
        let mut handle = tokio::spawn(async { Err(std::io::Error::other("synthetic failure")) });
        assert!(matches!(finish_service(&c, &mut handle, Duration::from_millis(200), Duration::from_millis(100)).await,
            ApiStopOutcome::Failed { websocket_drained: true, .. }));
    }
}
