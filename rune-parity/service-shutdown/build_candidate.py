from pathlib import Path
root=Path('rune-parity/service-shutdown')
source=Path('crates/dewpoint-api/src/server.rs').read_text(encoding='utf-8')
start=source
source=source.replace('use tokio::sync::oneshot;','use axum::Extension;')
source=source.replace('pub fn router(engine: Engine) -> Router {\n    let state = Arc::new(ApiState { engine });',
'''pub fn router(engine: Engine) -> Router {
    router_with_lifecycle(engine, WsLifecycle(None))
}

fn router_with_lifecycle(engine: Engine, lifecycle: WsLifecycle) -> Router {
    let state = Arc::new(ApiState { engine });''')
source=source.replace('        .layer(middleware::from_fn(origin_guard))\n        .with_state(state)','        .layer(middleware::from_fn(origin_guard))\n        .layer(Extension(lifecycle))\n        .with_state(state)')
a=source.index('async fn ws(ws: WebSocketUpgrade')
b=source.index('    let mut rx = engine.subscribe();',a)
source=source[:a]+'''async fn ws(ws: WebSocketUpgrade, State(st): State<Arc<ApiState>>, Extension(lifecycle): Extension<WsLifecycle>) -> Response {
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
    ws.max_message_size(256 * 1024).max_frame_size(64 * 1024).on_upgrade(move |socket| ws_loop(socket, engine, lease))
}

async fn ws_loop(mut socket: WebSocket, engine: Engine, lease: Option<WsLease>) {
    let cancelled = run_ws_until_shutdown(
        lease.as_ref().map(|l| &*l.service),
        ws_work(&mut socket, &engine),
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

async fn ws_work(socket: &mut WebSocket, engine: &Engine) {
'''+source[b:]
source=source.replace('ws_handle_text(&engine, t.as_str())','ws_handle_text(engine, t.as_str())')
insert=source.index('pub struct ApiState {')
source=source[:insert]+(root/'lifecycle.txt').read_text(encoding='utf-8-sig')+'\n'+source[insert:]
source=source[:source.index('/// A running API server bound to 127.0.0.1.')]+(root/'tail.txt').read_text(encoding='utf-8-sig')
assert source!=start and 'let (tx, rx) = oneshot::channel::<()>();' not in source and 'Extension(lifecycle)' in source
(root/'server.rs').write_text(source,encoding='utf-8',newline='\n')
import difflib
(root/'service-shutdown.patch').write_text(''.join(difflib.unified_diff(start.splitlines(keepends=True),source.splitlines(keepends=True),fromfile='a/crates/dewpoint-api/src/server.rs',tofile='b/crates/dewpoint-api/src/server.rs')),encoding='utf-8',newline='\n')
