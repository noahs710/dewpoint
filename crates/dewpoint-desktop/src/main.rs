#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod hud;
mod led_ui;
mod onboarding;
mod palette;
mod pages;
mod seed;
mod shot;
mod tray;
mod theme;
mod widgets;

use dewpoint_api::ApiServer;
use dewpoint_core::engine::{Engine, Op};
use dewpoint_core::store::Store;
use std::path::PathBuf;
use std::time::Duration;

/// Windows named mutex: only one Dewpoint instance may run at a time. A second launch focuses the
/// existing window instead. The mutex is held for the lifetime of the process.
fn single_instance() -> bool {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        extern "system" {
            fn FindWindowW(class: *const u16, title: *const u16) -> isize;
            fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
            fn SetForegroundWindow(hwnd: isize) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateMutexW(attrs: *mut std::ffi::c_void, initial: i32, name: *const u16) -> isize;
            fn GetLastError() -> u32;
        }
        let screenshots = std::env::var("DEWPOINT_SHOTS_DIR").is_ok_and(|s| !s.trim().is_empty())
            && std::env::var("DEWPOINT_NO_API").as_deref() == Ok("1");
        let mutex = if screenshots { "Local\\DewpointScreenshots\0" } else { "Local\\DewpointSingleInstance\0" };
        let name: Vec<u16> = mutex.encode_utf16().collect();
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        if handle == 0 {
            return true;
        }
        if unsafe { GetLastError() } == 183 {
            let title: Vec<u16> = "Dewpoint - Puffco Control Deck\0".encode_utf16().collect();
            let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
            if hwnd != 0 {
                unsafe {
                    ShowWindow(hwnd, 9);
                    ShowWindow(hwnd, 5);
                    SetForegroundWindow(hwnd);
                }
            }
            return false;
        }
        true
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

fn main() -> eframe::Result<()> {
    if !single_instance() {
        return Ok(());
    }
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,dewpoint_core=warn".into()))
        .with_target(false)
        .try_init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let api_only = args.iter().any(|a| a == "--api");
    let show_all_ble = args.iter().any(|a| a == "--all-ble");
    if args.iter().any(|a| a == "--hud") {
        std::env::set_var("DEWPOINT_START_HUD", "1");
    }
    if args.iter().any(|a| a == "--no-tray") {
        std::env::set_var("DEWPOINT_NO_TRAY", "1");
    }

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let _guard = rt.enter();

    let shots_dir = std::env::var("DEWPOINT_SHOTS_DIR").ok().filter(|s| !s.trim().is_empty());
    let store = if let Some(dir) = &shots_dir {
        let base = PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&base);
        let data = base.join("data");
        let _ = std::fs::create_dir_all(&data);
        let p = data.join("store.json");
        let _ = std::fs::remove_file(&p);
        let mut s = Store::load(&p);
        seed::seed_demo(&mut s);
        if std::env::var("DEWPOINT_SHOTS_MODE").as_deref() == Ok("daily") {
            seed::seed_daily_completed_demo(&mut s);
        }
        let _ = s.save();
        s
    } else {
        let mut s = Store::load_default();
        let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string();
        s.data.refresh_unlocks(&now);
        let _ = s.save();
        s
    };

    let engine = Engine::spawn(store);

    if api_only {
        // Headless mode: no window, only the API server (requires the --api launch argument).
        drop(_guard);
        let res = run_api_only(engine, rt);
        return res;
    }

    // Embedded REST + WebSocket API supervisor (respects the api_enabled / api_port settings live).
    let api_on = std::env::var("DEWPOINT_NO_API").map(|v| v != "1").unwrap_or(true);
    if api_on {
        let e = engine.clone();
        rt.spawn(async move { api_supervisor(e).await });
    }
    if show_all_ble {
        std::env::set_var("DEWPOINT_SHOW_ALL_BLE", "1");
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Dewpoint - Puffco Control Deck")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([1180.0, 760.0])
        .with_app_id("dewpoint")
        .with_decorations(false)
        .with_transparent(true);
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let engine_for_app = engine.clone();
    let res = eframe::run_native("Dewpoint", options, Box::new(move |cc| Ok(Box::new(app::DabApp::new(cc, engine_for_app)))));

    engine.post(Op::Disconnect);
    engine.post(Op::SetApiStatus { running: false, port: 0 });
    std::thread::sleep(Duration::from_millis(150));
    drop(_guard);
    rt.shutdown_timeout(Duration::from_millis(400));
    res
}

/// Headless API-only mode (launch argument `--api`): no window is created, the process serves the API until Ctrl+C.
fn run_api_only(engine: Engine, rt: tokio::runtime::Runtime) -> eframe::Result<()> {
    rt.block_on(async move {
        let port = std::env::var("DEWPOINT_API_PORT").ok().and_then(|p| p.parse::<u16>().ok()).unwrap_or_else(|| engine.snapshot().settings.api_port);
        match ApiServer::start(engine.clone(), port).await {
            Ok(server) => {
                engine.post(Op::SetApiStatus { running: true, port: server.port() });
                println!("Dewpoint headless API on http://127.0.0.1:{} (OpenAPI: /api/openapi.json)", server.port());
                let _ = tokio::signal::ctrl_c().await;
                server.stop().await;
            }
            Err(e) => {
                eprintln!("Dewpoint headless API failed to start: {e}");
                std::process::exit(1);
            }
        }
        engine.post(Op::SetApiStatus { running: false, port: 0 });
        engine.post(Op::Disconnect);
        tokio::time::sleep(Duration::from_millis(120)).await;
    });
    Ok(())
}

async fn api_supervisor(engine: Engine) {
    let mut rx = engine.subscribe();
    let mut server: Option<ApiServer> = None;
    let mut current: Option<(bool, u16)> = None;
    loop {
        let s = engine.snapshot();
        let want = (s.settings.api_enabled, s.settings.api_port);
        if current != Some(want) {
            if let Some(old) = server.take() {
                old.stop().await;
            }
            if want.0 {
                match ApiServer::start(engine.clone(), want.1).await {
                    Ok(srv) => {
                        let port = srv.port();
                        tracing::info!("API listening on http://127.0.0.1:{port}");
                        engine.post(Op::SetApiStatus { running: true, port });
                        server = Some(srv);
                    }
                    Err(e) => {
                        tracing::warn!("API server not started: {e}");
                        engine.post(Op::SetApiStatus { running: false, port: want.1 });
                    }
                }
            } else {
                engine.post(Op::SetApiStatus { running: false, port: want.1 });
            }
            current = Some(want);
        }
        if rx.changed().await.is_err() {
            break;
        }
    }
    if let Some(srv) = server.take() {
        srv.stop().await;
    }
}

fn load_icon() -> Option<eframe::egui::IconData> {
    let img = image::load_from_memory_with_format(include_bytes!("../../../assets/icon.png"), image::ImageFormat::Png).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(eframe::egui::IconData { rgba: img.into_raw(), width, height })
}
