use dewpoint_api::ApiServer;
use dewpoint_core::engine::{Engine, Op};
use dewpoint_core::store::Store;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,dewpoint_core=info".into()))
        .with_target(false)
        .init();

    let mut store = Store::load_default();
    let store_path = store.path().to_path_buf();
    let port = std::env::var("DEWPOINT_API_PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(store.data.settings.api_port);

    store.data.refresh_unlocks(&chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string());
    let _ = store.save();
    let engine = Engine::spawn(store);

    // This is a local process-launch choice, never a persisted preference or
    // network request. The ordinary CLI invocation is read-only.
    let writes = std::env::args_os().skip(1).any(|arg| arg == "--allow-writes");
    let server = match ApiServer::start_with_writes(engine.clone(), port, writes).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Dewpoint API failed to start: {e}");
            std::process::exit(1);
        }
    };
    engine.post(Op::SetApiStatus { running: true, port: server.port() });
    println!("Dewpoint API listening on http://127.0.0.1:{}  (store: {})", server.port(), store_path.display());
    println!("REST under /api/* | live stream at ws://127.0.0.1:{}/api/ws | press Ctrl+C to stop", server.port());
    println!("API writes: {}", if writes { "explicitly enabled for this process" } else { "disabled (read-only); restart locally with --allow-writes to opt in" });

    let _ = tokio::signal::ctrl_c().await;
    server.stop().await;
    engine.post(Op::SetApiStatus { running: false, port: 0 });
    engine.call(Op::Disconnect).await.ok();
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    println!("stopped");
}
