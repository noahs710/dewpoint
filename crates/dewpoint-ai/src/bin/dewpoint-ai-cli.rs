//! Command-line harness for the local-AI subsystem: status/install/transcribe/ask/parse/
//! screenshot/listen-test. Used by scripts and for field diagnostics.

use dewpoint_ai::store::{self, InstallError, InstallPhase, InstallProgress};
use dewpoint_ai::vision::{self, AiContext, HudRect};
use dewpoint_ai::{audio, catalog, commands, screen, speech};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const HELP: &str = "\
Usage: dewpoint-ai-cli <command> [options]

  status [--json]                 Show install state and sizes
  install [--cancel-test]         Download and verify all local-AI components
  uninstall                       Remove downloaded models and runtimes
  enable | disable                Persist the AI voice toggle in config.json
  validate-catalog                Check pinned catalog metadata
  parse <text...>                 Deterministic command parse (no model)
  transcribe <wav>                Transcribe a 16 kHz mono WAV with whisper
  ask <text...> [--image <path>] [--screen] [--no-image] [--json] [--hud x,y,w,h]
                                  Screen-aware reply and actions from the local VLM
  screenshot <out.bmp> [--max-width N]
                                  Capture the primary screen with GDI
  listen-test [--wav <path>] [--seconds N] [--no-transcribe]
                                  Record one spoken utterance and transcribe it
  --version | --help
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => {
            print!("{HELP}");
            0
        }
        Some("--version" | "-V") => {
            println!("dewpoint-ai {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Some("validate-catalog") => cmd_validate(),
        Some("status") => cmd_status(&args[1..]),
        Some("install") => cmd_install(&args[1..]),
        Some("uninstall") => cmd_uninstall(),
        Some("enable") => cmd_enable(true),
        Some("disable") => cmd_enable(false),
        Some("parse") => cmd_parse(&args[1..]),
        Some("transcribe") => cmd_transcribe(&args[1..]),
        Some("ask") => cmd_ask(&args[1..]),
        Some("screenshot") => cmd_screenshot(&args[1..]),
        Some("listen-test") => cmd_listen(&args[1..]),
        Some(other) => {
            eprintln!("error: unknown command '{other}'\n\n{HELP}");
            1
        }
    };
    std::process::exit(code);
}

fn cmd_validate() -> i32 {
    match catalog::validate_catalog() {
        Ok(()) => {
            println!(
                "catalog ok: {} components, download {} bytes, disk {} bytes",
                catalog::COMPONENTS.len(),
                catalog::total_download_bytes(),
                catalog::total_disk_bytes()
            );
            0
        }
        Err(e) => {
            eprintln!("catalog invalid: {e}");
            1
        }
    }
}

fn cmd_status(args: &[String]) -> i32 {
    let status = store::status();
    if args.iter().any(|a| a == "--json") {
        let components: Vec<Value> = status
            .components
            .iter()
            .map(|c| json!({ "id": c.id, "label": c.label, "ok": c.ok, "detail": c.detail, "download_bytes": c.download_bytes }))
            .collect();
        let value = json!({
            "dir": status.dir,
            "state": status.state.as_str(),
            "enabled": status.enabled,
            "ok_count": status.ok_count,
            "component_count": catalog::COMPONENTS.len(),
            "download_bytes_total": status.download_bytes_total,
            "missing_bytes": status.missing_bytes,
            "installed_bytes": status.installed_bytes,
            "components": components,
        });
        println!("{value}");
        return 0;
    }
    println!("ai_dir: {}", status.dir.display());
    println!("state: {}", status.state.as_str());
    println!("enabled: {}", status.enabled);
    println!("ok: {}/{}", status.ok_count, catalog::COMPONENTS.len());
    println!("download_total_bytes: {}", status.download_bytes_total);
    println!("missing_bytes: {}", status.missing_bytes);
    println!("installed_bytes: {}", status.installed_bytes);
    for c in &status.components {
        println!("component: {} ok={} detail=\"{}\" download_bytes={}", c.id, c.ok, c.detail, c.download_bytes);
    }
    0
}

fn cmd_install(args: &[String]) -> i32 {
    let cancel_test = args.iter().any(|a| a == "--cancel-test");
    let dir = store::ai_dir();
    let seen = Arc::new(AtomicU64::new(0));
    let seen_cb = seen.clone();
    let started = Instant::now();
    let mut last_line = String::new();
    let mut progress = |p: &InstallProgress| {
        seen_cb.store(p.overall_done, Ordering::Relaxed);
        let line = format!(
            "install: [{} / {}] {} {} {}% ({:.1} / {:.1} MB)",
            p.component_index,
            p.component_count,
            if p.component_id.is_empty() { "done" } else { p.component_id },
            p.phase.as_str(),
            p.percent(),
            p.overall_done as f64 / 1_048_576.0,
            p.overall_total as f64 / 1_048_576.0,
        );
        if line != last_line {
            println!("{line}");
            last_line = line;
        }
    };
    let cancel = move || cancel_test && seen.load(Ordering::Relaxed) >= 1_048_576;
    match store::install_in(&dir, &mut progress, &cancel) {
        Ok(report) => {
            println!(
                "install: ok components={:?} skipped={:?} downloaded_bytes={} installed_bytes={} elapsed_ms={}",
                report.installed,
                report.skipped,
                report.downloaded_bytes,
                report.installed_bytes,
                started.elapsed().as_millis()
            );
            0
        }
        Err(InstallError::Cancelled) => {
            println!("install: cancelled");
            2
        }
        Err(InstallError::Failed(message)) => {
            eprintln!("install: failed: {message}");
            1
        }
    }
}

fn cmd_uninstall() -> i32 {
    match store::uninstall() {
        Ok(()) => {
            println!("uninstall: ok");
            0
        }
        Err(e) => {
            eprintln!("uninstall: failed: {e}");
            1
        }
    }
}

fn cmd_enable(enabled: bool) -> i32 {
    match store::set_enabled_in(&store::ai_dir(), enabled) {
        Ok(config) => {
            println!("enabled: {}", config.enabled);
            0
        }
        Err(e) => {
            eprintln!("config: failed: {e}");
            1
        }
    }
}

fn cmd_parse(args: &[String]) -> i32 {
    let text = args.join(" ");
    let parsed = commands::parse(&text);
    let value = json!({
        "actions": vision::actions_to_json(&parsed.actions),
        "sight_placement": parsed.sight_placement,
        "effective_without_ai": vision::actions_to_json(&vision::effective_actions(&text, &[])),
    });
    println!("{value}");
    0
}

fn cmd_transcribe(args: &[String]) -> i32 {
    let Some(wav) = args.iter().find(|a| !a.starts_with("--")) else {
        eprintln!("error: transcribe requires a WAV path");
        return 1;
    };
    let started = Instant::now();
    match speech::transcribe_wav(&PathBuf::from(wav)) {
        Ok(text) => {
            println!("{text}");
            eprintln!("transcribe: elapsed_ms={}", started.elapsed().as_millis());
            0
        }
        Err(e) => {
            eprintln!("transcribe: failed: {e}");
            1
        }
    }
}

fn parse_hud(value: &str) -> Option<HudRect> {
    let parts: Vec<i32> = value.split(',').filter_map(|p| p.trim().parse().ok()).collect();
    match parts.as_slice() {
        [x, y, width, height] => Some(HudRect { x: *x, y: *y, width: *width, height: *height }),
        _ => None,
    }
}

fn cmd_ask(args: &[String]) -> i32 {
    let mut text_parts: Vec<String> = Vec::new();
    let mut image: Option<PathBuf> = None;
    let mut use_screen = false;
    let mut no_image = false;
    let mut as_json = false;
    let mut hud: Option<HudRect> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--image" => {
                i += 1;
                let Some(path) = args.get(i) else {
                    eprintln!("error: --image requires a path");
                    return 1;
                };
                image = Some(PathBuf::from(path));
            }
            "--screen" => use_screen = true,
            "--no-image" => no_image = true,
            "--json" => as_json = true,
            "--hud" => {
                i += 1;
                hud = args.get(i).and_then(|v| parse_hud(v));
                if hud.is_none() {
                    eprintln!("error: --hud expects x,y,w,h");
                    return 1;
                }
            }
            other => text_parts.push(other.to_owned()),
        }
        i += 1;
    }
    let transcript = text_parts.join(" ");
    if transcript.trim().is_empty() {
        eprintln!("error: ask requires a transcript");
        return 1;
    }
    let dir = store::ai_dir();
    let mut ctx = AiContext { hud, ..AiContext::default() };
    if let Ok((w, h)) = screen::primary_screen_size() {
        ctx.screen_width = w;
        ctx.screen_height = h;
    }
    if let Some(active) = screen::active_window() {
        ctx.active_process = Some(active.process);
        ctx.active_window_title = Some(active.title);
    }
    let mut temp_capture: Option<PathBuf> = None;
    if use_screen && image.is_none() && !no_image {
        match screen::capture_context(&dir, 1024) {
            Ok((path, info)) => {
                ctx.screen_width = info.screen_width;
                ctx.screen_height = info.screen_height;
                if let Some(active) = info.active {
                    ctx.active_process = Some(active.process);
                    ctx.active_window_title = Some(active.title);
                }
                temp_capture = Some(path.clone());
                image = Some(path);
            }
            Err(e) => {
                eprintln!("ask: screen capture failed: {e}");
                return 1;
            }
        }
    }
    if no_image {
        image = None;
    }
    let deterministic = commands::parse(&transcript);
    if ctx.hint.is_none() && !deterministic.actions.is_empty() {
        ctx.hint = Some(
            deterministic
                .actions
                .iter()
                .map(|a| a.to_json().to_string())
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let started = Instant::now();
    let result = vision::interpret_in(&dir, &transcript, image.as_deref(), &ctx);
    let elapsed = started.elapsed().as_millis();
    if let Some(path) = temp_capture {
        let _ = std::fs::remove_file(path);
    }
    match result {
        Ok(answer) => {
            let effective = vision::effective_actions(&transcript, &answer.actions);
            if as_json {
                println!(
                    "{}",
                    json!({
                        "reply": answer.reply,
                        "actions": vision::actions_to_json(&answer.actions),
                        "effective_actions": vision::actions_to_json(&effective),
                        "elapsed_ms": elapsed,
                    })
                );
            } else {
                println!("reply: {}", answer.reply);
                println!("actions: {}", vision::actions_to_json(&answer.actions));
                println!("effective: {}", vision::actions_to_json(&effective));
            }
            eprintln!("ask: elapsed_ms={elapsed}");
            0
        }
        Err(e) => {
            eprintln!("ask: failed: {e}");
            1
        }
    }
}

fn cmd_screenshot(args: &[String]) -> i32 {
    let mut out: Option<PathBuf> = None;
    let mut max_width = 1024u32;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-width" => {
                i += 1;
                max_width = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(1024);
            }
            other => out = Some(PathBuf::from(other)),
        }
        i += 1;
    }
    let Some(out) = out else {
        eprintln!("error: screenshot requires an output path");
        return 1;
    };
    let started = Instant::now();
    match screen::capture_screen_bmp(&out, max_width) {
        Ok(info) => {
            let active = info
                .active
                .as_ref()
                .map(|a| format!("{} \"{}\"", a.process, a.title))
                .unwrap_or_else(|| "unknown".to_owned());
            println!(
                "screenshot: {} {}x{} screen={}x{} active={} elapsed_ms={}",
                out.display(),
                info.width,
                info.height,
                info.screen_width,
                info.screen_height,
                active,
                started.elapsed().as_millis()
            );
            0
        }
        Err(e) => {
            eprintln!("screenshot: failed: {e}");
            1
        }
    }
}

fn cmd_listen(args: &[String]) -> i32 {
    let mut wav: Option<PathBuf> = None;
    let mut seconds = 15u64;
    let mut transcribe = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--wav" => {
                i += 1;
                wav = args.get(i).map(PathBuf::from);
            }
            "--seconds" => {
                i += 1;
                seconds = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(15);
            }
            "--no-transcribe" => transcribe = false,
            _ => {}
        }
        i += 1;
    }
    let started = Instant::now();
    match audio::listen_utterance(&audio::VadConfig::default(), Duration::from_secs(seconds)) {
        Ok(utterance) => {
            let path = wav.unwrap_or_else(|| store::ai_dir().join("tmp").join("listen-test.wav"));
            if let Err(e) = speech::write_wav_i16(&path, &utterance.samples, utterance.sample_rate) {
                eprintln!("listen-test: writing {}: {e}", path.display());
                return 1;
            }
            println!(
                "listen-test: captured {} ms ({} samples) to {} in {} ms",
                utterance.duration_ms(),
                utterance.samples.len(),
                path.display(),
                started.elapsed().as_millis()
            );
            if transcribe {
                match speech::transcribe_wav(&path) {
                    Ok(text) => println!("transcript: {text}"),
                    Err(e) => {
                        eprintln!("listen-test: transcription failed: {e}");
                        return 1;
                    }
                }
            }
            0
        }
        Err(e) => {
            eprintln!("listen-test: {e}");
            1
        }
    }
}
