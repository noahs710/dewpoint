//! Screen-aware local VLM interpretation (SmolVLM-256M via llama.cpp) with schema-constrained
//! output and tolerant JSON extraction. Any failure falls back to a reply-only result.

use crate::commands;
use crate::catalog::{VisionBackend, VisionModel};
use crate::store;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const MAX_ACTIONS: usize = 3;
pub const MAX_REPLY_CHARS: usize = 160;
/// A shared limit for the exact user request admitted by the UI, CLI and runtime.
/// Never silently truncate a longer command or question before inference.
pub const MAX_PROMPT_CHARS: usize = 240;

pub fn validate_prompt(text: &str) -> Result<&str, &'static str> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > MAX_PROMPT_CHARS {
        Err("Local assistant prompt must contain 1-240 characters; shorten it before retrying.")
    } else {
        Ok(text)
    }
}
const VLM_TIMEOUT: Duration = Duration::from_secs(45);
const MAX_REPLY_TOKENS: u32 = 128;
const IMAGE_MAX_TOKENS: u32 = 64;
const DETAILED_IMAGE_MAX_TOKENS: u32 = 256;
const VULKAN_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
struct VulkanAdapter { id: String, name: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VulkanMemoryKind { NonUma, Uma, Unknown }

/// b13731 emits this optional device-index witness on stderr. It is not a
/// requirement: missing diagnostics use conservative unknown-memory limits.
/// UMA capacity includes shared heaps, never claim that it is dedicated VRAM.
fn vulkan_memory_kind(log: &str, id: &str, name: &str) -> Result<VulkanMemoryKind, String> {
    let index = id.strip_prefix("Vulkan").ok_or("Invalid Vulkan adapter ID.")?;
    let marker = format!("ggml_vulkan: {index} = ");
    let name_prefix = format!("{name} (");
    let mut kind = VulkanMemoryKind::Unknown;
    for line in log.lines() {
        let Some((_, details)) = line.split_once(&marker) else { continue };
        let (description, fields) = details.split_once(" | uma: ")
            .ok_or("Malformed Vulkan memory witness.")?;
        if !description.starts_with(&name_prefix) || !description.ends_with(')') {
            return Err("Vulkan discovery adapter identity disagrees with diagnostics.".into());
        }
        let current = match fields.split(" | ").next() {
            Some("0") => VulkanMemoryKind::NonUma,
            Some("1") => VulkanMemoryKind::Uma,
            _ => return Err("Malformed Vulkan memory witness.".into()),
        };
        if kind != VulkanMemoryKind::Unknown && kind != current {
            return Err("Conflicting Vulkan memory witnesses.".into());
        }
        kind = current;
    }
    Ok(kind)
}

/// The pinned runtime lists IDs and memory, not reliable vendor/class names.
/// Require precisely one adapter before deciding whether its budget is adequate.
fn select_vulkan_adapter(raw: &str, diagnostics: &str, model: VisionModel) -> Result<VulkanAdapter, String> {
    let mut candidates = Vec::new();
    for line in raw.lines().map(str::trim) {
        if !line.starts_with("Vulkan") { continue; }
        let malformed = "Malformed Vulkan discovery row; adapter identity or memory is unknown.";
        let (id, details) = line.split_once(": ").ok_or(malformed)?;
        let index = id.strip_prefix("Vulkan").and_then(|v| v.parse::<u32>().ok()).ok_or(malformed)?;
        if format!("Vulkan{index}") != id { return Err(malformed.into()); }
        let (name, memory) = details.rsplit_once(" (").ok_or(malformed)?;
        if name.trim().is_empty() || name.chars().any(char::is_control) { return Err(malformed.into()); }
        let (total, free) = memory.strip_suffix(" MiB free)").and_then(|m| m.split_once(" MiB, ")).ok_or(malformed)?;
        let (total, free) = (total.parse::<u64>().map_err(|_| malformed)?, free.parse::<u64>().map_err(|_| malformed)?);
        if total == 0 || free > total { return Err(malformed.into()); }
        candidates.push((VulkanAdapter { id: id.to_owned(), name: name.to_owned() }, total, free));
    }
    if candidates.len() != 1 { return Err("Vulkan requires exactly one discoverable Vulkan adapter. Select CPU explicitly if unavailable or ambiguous.".into()); }
    let (adapter, total, free) = candidates.pop().ok_or("Vulkan adapter unavailable.")?;
    // b13731 reports total as free if VK_EXT_memory_budget is absent. An
    // identical reported pair cannot establish a current available budget.
    if free == total {
        return Err("Vulkan did not establish an available-memory budget. Select CPU explicitly.".into());
    }
    let kind = vulkan_memory_kind(diagnostics, &adapter.id, &adapter.name)?;
    let minimum = match (model, kind) {
        (VisionModel::CompactExperimental, VulkanMemoryKind::NonUma) => 2048,
        (VisionModel::DetailedExperimental, VulkanMemoryKind::NonUma) => 4096,
        (VisionModel::CompactExperimental, _) => 4096,
        (VisionModel::DetailedExperimental, _) => 6144,
    };
    if free < minimum { return Err(format!("Vulkan adapter reports insufficient available memory ({free} MiB; requires {minimum} MiB headroom). Shared or unknown memory uses conservative limits. Close other GPU jobs or select CPU explicitly.")); }
    Ok(adapter)
}

fn verify_vulkan_offload(log: &str, adapter: &VulkanAdapter) -> Result<(), String> {
    let device = format!("llama_prepare_model_devices: using device {} ({})", adapter.id, adapter.name);
    let projector = format!("mtmd_backends: using {} backend", adapter.id);
    let mut model_ok = false;
    let mut conflicting = false;
    let mut device_ok = false;
    let mut projector_ok = false;
    for line in log.lines() {
        if line.contains("llama_prepare_model_devices: using device ") {
            if line.split_once(&device).is_some_and(|(_, suffix)| suffix.is_empty() || suffix.starts_with(' ')) { device_ok = true; }
            else { conflicting = true; }
        }
        if line.contains("mtmd_backends: using ") {
            if line.ends_with(&projector) { projector_ok = true; }
            else { conflicting = true; }
        }
        if let Some(counts) = line.split_once("load_tensors: offloaded ").and_then(|(_, s)| s.strip_suffix(" layers to GPU")) {
            if let Some((done, total)) = counts.split_once('/') {
                if let (Ok(done), Ok(total)) = (done.parse::<u32>(), total.parse::<u32>()) {
                    if done == total && total > 0 { model_ok = true; } else { conflicting = true; }
                } else { conflicting = true; }
            }
        }
    }
    if !conflicting && device_ok && projector_ok && model_ok { Ok(()) } else { Err("Vulkan model/projector GPU placement was not confirmed. No CPU fallback was used; check the runtime or select CPU explicitly.".into()) }
}

fn owned_runtime_command(cli: &Path) -> Result<Command, String> {
    let mut command = Command::new(cli);
    let root = cli.parent().ok_or("Local AI runtime directory unavailable.")?;
    command.current_dir(root).env_remove("GGML_BACKEND_PATH").env_remove("GGML_VK_VISIBLE_DEVICES");
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; command.creation_flags(0x0800_0000); }
    Ok(command)
}
const IMAGE_REPLY_CHARS: usize = 96;

/// Image analysis is observational only. An empty action array preserves the
/// wire shape without giving the model an action vocabulary to hallucinate.
pub const IMAGE_REPLY_SCHEMA: &str = r#"{"type":"object","properties":{"reply":{"type":"string","minLength":1,"maxLength":96},"actions":{"type":"array","maxItems":0,"items":{"type":"object"}}},"required":["reply","actions"],"additionalProperties":false}"#;

fn image_prompt(question: &str) -> String {
    format!("Answer only the question about this image in one short sentence. If unclear, say unsure. Do not guess device readings or execute actions. Question: {}", sanitize_inline(question, MAX_PROMPT_CHARS))
}

fn parse_image_output(raw: &str) -> Result<AiResult, String> {
    let malformed = || "Vision model returned incomplete or invalid output. Try a clearer image or another installed tier.".to_owned();
    let value: Value = serde_json::from_str(raw.trim()).map_err(|_| malformed())?;
    let object = value.as_object().ok_or_else(malformed)?;
    if object.len() != 2 || !object.get("actions").and_then(Value::as_array).is_some_and(Vec::is_empty) {
        return Err(malformed());
    }
    let reply = object.get("reply").and_then(Value::as_str).ok_or_else(malformed)?.trim();
    if reply.is_empty() || reply.chars().count() > IMAGE_REPLY_CHARS {
        return Err(malformed());
    }
    // Reject obvious degenerate repetitive output, not ordinary two-word answers.
    let words: Vec<_> = reply.split_whitespace().map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).collect();
    for width in 1..=4 {
        if words.windows(width * 3).any(|w| w[..width] == w[width..width*2] && w[..width] == w[width*2..]) {
            return Err("Vision model repeated itself; no reliable observation was returned.".to_owned());
        }
    }
    Ok(AiResult { reply: reply.to_owned(), actions: Vec::new() })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
}

impl HudAnchor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top_left",
            Self::TopRight => "top_right",
            Self::BottomLeft => "bottom_left",
            Self::BottomRight => "bottom_right",
            Self::Center => "center",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let key: String = raw
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c == '-' || c == ' ' { '_' } else { c })
            .collect();
        match key.as_str() {
            "top_left" | "topleft" | "upper_left" | "left_top" => Some(Self::TopLeft),
            "top_right" | "topright" | "upper_right" | "right_top" => Some(Self::TopRight),
            "bottom_left" | "bottomleft" | "lower_left" | "left_bottom" => Some(Self::BottomLeft),
            "bottom_right" | "bottomright" | "lower_right" | "right_bottom" => {
                Some(Self::BottomRight)
            }
            "center" | "centre" | "middle" => Some(Self::Center),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiAction {
    HudMove { dx: i32, dy: i32 },
    HudAnchor { anchor: HudAnchor },
    HudReset,
    StartDab { duration_s: Option<u32> },
    StopDab,
    Boost,
}

impl AiAction {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::HudMove { .. } => "hud_move",
            Self::HudAnchor { .. } => "hud_anchor",
            Self::HudReset => "hud_reset",
            Self::StartDab { .. } => "start_dab",
            Self::StopDab => "stop_dab",
            Self::Boost => "boost",
        }
    }

    pub fn is_hud(&self) -> bool {
        matches!(
            self,
            Self::HudMove { .. } | Self::HudAnchor { .. } | Self::HudReset
        )
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::HudMove { dx, dy } => json!({ "type": "hud_move", "dx": dx, "dy": dy }),
            Self::HudAnchor { anchor } => {
                json!({ "type": "hud_anchor", "anchor": anchor.as_str() })
            }
            Self::HudReset => json!({ "type": "hud_reset" }),
            Self::StartDab { duration_s } => {
                json!({ "type": "start_dab", "duration_s": duration_s })
            }
            Self::StopDab => json!({ "type": "stop_dab" }),
            Self::Boost => json!({ "type": "boost" }),
        }
    }
}

pub fn actions_to_json(actions: &[AiAction]) -> Value {
    Value::Array(actions.iter().map(AiAction::to_json).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiContext {
    pub screen_width: u32,
    pub screen_height: u32,
    pub hud: Option<HudRect>,
    pub active_window_title: Option<String>,
    pub active_process: Option<String>,
    pub hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiResult {
    pub reply: String,
    pub actions: Vec<AiAction>,
}

/// JSON schema handed to llama.cpp (-j) so constrained decoding always yields a parseable object.
pub const ACTION_SCHEMA: &str = r#"{
    "type":"object",
    "properties":{
        "reply":{"type":"string"},
        "actions":{"type":"array","maxItems":3,"items":{"oneOf":[
            {"type":"object","properties":{"type":{"enum":["hud_move"]},"dx":{"type":"integer","minimum":-2000,"maximum":2000},"dy":{"type":"integer","minimum":-2000,"maximum":2000}},"required":["type","dx","dy"]},
            {"type":"object","properties":{"type":{"enum":["hud_anchor"]},"anchor":{"enum":["top_left","top_right","bottom_left","bottom_right","center"]}},"required":["type","anchor"]},
            {"type":"object","properties":{"type":{"enum":["hud_reset"]}},"required":["type"]},
            {"type":"object","properties":{"type":{"enum":["start_dab"]},"duration_s":{"type":"integer","minimum":1,"maximum":3600}},"required":["type","duration_s"]},
            {"type":"object","properties":{"type":{"enum":["stop_dab"]}},"required":["type"]},
            {"type":"object","properties":{"type":{"enum":["boost"]}},"required":["type"]}
        ]}}
    },
    "required":["reply","actions"]
}"#;

pub fn build_prompt(transcript: &str, ctx: &AiContext) -> String {
    let screen = if ctx.screen_width > 0 && ctx.screen_height > 0 {
        format!("{}x{}", ctx.screen_width, ctx.screen_height)
    } else {
        "unknown".to_owned()
    };
    let hud = match ctx.hud {
        Some(r) => format!("x={} y={} w={} h={}", r.x, r.y, r.width, r.height),
        None => "unknown".to_owned(),
    };
    let window = match (
        ctx.active_process.as_deref(),
        ctx.active_window_title.as_deref(),
    ) {
        (Some(p), Some(t)) if !t.is_empty() => format!("{p} \"{}\"", sanitize_inline(t, 80)),
        (Some(p), _) => p.to_owned(),
        (None, Some(t)) if !t.is_empty() => format!("\"{}\"", sanitize_inline(t, 80)),
        _ => "unknown".to_owned(),
    };
    let mut prompt = String::new();
    prompt.push_str(
        "You are Dewpoint's friendly local assistant for Puffco and Carta device dashboards and the floating HUD.\n\
         Use a natural, concise, lightly playful chill tone. Do not encourage consumption or provide dosing or medical advice.\n\
         Use the supplied image only if present, and the user's request. Reply with one short sentence and at most two proposed actions. Never claim a proposal was executed. Device actions require manual confirmation; never invent device readings or screen details.\n\
         Actions: hud_move(dx,dy) pixels, negative dx moves left, negative dy moves up; hud_anchor(anchor) top_left, top_right, bottom_left, bottom_right, center; hud_reset; start_dab(duration_s) seconds; stop_dab; boost. Use actions [] for questions.\n\
         Examples:\n\
         Command: \"move the hud away from the map\"\n\
         {\"reply\":\"I can tuck the HUD into the top right.\",\"actions\":[{\"type\":\"hud_anchor\",\"anchor\":\"top_right\"}]}\n\
         Command: \"start a dab for two minutes\"\n\
         {\"reply\":\"That needs your manual confirmation in Dewpoint.\",\"actions\":[{\"type\":\"start_dab\",\"duration_s\":120}]}\n\
         Command: \"what is the temperature\"\n\
         {\"reply\":\"The dashboard shows the current temperature.\",\"actions\":[]}\n",
    );
    prompt.push_str(&format!(
        "Screen: {screen}. HUD: {hud}. Active window: {window}.\n"
    ));
    if let Some(hint) = ctx.hint.as_deref().filter(|h| !h.trim().is_empty()) {
        prompt.push_str(&format!(
            "Recognized command: {}.\n",
            sanitize_inline(hint, 100)
        ));
    }
    prompt.push_str(&format!(
        "Command: \"{}\"",
        sanitize_inline(transcript, MAX_PROMPT_CHARS)
    ));
    prompt
}

fn sanitize_inline(text: &str, max_chars: usize) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace(['"', '\\'], "'")
        .chars()
        .take(max_chars)
        .collect()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('~');
    out
}

pub fn clean_reply(raw: &str) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ' '))
        .to_owned();
    truncate_chars(&trimmed, MAX_REPLY_CHARS)
}

fn int_value(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
        Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f.round() as i64),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn parse_action(value: &Value) -> Option<AiAction> {
    let object = value.as_object()?;
    let kind = object
        .get("type")
        .and_then(Value::as_str)?
        .trim()
        .to_ascii_lowercase();
    match kind.as_str() {
        "hud_move" | "hud_nudge" | "move_hud" | "nudge_hud" => {
            let dx = int_value(object.get("dx").or_else(|| object.get("x")))
                .unwrap_or(0)
                .clamp(-2000, 2000) as i32;
            let dy = int_value(object.get("dy").or_else(|| object.get("y")))
                .unwrap_or(0)
                .clamp(-2000, 2000) as i32;
            ((dx != 0) || (dy != 0)).then_some(AiAction::HudMove { dx, dy })
        }
        "hud_anchor" | "anchor_hud" | "hud_position" => {
            let anchor = object
                .get("anchor")
                .and_then(Value::as_str)
                .and_then(HudAnchor::parse)?;
            Some(AiAction::HudAnchor { anchor })
        }
        "hud_reset" | "reset_hud" => Some(AiAction::HudReset),
        "start_dab" | "start_session" | "dab" => {
            let raw = object
                .get("duration_s")
                .or_else(|| object.get("duration"))
                .or_else(|| object.get("seconds"));
            let duration_s = int_value(raw)
                .filter(|v| *v > 0)
                .map(|v| v.clamp(5, 3600) as u32);
            Some(AiAction::StartDab { duration_s })
        }
        "stop_dab" | "stop_session" | "stop" => Some(AiAction::StopDab),
        "boost" => Some(AiAction::Boost),
        _ => None,
    }
}

/// Tolerant extraction: accepts bare JSON, fenced JSON, or prose followed by a JSON object;
/// unknown actions are dropped and malformed output degrades to a reply-only result.
pub fn parse_model_output(raw: &str) -> AiResult {
    let trimmed = raw.trim();
    let unfenced = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```JSON"))
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed);
    let unfenced = unfenced.strip_suffix("```").unwrap_or(unfenced).trim();
    let mut parsed: Option<Value> = serde_json::from_str::<Value>(unfenced).ok();
    if parsed.is_none() {
        let start = unfenced.find('{');
        let end = unfenced.rfind('}');
        if let (Some(start), Some(end)) = (start, end)
            && end > start
        {
            parsed = serde_json::from_str::<Value>(&unfenced[start..=end]).ok();
        }
    }
    let Some(Value::Object(object)) = parsed else {
        let reply = clean_reply(unfenced);
        return AiResult {
            reply: if reply.is_empty() {
                "No reply from the local model.".to_owned()
            } else {
                reply
            },
            actions: Vec::new(),
        };
    };
    let raw_reply = object
        .get("reply")
        .and_then(Value::as_str)
        .map(clean_reply)
        .unwrap_or_default();
    let mut actions = Vec::new();
    if let Some(items) = object.get("actions").and_then(Value::as_array) {
        for item in items {
            if actions.len() >= MAX_ACTIONS {
                break;
            }
            if let Some(action) = parse_action(item)
                && !actions.contains(&action)
            {
                actions.push(action);
            }
        }
    }
    let reply = if raw_reply.is_empty() {
        if actions.is_empty() {
            "No reply from the local model.".to_owned()
        } else {
            "The local model returned suggestions only; no actions were applied.".to_owned()
        }
    } else {
        raw_reply
    };
    AiResult { reply, actions }
}

/// Host-side merge policy. Deterministic commands always win because small vision models pick
/// actions unreliably. A screenshot-aware HUD placement replaces the deterministic default only
/// when the transcript asked for a relative spot ("away from the map"). Otherwise AI actions are
/// accepted only for intents present in the transcript.
pub fn effective_actions(transcript: &str, ai_actions: &[AiAction]) -> Vec<AiAction> {
    let parsed = commands::parse(transcript);
    if parsed.sight_placement {
        let ai_hud: Vec<AiAction> = ai_actions.iter().filter(|a| a.is_hud()).cloned().collect();
        if !ai_hud.is_empty() {
            let mut out = ai_hud;
            out.extend(parsed.actions.into_iter().filter(|a| !a.is_hud()));
            out.truncate(MAX_ACTIONS);
            return out;
        }
        return parsed.actions;
    }
    if !parsed.actions.is_empty() {
        return parsed.actions;
    }
    let lower = transcript.to_lowercase();
    let hud_intent = commands::has_hud_intent(transcript);
    let dab_intent = commands::has_dab_intent(transcript);
    let mut out: Vec<AiAction> = ai_actions
        .iter()
        .filter(|action| match action {
            a if a.is_hud() => hud_intent,
            AiAction::StartDab { .. } => dab_intent && lower.contains("start"),
            AiAction::StopDab => dab_intent && (lower.contains("stop") || lower.contains("end")),
            AiAction::Boost => lower.contains("boost"),
            _ => false,
        })
        .cloned()
        .collect();
    out.truncate(MAX_ACTIONS);
    out
}

fn thread_count() -> u32 {
    std::thread::available_parallelism()
        .map(|n| n.get().min(8) as u32)
        .unwrap_or(4)
        .max(2)
}

pub fn interpret(
    transcript: &str,
    screenshot: Option<&Path>,
    ctx: &AiContext,
) -> Result<AiResult, String> {
    interpret_in(&store::ai_dir(), transcript, screenshot, ctx)
}

pub fn interpret_in(
    dir: &Path,
    transcript: &str,
    screenshot: Option<&Path>,
    ctx: &AiContext,
) -> Result<AiResult, String> {
    interpret_cancellable_in(dir, transcript, screenshot, ctx, &|| false)
}

pub fn interpret_cancellable_in(
    dir: &Path,
    transcript: &str,
    screenshot: Option<&Path>,
    ctx: &AiContext,
    cancel: &dyn Fn() -> bool,
) -> Result<AiResult, String> {
    interpret_with_budget(dir, transcript, screenshot, ctx, IMAGE_MAX_TOKENS, screenshot.is_some(), cancel)
}

/// Owner-selected image only; never captures the screen. Prepare a bounded owned
/// temporary copy, preserving small images and downsampling large 24-bit BMPs.
pub fn interpret_selected_image_cancellable_in(dir: &Path, transcript: &str, selected: &Path, cancel: &dyn Fn() -> bool) -> Result<AiResult, String> {
    if cancel() { return Err("Local AI request cancelled.".into()); }
    let transcript = validate_prompt(transcript)?;
    let image = crate::image_input::OwnedImage::new(dir, selected)?;
    let ctx = AiContext { screen_width: image.width, screen_height: image.height, hint: Some("Owner-selected image only; not a live screen and no device or sensor data is available.".into()), ..Default::default() };
    interpret_with_budget(dir, transcript, Some(&image.path), &ctx, DETAILED_IMAGE_MAX_TOKENS, true, cancel)
}

fn interpret_with_budget(dir: &Path, transcript: &str, screenshot: Option<&Path>, ctx: &AiContext, image_tokens: u32, image_only: bool, cancel: &dyn Fn() -> bool) -> Result<AiResult, String> {
    if cancel() {
        return Err("Local AI request cancelled.".into());
    }
    let transcript = validate_prompt(transcript)?;
    let status = store::status_in(dir);
    if !status.feature_available(store::Feature::Vision) {
        return Err("Enable installed speech and the complete selected vision tier first.".to_owned());
    }
    let tier = status.vision_model;
    let backend = status.vision_backend;
    let dir = std::path::absolute(dir).map_err(|_| "Local AI directory unavailable.")?;
    let cli = crate::catalog::vision_cli_for(&dir, backend);
    let model = dir.join(crate::catalog::component(tier.model_id()).ok_or("Selected vision model missing from catalog.")?.dest);
    let mmproj = dir.join(crate::catalog::component(tier.projector_id()).ok_or("Selected vision projector missing from catalog.")?.dest);
    for path in [&cli, &model, &mmproj] {
        if !path.is_file() {
            return Err(format!("local AI is not installed ({})", path.display()));
        }
    }
    let adapter = if backend == VisionBackend::Vulkan {
        store::verify_vulkan_runtime(&dir, cancel)?;
        let mut discovery = owned_runtime_command(&cli)?;
        discovery.args(["--log-verbosity", "4", "--list-devices"]);
        let (raw, diagnostics) = crate::process::run_with_diagnostics(&mut discovery, VULKAN_DISCOVERY_TIMEOUT, cancel)?;
        Some(select_vulkan_adapter(&raw, &diagnostics, tier)?)
    } else { None };
    let blank_path: Option<BlankImage> = match screenshot {
        Some(path) if path.is_file() => None,
        Some(path) => return Err(format!("screenshot not found: {}", path.display())),
        None => Some(BlankImage::new(&dir)?),
    };
    let image: &Path = match screenshot {
        Some(path) => path,
        None => {
            &blank_path
                .as_ref()
                .ok_or_else(|| "Blank placeholder unavailable.".to_owned())?
                .path
        }
    };
    let prompt = if image_only { image_prompt(transcript) } else { build_prompt(transcript, ctx) };
    let image = std::path::absolute(image).map_err(|_| "Selected image path unavailable.")?;
    let mut command = owned_runtime_command(&cli)?;
    command
        .arg("-m")
        .arg(&model)
        .arg("--mmproj")
        .arg(&mmproj)
        .arg("--image")
        .arg(image)
        .arg("-p")
        .arg(&prompt)
        .arg("-n")
        .arg(MAX_REPLY_TOKENS.to_string())
        .arg("-t")
        .arg(thread_count().to_string())
        .arg("--temp")
        .arg("0")
        .arg("-s")
        .arg("1")
        .arg("--no-warmup")
        .arg("--image-max-tokens")
        .arg(image_tokens.to_string())
        .arg("-j")
        .arg(if image_only { IMAGE_REPLY_SCHEMA } else { ACTION_SCHEMA });
    let text = if let Some(adapter) = adapter {
        command.arg("--device").arg(&adapter.id).arg("-ngl").arg("99")
            .arg("--mmproj-device").arg(&adapter.id).arg("--log-verbosity").arg("4");
        let (text, diagnostics) = crate::process::run_with_diagnostics(&mut command, VLM_TIMEOUT, cancel)?;
        verify_vulkan_offload(&diagnostics, &adapter)?;
        text
    } else {
        crate::process::run(&mut command, VLM_TIMEOUT, cancel)?
    };
    if image_only { parse_image_output(&text) } else { Ok(parse_model_output(&text)) }
}

struct BlankImage {
    path: PathBuf,
    directory: PathBuf,
}
impl BlankImage {
    fn new(dir: &Path) -> Result<Self, String> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NONCE: AtomicU64 = AtomicU64::new(0);
        let root = dir.join("tmp");
        std::fs::create_dir_all(&root).map_err(|e| format!("creating local AI scratch: {e}"))?;
        for _ in 0..64 {
            let directory = root.join(format!(
                "blank-{}-{}",
                std::process::id(),
                NONCE.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&directory) {
                Ok(()) => {
                    let scratch = Self {
                        path: directory.join("blank.bmp"),
                        directory,
                    };
                    crate::screen::write_blank_bmp(&scratch.path, 64, 64)
                        .map_err(|e| format!("writing placeholder image: {e}"))?;
                    return Ok(scratch);
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(format!("creating local AI scratch: {err}")),
            }
        }
        Err("Could not allocate unique local AI scratch.".into())
    }
}
impl Drop for BlankImage {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir(&self.directory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_images_are_unique_and_removed_on_drop() {
        let root = std::env::temp_dir().join(format!(
            "dewpoint-blank-fixture-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let one = BlankImage::new(&root).unwrap();
        let two = BlankImage::new(&root).unwrap();
        let first = one.path.clone();
        let second = two.path.clone();
        assert_ne!(first, second);
        assert!(first.is_file() && second.is_file());
        drop(one);
        assert!(!first.exists() && second.is_file());
        drop(two);
        assert!(!second.exists());
        std::fs::remove_dir(root.join("tmp")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    fn discovery_fixture(name: &str, free: u32) -> String {
        format!("Available devices:\r\n  Vulkan0: {name} (16304 MiB, {free} MiB free)\r\n")
    }
    fn memory_fixture(name: &str, uma: u8) -> String {
        format!("D ggml_vulkan: 0 = {name} (driver) | uma: {uma} | rebar: 1 | fp16: 1")
    }
    #[test]
    fn vulkan_selection_uses_witness_not_vendor_name() {
        for name in ["AMD Radeon RX 9060 XT", "NVIDIA GeForce RTX 4070", "Intel Arc A770"] {
            let raw = discovery_fixture(name, 4500);
            let witness = memory_fixture(name, 0);
            let adapter = select_vulkan_adapter(&raw, &witness, VisionModel::DetailedExperimental).unwrap();
            assert_eq!(adapter.id, "Vulkan0");
            assert_eq!(adapter.name, name);
            assert!(select_vulkan_adapter(&discovery_fixture(name, 1200), &witness, VisionModel::CompactExperimental).is_err());
            let log = format!("I llama_prepare_model_devices: using device Vulkan0 ({name}) (unknown id) - 4495 MiB free\nI load_tensors: offloaded 25/25 layers to GPU\nI mtmd_backends: using Vulkan0 backend");
            assert!(verify_vulkan_offload(&log, &adapter).is_ok());
            for bad in [log.replace("25/25", "0/25"), log.replace("25/25", "24/25"), log.replace("using Vulkan0 backend", "using CPU backend"), log.replace(name, "Other GPU"), format!("{log}\nI mtmd_backends: using CPU backend"), format!("{log}\nI load_tensors: offloaded 24/25 layers to GPU")] {
                assert!(verify_vulkan_offload(&bad, &adapter).is_err());
            }
        }
    }

    #[test]
    fn vulkan_shared_or_unknown_memory_uses_conservative_limits() {
        let name = "Intel(R) Graphics";
        let witness = memory_fixture(name, 1);
        assert!(select_vulkan_adapter(&discovery_fixture(name, 7000), &witness, VisionModel::DetailedExperimental).is_ok());
        assert!(select_vulkan_adapter(&discovery_fixture(name, 5000), &witness, VisionModel::DetailedExperimental).is_err());
        assert!(select_vulkan_adapter(&discovery_fixture(name, 5000), &witness, VisionModel::CompactExperimental).is_ok());
        assert!(select_vulkan_adapter(&discovery_fixture(name, 7000), "", VisionModel::DetailedExperimental).is_ok());
        assert!(select_vulkan_adapter(&discovery_fixture(name, 5000), "", VisionModel::DetailedExperimental).is_err());
        assert!(select_vulkan_adapter(&discovery_fixture(name, 7000), &memory_fixture("Other GPU", 0), VisionModel::DetailedExperimental).is_err());
        assert!(select_vulkan_adapter(&discovery_fixture(name, 7000), &format!("{witness}\n{}", memory_fixture(name, 0)), VisionModel::DetailedExperimental).is_err());
    }

    #[test]
    fn vulkan_rejects_ambiguous_malformed_or_unestablished_budget() {
        let raw = discovery_fixture("AMD Radeon RX 9060 XT", 15419);
        for invalid in [
            format!("{raw} Vulkan1: Intel Graphics (8192 MiB, 1024 MiB free)"),
            format!("{raw} Vulkan1: malformed"),
            format!("{raw}{raw}"),
            String::new(),
            discovery_fixture("AMD Radeon", 16304),
            discovery_fixture("AMD Radeon", 20000),
        ] {
            assert!(select_vulkan_adapter(&invalid, "", VisionModel::CompactExperimental).is_err());
        }
    }

    #[test]
    fn selected_image_outputs_fail_closed() {
        assert!(serde_json::from_str::<Value>(IMAGE_REPLY_SCHEMA).is_ok());
        assert_eq!(parse_image_output(r#"{"reply":"Red square and blue circle.","actions":[]}"#).unwrap().reply, "Red square and blue circle.");
        for invalid in [
            r#"{"reply":"The gradient is not uniform."#,
            r#"{"reply":"repeat repeat repeat","actions":[]}"#,
            r#"{"reply":"red","actions":[{"type":"start_dab"}]}"#,
            r#"{"reply":"red","actions":[],"extra":true}"#,
            r#"{"reply":"","actions":[]}"#,
            r#"{"reply":"red","actions":[]} trailing"#,
            "Plain text without a completion receipt",
        ] { assert!(parse_image_output(invalid).is_err(), "{invalid}"); }
        assert!(parse_image_output(&format!(r#"{{"reply":"{}","actions":[]}}"#, "a".repeat(97))).is_err());
        assert!(!image_prompt("What colors appear?").contains("start_dab"));
    }

    #[test]
    fn schema_is_valid_json_and_lists_every_action() {
        let schema: Value = serde_json::from_str(ACTION_SCHEMA).unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["reply", "actions"]));
        assert_eq!(schema["properties"]["reply"]["type"], "string");
        assert_eq!(schema["properties"]["actions"]["type"], "array");
        assert_eq!(schema["properties"]["actions"]["maxItems"], MAX_ACTIONS);
        let variants = schema["properties"]["actions"]["items"]["oneOf"]
            .as_array()
            .unwrap();
        let types: Vec<&str> = variants
            .iter()
            .map(|v| v["properties"]["type"]["enum"][0].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            vec![
                "hud_move",
                "hud_anchor",
                "hud_reset",
                "start_dab",
                "stop_dab",
                "boost"
            ]
        );
        assert_eq!(variants[0]["required"], json!(["type", "dx", "dy"]));
        assert_eq!(variants[1]["required"], json!(["type", "anchor"]));
        assert_eq!(variants[3]["required"], json!(["type", "duration_s"]));
    }

    #[test]
    fn parses_clean_fenced_and_prose_wrapped_json() {
        let clean = r#"{"reply":"Moving the HUD two pixels left.","actions":[{"type":"hud_move","dx":-2,"dy":0}]}"#;
        let result = parse_model_output(clean);
        assert_eq!(result.reply, "Moving the HUD two pixels left.");
        assert_eq!(result.actions, vec![AiAction::HudMove { dx: -2, dy: 0 }]);

        let fenced = format!("```json\n{clean}\n```");
        assert_eq!(parse_model_output(&fenced), result);

        let prose = format!("Sure, here it is:\n{clean}\nHope that helps.");
        assert_eq!(parse_model_output(&prose), result);
    }

    #[test]
    fn drops_unknown_actions_and_clamps_ranges() {
        let raw = r#"{"reply":"ok","actions":[
            {"type":"launch_missiles"},
            {"type":"hud_move","dx":99999,"dy":"-4"},
            {"type":"hud_anchor","anchor":"bottom-left"},
            {"type":"hud_anchor","anchor":"diagonal"},
            {"type":"start_dab","duration_s":99999},
            {"type":"stop_dab"},
            {"type":"boost"},
            {"type":"hud_reset"}
        ]}"#;
        let result = parse_model_output(raw);
        assert_eq!(
            result.actions,
            vec![
                AiAction::HudMove { dx: 2000, dy: -4 },
                AiAction::HudAnchor {
                    anchor: HudAnchor::BottomLeft
                },
                AiAction::StartDab {
                    duration_s: Some(3600)
                },
            ]
        );
    }

    #[test]
    fn start_dab_duration_variants() {
        let none = parse_model_output(r#"{"reply":"Starting.","actions":[{"type":"start_dab"}]}"#);
        assert_eq!(none.actions, vec![AiAction::StartDab { duration_s: None }]);
        let zero = parse_model_output(
            r#"{"reply":"Starting.","actions":[{"type":"start_dab","duration_s":0}]}"#,
        );
        assert_eq!(zero.actions, vec![AiAction::StartDab { duration_s: None }]);
        let small = parse_model_output(
            r#"{"reply":"Starting.","actions":[{"type":"start_dab","duration_s":2}]}"#,
        );
        assert_eq!(
            small.actions,
            vec![AiAction::StartDab {
                duration_s: Some(5)
            }]
        );
    }

    #[test]
    fn malformed_or_empty_output_falls_back_to_reply_only() {
        let prose = parse_model_output("Moving the HUD to the top right.");
        assert_eq!(prose.reply, "Moving the HUD to the top right.");
        assert!(prose.actions.is_empty());
        let truncated = parse_model_output(
            r#"{"reply":"Temperature: 0, Heat: 0, Darkness: 0, Darkness: 0, Darkness..."#,
        );
        assert!(!truncated.reply.is_empty());
        assert!(truncated.actions.is_empty());
        let empty = parse_model_output("   ");
        assert!(!empty.reply.is_empty());
        assert!(empty.actions.is_empty());
        let no_reply = parse_model_output(r#"{"reply":"","actions":[]}"#);
        assert_eq!(no_reply.reply, "No reply from the local model.");
        let only_action = parse_model_output(r#"{"actions":[{"type":"hud_reset"}]}"#);
        assert_eq!(only_action.reply, "The local model returned suggestions only; no actions were applied.");
        assert_eq!(only_action.actions, vec![AiAction::HudReset]);
    }

    #[test]
    fn prompt_admission_rejects_truncation_before_accessing_files() {
        let at_limit = "x".repeat(MAX_PROMPT_CHARS);
        assert_eq!(validate_prompt(&at_limit), Ok(at_limit.as_str()));
        let unicode = format!(" {}", "é".repeat(MAX_PROMPT_CHARS));
        assert_eq!(validate_prompt(&unicode).unwrap().chars().count(), MAX_PROMPT_CHARS);
        let long = format!("{at_limit}y");
        let message = validate_prompt(&long).unwrap_err();
        assert!(validate_prompt("  ").is_err());
        let never_open = Path::new("synthetic-invalid-request-never-opened");
        assert_eq!(interpret_selected_image_cancellable_in(never_open, &long, never_open, &|| false).unwrap_err(), message);
        assert_eq!(interpret_cancellable_in(never_open, &long, None, &AiContext::default(), &|| false).unwrap_err(), message);
    }

    #[test]
    fn reply_is_whitespace_normalized_and_bounded() {
        let long = format!("{{\"reply\":\"{}\",\"actions\":[]}}", "word ".repeat(80));
        let result = parse_model_output(&long);
        assert!(result.reply.chars().count() <= MAX_REPLY_CHARS);
        assert!(!result.reply.contains("  "));
        assert_eq!(clean_reply("  \"Hello   there\"  "), "Hello there");
    }

    #[test]
    fn prompt_includes_context_and_sanitizes_quotes() {
        let ctx = AiContext {
            screen_width: 1920,
            screen_height: 1080,
            hud: Some(HudRect {
                x: 40,
                y: 40,
                width: 470,
                height: 88,
            }),
            active_window_title: Some("map \"final\"".into()),
            active_process: Some("notepad.exe".into()),
            hint: Some("hud_anchor top_right".into()),
        };
        let prompt = build_prompt("move the hud away from the map", &ctx);
        assert!(prompt.contains("Never claim a proposal was executed"));
        assert!(prompt.contains("Do not encourage consumption"));
        assert!(prompt.contains("Screen: 1920x1080. HUD: x=40 y=40 w=470 h=88. Active window: notepad.exe \"map 'final'\".\n"));
        assert!(prompt.contains("Recognized command: hud_anchor top_right."));
        assert!(prompt.ends_with("Command: \"move the hud away from the map\""));
    }

    #[test]
    fn effective_actions_prefer_deterministic_commands() {
        let start =
            parse_model_output(r#"{"reply":"x","actions":[{"type":"hud_move","dx":1,"dy":1}]}"#);
        assert_eq!(
            effective_actions("start a dab for two minutes", &start.actions),
            vec![AiAction::StartDab {
                duration_s: Some(120)
            }]
        );
        assert!(effective_actions("what is the temperature", &start.actions).is_empty());
    }

    #[test]
    fn sight_placement_lets_the_model_choose_the_anchor() {
        let ai = parse_model_output(
            r#"{"reply":"Moved.","actions":[{"type":"hud_anchor","anchor":"bottom_left"}]}"#,
        );
        assert_eq!(
            effective_actions("move the hud away from the map", &ai.actions),
            vec![AiAction::HudAnchor {
                anchor: HudAnchor::BottomLeft
            }]
        );
        assert_eq!(
            effective_actions("move the hud away from the map", &[]),
            vec![AiAction::HudAnchor {
                anchor: HudAnchor::TopRight
            }]
        );
        let bad = parse_model_output(
            r#"{"reply":"x","actions":[{"type":"start_dab","duration_s":120}]}"#,
        );
        assert_eq!(
            effective_actions("move the hud away from the map", &bad.actions),
            vec![AiAction::HudAnchor {
                anchor: HudAnchor::TopRight
            }]
        );
    }

    #[test]
    fn action_json_roundtrip_shapes() {
        let result = parse_model_output(
            r#"{"reply":"ok","actions":[{"type":"start_dab","duration_s":"120"},{"type":"hud_move","dx":0,"dy":0}]}"#,
        );
        assert_eq!(
            result.actions,
            vec![AiAction::StartDab {
                duration_s: Some(120)
            }]
        );
        assert_eq!(
            AiAction::HudAnchor {
                anchor: HudAnchor::TopLeft
            }
            .to_json(),
            json!({"type":"hud_anchor","anchor":"top_left"})
        );
        assert_eq!(
            actions_to_json(&result.actions).as_array().unwrap().len(),
            1
        );
    }
}
