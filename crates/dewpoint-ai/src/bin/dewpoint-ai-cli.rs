//! Explicit local-AI configuration and file-based diagnostic CLI.
//! No automatic microphone, screen capture, or device command dispatch.

use dewpoint_ai::catalog::{self, SpeechModel, VisionModel, VisionBackend};
use dewpoint_ai::store::{self, Feature, InstallError, InstallProgress};
use dewpoint_ai::vision::{self, AiContext};
use dewpoint_ai::{commands, speech};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Instant;

const HELP: &str = "\
Usage: dewpoint-ai-cli <command> [options]

  status [--json]                Show selected model, feature preferences, readiness and sizes
  install speech|vision          Install only selected speech or vision components
  install-model <tier>           Install speech runtime + named tier; does not select it
  select-model <tier>            Select an already-installed speech model
      tiers: tiny-fast | base-balanced | small-accuracy
  install-vision-model <tier>    Install matched model/projector only; no selection
  select-vision-model <tier>     Select an already-installed vision model
      tiers: compact-experimental | detailed-experimental
  install-vision-runtime <backend> Install or verify one runtime only
  select-vision-runtime <backend> Select an installed runtime
      backends: cpu | vulkan (legacy alias: vulkan-radeon)
  enable speech|vision           Enable a ready feature for explicit local requests
  disable speech|vision          Disable a feature (speech off also disables vision)
  clear-legacy-preference        Clear the historical automatic-AI flag only
  uninstall --all                Remove all downloaded local AI models and runtimes
  validate-catalog               Check pinned metadata (no downloads)
  parse <text...>                Show proposed deterministic actions, never execute them
  transcribe <wav>               Return original local WAV transcript only
  ask <text...> [--image <PNG-or-BMP>] [--json]
                                 Explicit local vision reply, optional selected image
  --version | --help

Vision requires enabled, ready speech. Model install and selection never start capture or inference.
The CLI does not capture microphone or screen; supply an explicitly selected local file.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tail = args.get(1..).unwrap_or_default();
    let code = match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => {
            print!("{HELP}");
            0
        }
        Some("--version" | "-V") => {
            println!("dewpoint-ai {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Some("validate-catalog") if tail.is_empty() => cmd_validate(),
        Some("status") => cmd_status(tail),
        Some("install") => match parse_feature(tail) {
            Ok(feature) => cmd_install(InstallTarget::Feature(feature)),
            Err(err) => usage_error(err),
        },
        Some("install-model") => match parse_model(tail) {
            Ok(model) => cmd_install(InstallTarget::Model(model)),
            Err(err) => usage_error(err),
        },
        Some("select-model") => match parse_model(tail) {
            Ok(model) => cmd_select_model(model),
            Err(err) => usage_error(err),
        },
        Some("install-vision-model") => match parse_vision_model(tail) {
            Ok(model) => cmd_install(InstallTarget::VisionModel(model)),
            Err(err) => usage_error(err),
        },
        Some("select-vision-model") => match parse_vision_model(tail) {
            Ok(model) => match store::set_vision_model_in(&store::ai_dir(), model) {
                Ok(config) => { println!("vision_model: {} (selected for future explicit requests)", config.vision_model.id()); 0 },
                Err(err) => { eprintln!("model selection failed: {err}"); 1 },
            },
            Err(err) => usage_error(err),
        },
        Some("install-vision-runtime") => match parse_vision_backend(tail) {
            Ok(backend) => cmd_install(InstallTarget::VisionBackend(backend)),
            Err(err) => usage_error(err),
        },
        Some("select-vision-runtime") => match parse_vision_backend(tail) {
            Ok(backend) => match store::set_vision_backend_in(&store::ai_dir(), backend) {
                Ok(config) => { println!("vision_backend: {} (selected, device placement checked on request)", config.vision_backend.id()); 0 },
                Err(err) => { eprintln!("runtime selection failed: {err}"); 1 },
            },
            Err(err) => usage_error(err),
        },
        Some("uninstall") if tail == ["--all"] => cmd_uninstall(),
        Some("uninstall") => usage_error("uninstall requires explicit --all."),
        Some("enable" | "disable") => match parse_feature(tail) {
            Ok(feature) => cmd_enable(feature, args[0] == "enable"),
            Err(err) => usage_error(err),
        },
        Some("clear-legacy-preference") if tail.is_empty() => cmd_clear_legacy(),
        Some("parse") if !tail.is_empty() => cmd_parse(tail),
        Some("transcribe") => cmd_transcribe(tail),
        Some("ask") => match parse_ask(tail) {
            Ok(request) => cmd_ask(request),
            Err(err) => usage_error(err),
        },
        Some("screenshot" | "listen-test") => usage_error(
            "Live capture is not a CLI command. Select an image or WAV explicitly, or use the owner-controlled application capture.",
        ),
        Some(other) => usage_error(format!("Unknown command or unexpected arguments: {other}.")),
    };
    std::process::exit(code);
}

fn usage_error(message: impl AsRef<str>) -> i32 {
    eprintln!("error: {}\n\n{HELP}", message.as_ref());
    1
}

fn parse_feature(args: &[String]) -> Result<Feature, &'static str> {
    match args {
        [target] if target == "speech" => Ok(Feature::Speech),
        [target] if target == "vision" => Ok(Feature::Vision),
        _ => Err(
            "Specify exactly one feature: speech or vision. No legacy toggle or all-feature install was requested.",
        ),
    }
}
fn parse_model(args: &[String]) -> Result<SpeechModel, &'static str> {
    match args {
        [tier] => SpeechModel::from_id(tier)
            .ok_or("Unknown speech tier: choose tiny-fast, base-balanced, or small-accuracy."),
        _ => Err("Specify exactly one speech quality tier."),
    }
}

fn parse_vision_model(args: &[String]) -> Result<VisionModel, &'static str> {
    match args {
        [tier] => VisionModel::from_id(tier).ok_or("Unknown vision tier: choose compact-experimental or detailed-experimental."),
        _ => Err("Specify exactly one vision model tier."),
    }
}

fn parse_vision_backend(args: &[String]) -> Result<VisionBackend, &'static str> {
    match args {
        [backend] => VisionBackend::from_id(backend).ok_or("Choose cpu or vulkan."),
        _ => Err("Specify exactly one vision runtime backend."),
    }
}

fn cmd_validate() -> i32 {
    match catalog::validate_catalog() {
        Ok(()) => {
            println!(
                "catalog ok: {} default components, {} optional models; default download {} bytes, disk {} bytes",
                catalog::COMPONENTS.len(),
                catalog::OPTIONAL_SPEECH_MODELS.len() + catalog::OPTIONAL_VISION_MODELS.len() + catalog::OPTIONAL_VISION_RUNTIMES.len(),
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

fn mode(status: &store::Status) -> &'static str {
    if status.feature_enabled(Feature::Vision) {
        "speech-and-vision"
    } else if status.feature_enabled(Feature::Speech) {
        "speech-only"
    } else {
        "off"
    }
}

fn cmd_status(args: &[String]) -> i32 {
    if !args.is_empty() && args != ["--json"] {
        return usage_error("status accepts only --json.");
    }
    let status = store::status();
    if args == ["--json"] {
        let components: Vec<Value> = status.components.iter()
            .map(|c| json!({ "id": c.id, "label": c.label, "ok": c.ok, "detail": c.detail, "download_bytes": c.download_bytes }))
            .collect();
        let tiers: Vec<Value> = SpeechModel::ALL
            .into_iter()
            .map(|tier| {
                json!({
                    "id": tier.id(), "label": tier.label(),
                    "selected": tier == status.speech_model,
                    "ready": status.speech_model_ready(tier),
                    "missing_bytes": status.speech_model_missing_bytes(tier),
                })
            })
            .collect();
        let vision_tiers: Vec<Value> = VisionModel::ALL.into_iter().map(|tier| json!({
            "id": tier.id(), "label": tier.label(), "selected": tier == status.vision_model,
            "ready": status.vision_model_ready(tier), "missing_bytes": status.vision_model_missing_bytes(tier),
            "experimental": true,
        })).collect();
        let vision_backends: Vec<Value> = VisionBackend::ALL.into_iter().map(|backend| json!({
            "id": backend.id(), "label": backend.label(), "selected": backend == status.vision_backend,
            "files_present": status.vision_backend_ready(backend), "missing_bytes": status.vision_backend_missing_bytes(backend),
            "adapter_checked": false,
        })).collect();
        let feature = |f| {
            json!({
                "enabled": status.feature_enabled(f),
                "ready": status.feature_ready(f),
                "available": status.feature_available(f),
                "download_bytes": status.feature_download_bytes(f),
                "disk_bytes": status.feature_disk_bytes(f),
                "missing_bytes": status.feature_missing_bytes(f),
            })
        };
        let value = json!({
            "dir": status.dir,
            "state": status.state.as_str(),
            "mode": mode(&status),
            "legacy_preference": status.enabled,
            "speech": feature(Feature::Speech),
            "vision": feature(Feature::Vision),
            "speech_model": status.speech_model.id(),
            "speech_tiers": tiers,
            "vision_model": status.vision_model.id(),
            "vision_tiers": vision_tiers,
            "vision_backend": status.vision_backend.id(),
            "vision_backends": vision_backends,
            "ok_count": status.ok_count,
            "component_count": status.components.len(),
            "download_bytes_total": status.download_bytes_total,
            "missing_bytes": status.missing_bytes,
            "installed_bytes": status.installed_bytes,
            "components": components,
            "cli_capture_running": false,
        });
        println!("{value}");
        return 0;
    }
    println!("ai_dir: {}", status.dir.display());
    println!("state: {}", status.state.as_str());
    println!("mode (saved preference): {}", mode(&status));
    println!("legacy_preference: {}", status.enabled);
    println!("selected_speech_model: {}", status.speech_model.label());
    println!("selected_vision_model: {}", status.vision_model.label());
    println!("selected_vision_backend: {} (adapter not checked)", status.vision_backend.label());
    for feature in [Feature::Speech, Feature::Vision] {
        println!(
            "{}: enabled={} ready={} available={} download_bytes={} disk_bytes={} missing_bytes={}",
            feature.label(),
            status.feature_enabled(feature),
            status.feature_ready(feature),
            status.feature_available(feature),
            status.feature_download_bytes(feature),
            status.feature_disk_bytes(feature),
            status.feature_missing_bytes(feature)
        );
    }
    for tier in SpeechModel::ALL {
        println!(
            "speech tier: {} selected={} ready={} missing_bytes={}",
            tier.id(),
            status.speech_model == tier,
            status.speech_model_ready(tier),
            status.speech_model_missing_bytes(tier)
        );
    }
    for tier in VisionModel::ALL {
        println!("vision tier: {} selected={} ready={} missing_bytes={} experimental=true", tier.id(), status.vision_model == tier, status.vision_model_ready(tier), status.vision_model_missing_bytes(tier));
    }
    for backend in VisionBackend::ALL {
        println!("vision runtime: {} selected={} files_present={} missing_bytes={} adapter_checked=false", backend.id(), status.vision_backend == backend, status.vision_backend_ready(backend), status.vision_backend_missing_bytes(backend));
    }
    println!("cached_components: {}", status.ok_count);
    println!("installed_bytes_total: {}", status.installed_bytes);
    for c in &status.components {
        println!(
            "component: {} ok={} detail=\"{}\" download_bytes={}",
            c.id, c.ok, c.detail, c.download_bytes
        );
    }
    0
}

#[derive(Debug, PartialEq, Eq)]
enum InstallTarget {
    Feature(Feature),
    Model(SpeechModel),
    VisionModel(VisionModel),
    VisionBackend(VisionBackend),
}
fn cmd_install(target: InstallTarget) -> i32 {
    let dir = store::ai_dir();
    let started = Instant::now();
    let mut last_line = String::new();
    let mut progress = |p: &InstallProgress| {
        let line = format!(
            "install: [{} / {}] {} {} {}% ({:.1} / {:.1} MiB)",
            p.component_index,
            p.component_count,
            if p.component_id.is_empty() {
                "done"
            } else {
                p.component_id
            },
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
    let result = match target {
        InstallTarget::Feature(feature) => {
            store::install_feature_in(&dir, feature, &mut progress, &|| false)
        }
        InstallTarget::VisionBackend(backend) => store::install_vision_backend_in(&dir, backend, &mut progress, &|| false),
        InstallTarget::VisionModel(model) => store::install_vision_model_in(&dir, model, &mut progress, &|| false),
        InstallTarget::Model(model) => {
            store::install_speech_model_in(&dir, model, &mut progress, &|| false)
        }
    };
    match result {
        Ok(report) => {
            println!(
                "install: ok components={:?} skipped={:?} downloaded_bytes={} cached_bytes={} elapsed_ms={}",
                report.installed,
                report.skipped,
                report.downloaded_bytes,
                report.installed_bytes,
                started.elapsed().as_millis()
            );
            println!("No feature or model selection was changed.");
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
fn cmd_select_model(model: SpeechModel) -> i32 {
    match store::set_speech_model_in(&store::ai_dir(), model) {
        Ok(config) => {
            println!(
                "speech_model: {} (selected for future explicit requests)",
                config.speech_model.id()
            );
            0
        }
        Err(err) => {
            eprintln!("model selection failed: {err}");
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
fn cmd_enable(feature: Feature, enabled: bool) -> i32 {
    match store::set_feature_enabled_in(&store::ai_dir(), feature, enabled) {
        Ok(config) => {
            println!(
                "speech_enabled={} vision_enabled={}",
                config.speech_enabled, config.vision_enabled
            );
            println!("Saved preference only; capture and inference were not started.");
            0
        }
        Err(e) => {
            eprintln!("config: failed: {e}");
            1
        }
    }
}
fn cmd_clear_legacy() -> i32 {
    match store::set_enabled_in(&store::ai_dir(), false) {
        Ok(config) => {
            println!(
                "legacy_preference={} speech_enabled={} vision_enabled={}",
                config.enabled, config.speech_enabled, config.vision_enabled
            );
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
        "proposed_actions": vision::actions_to_json(&parsed.actions),
        "sight_placement": parsed.sight_placement,
        "actions_applied": false,
    });
    println!("{value}");
    0
}
fn cmd_transcribe(args: &[String]) -> i32 {
    let [wav] = args else {
        return usage_error("transcribe requires exactly one WAV path.");
    };
    if wav.starts_with("--") {
        return usage_error("transcribe requires a WAV path.");
    }
    let started = Instant::now();
    match speech::transcribe_wav(&PathBuf::from(wav)) {
        Ok(text) => {
            // Raw model transcription, never parsed or forwarded as a command.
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

#[derive(Debug, PartialEq, Eq)]
struct AskRequest {
    text: String,
    image: Option<PathBuf>,
    as_json: bool,
}
fn parse_ask(args: &[String]) -> Result<AskRequest, &'static str> {
    let mut text = Vec::new();
    let mut image = None;
    let mut no_image = false;
    let mut as_json = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--image" => {
                if image.is_some() {
                    return Err("Choose at most one image.");
                }
                let path = it
                    .next()
                    .filter(|path| !path.starts_with("--"))
                    .ok_or("--image requires a path.")?;
                image = Some(PathBuf::from(path));
            }
            "--no-image" => no_image = true,
            "--json" => as_json = true,
            "--screen" | "--hud" => {
                return Err(
                    "Live screen capture and automatic HUD context are not supported. Choose an image file explicitly.",
                );
            }
            flag if flag.starts_with("--") => return Err("Unknown ask option."),
            other => text.push(other),
        }
    }
    if no_image && image.is_some() {
        return Err("--image and --no-image cannot be combined.");
    }
    let text = text.join(" ");
    vision::validate_prompt(&text)?;
    Ok(AskRequest {
        text,
        image,
        as_json,
    })
}
fn cmd_ask(request: AskRequest) -> i32 {
    let dir = store::ai_dir();
    if !store::status_in(&dir).feature_available(Feature::Vision) {
        return usage_error(
            "Enable installed speech and vision before asking the local vision assistant.",
        );
    }
    let started = Instant::now();
    let result = match request.image.as_deref() {
        Some(image) => {
            vision::interpret_selected_image_cancellable_in(&dir, &request.text, image, &|| false)
        }
        None => {
            let ctx = AiContext {
                hint: Some(
                    "Text-only request. Image is blank; no live scene or device data is available."
                        .into(),
                ),
                ..Default::default()
            };
            vision::interpret_cancellable_in(&dir, &request.text, None, &ctx, &|| false)
        }
    };
    let elapsed = started.elapsed().as_millis();
    match result {
        Ok(answer) => {
            // No physical action is exposed as an executable recommendation;
            // HUD proposals are only text, and the CLI never dispatches them.
            let parsed = commands::parse(&request.text);
            let hud = if request.image.is_some() || parsed.sight_placement {
                Vec::new()
            } else {
                vision::effective_actions(&request.text, &answer.actions)
                    .into_iter()
                    .filter(|a| a.is_hud())
                    .collect()
            };
            if request.as_json {
                println!(
                    "{}",
                    json!({
                        "reply": answer.reply,
                        "proposed_hud_actions": vision::actions_to_json(&hud),
                        "actions_applied": false,
                        "elapsed_ms": elapsed,
                    })
                );
            } else {
                println!("reply (suggestion only): {}", answer.reply);
                println!("proposed HUD actions: {}", vision::actions_to_json(&hud));
                println!("No actions were applied.");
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

#[cfg(test)]
mod tests {
    use super::*;
    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn ask_rejects_prompts_the_runtime_would_truncate() {
        let within = "x".repeat(vision::MAX_PROMPT_CHARS);
        assert!(parse_ask(&[within.clone()]).is_ok());
        let beyond = format!("{within}y");
        assert!(parse_ask(&[beyond.clone()]).is_err());
        assert!(parse_ask(&[beyond, "--image".into(), "never-opened.png".into()]).is_err());
    }

    #[test]
    fn vision_backend_args_are_explicit() {
        assert_eq!(parse_vision_backend(&["vulkan-radeon".into()]), Ok(VisionBackend::Vulkan));
        assert_eq!(parse_vision_backend(&["vulkan".into()]), Ok(VisionBackend::Vulkan));
        assert_eq!(VisionBackend::Vulkan.id(), "vulkan-radeon");
        assert_eq!(parse_vision_backend(&["cpu".into()]), Ok(VisionBackend::Cpu));
        assert!(parse_vision_backend(&[]).is_err());
        assert!(parse_vision_backend(&["auto".into()]).is_err());
    }

    #[test]
    fn vision_tier_args_are_explicit() {
        assert_eq!(parse_vision_model(&["detailed-experimental".into()]), Ok(VisionModel::DetailedExperimental));
        assert!(parse_vision_model(&[]).is_err());
        assert!(parse_vision_model(&["tiny-fast".into()]).is_err());
        assert!(parse_vision_model(&["detailed-experimental".into(), "extra".into()]).is_err());
    }

    #[test]
    fn feature_and_tier_admission_is_explicit() {
        assert_eq!(parse_feature(&args(&["speech"])), Ok(Feature::Speech));
        assert_eq!(parse_feature(&args(&["vision"])), Ok(Feature::Vision));
        assert!(parse_feature(&[]).is_err());
        assert!(parse_feature(&args(&["all"])).is_err());
        assert_eq!(
            parse_model(&args(&["small-accuracy"])),
            Ok(SpeechModel::SmallAccuracy)
        );
        assert!(parse_model(&args(&["small"])).is_err());
        assert!(parse_model(&[]).is_err());
    }

    #[test]
    fn ask_requires_explicit_file_and_rejects_automatic_capture() {
        let request = parse_ask(&args(&[
            "describe",
            "this",
            "--image",
            "fixture.png",
            "--json",
        ]))
        .unwrap();
        assert_eq!(request.text, "describe this");
        assert_eq!(request.image, Some(PathBuf::from("fixture.png")));
        assert!(request.as_json);
        assert!(parse_ask(&args(&["hello", "--screen"])).is_err());
        assert!(parse_ask(&args(&["hello", "--hud", "1,2,3,4"])).is_err());
        assert!(parse_ask(&args(&["hello", "--image"])).is_err());
        assert!(parse_ask(&args(&["hello", "--image", "x.png", "--no-image"])).is_err());
        assert!(parse_ask(&args(&["hello", "--image", "x.png", "--image", "y.png"])).is_err());
        assert!(parse_ask(&args(&["--json"])).is_err());
    }
}
