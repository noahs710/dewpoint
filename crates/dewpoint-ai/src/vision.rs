//! Screen-aware local VLM interpretation (SmolVLM-256M via llama.cpp) with schema-constrained
//! output and tolerant JSON extraction. Any failure falls back to a reply-only result.

use crate::commands;
use crate::store;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MAX_ACTIONS: usize = 3;
pub const MAX_REPLY_CHARS: usize = 160;
const VLM_TIMEOUT: Duration = Duration::from_secs(45);
const MAX_REPLY_TOKENS: u32 = 128;
const IMAGE_MAX_TOKENS: u32 = 64;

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
            "bottom_right" | "bottomright" | "lower_right" | "right_bottom" => Some(Self::BottomRight),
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
        matches!(self, Self::HudMove { .. } | Self::HudAnchor { .. } | Self::HudReset)
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::HudMove { dx, dy } => json!({ "type": "hud_move", "dx": dx, "dy": dy }),
            Self::HudAnchor { anchor } => json!({ "type": "hud_anchor", "anchor": anchor.as_str() }),
            Self::HudReset => json!({ "type": "hud_reset" }),
            Self::StartDab { duration_s } => json!({ "type": "start_dab", "duration_s": duration_s }),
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
    let window = match (ctx.active_process.as_deref(), ctx.active_window_title.as_deref()) {
        (Some(p), Some(t)) if !t.is_empty() => format!("{p} \"{}\"", sanitize_inline(t, 80)),
        (Some(p), _) => p.to_owned(),
        (None, Some(t)) if !t.is_empty() => format!("\"{}\"", sanitize_inline(t, 80)),
        _ => "unknown".to_owned(),
    };
    let mut prompt = String::new();
    prompt.push_str(
        "You are Dewpoint's local voice assistant for a Puffco dab dashboard with a floating HUD overlay.\n\
         Look at the screenshot and the spoken command. Reply with one short sentence and at most two actions.\n\
         Actions: hud_move(dx,dy) pixels, negative dx moves left, negative dy moves up; hud_anchor(anchor) top_left, top_right, bottom_left, bottom_right, center; hud_reset; start_dab(duration_s) seconds; stop_dab; boost. Use actions [] for questions.\n\
         Examples:\n\
         Command: \"move the hud away from the map\"\n\
         {\"reply\":\"Moving the HUD to the top right, clear of the map.\",\"actions\":[{\"type\":\"hud_anchor\",\"anchor\":\"top_right\"}]}\n\
         Command: \"start a dab for two minutes\"\n\
         {\"reply\":\"Starting a two minute dab.\",\"actions\":[{\"type\":\"start_dab\",\"duration_s\":120}]}\n\
         Command: \"what is the temperature\"\n\
         {\"reply\":\"The dashboard shows the current temperature.\",\"actions\":[]}\n",
    );
    prompt.push_str(&format!("Screen: {screen}. HUD: {hud}. Active window: {window}.\n"));
    if let Some(hint) = ctx.hint.as_deref().filter(|h| !h.trim().is_empty()) {
        prompt.push_str(&format!("Recognized command: {}.\n", sanitize_inline(hint, 100)));
    }
    prompt.push_str(&format!("Command: \"{}\"", sanitize_inline(transcript, 240)));
    prompt
}

fn sanitize_inline(text: &str, max_chars: usize) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.replace(['"', '\\'], "'").chars().take(max_chars).collect()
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
    let trimmed = collapsed.trim_matches(|c| matches!(c, '"' | '\'' | '`' | ' ')).to_owned();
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
    let kind = object.get("type").and_then(Value::as_str)?.trim().to_ascii_lowercase();
    match kind.as_str() {
        "hud_move" | "hud_nudge" | "move_hud" | "nudge_hud" => {
            let dx = int_value(object.get("dx").or_else(|| object.get("x"))).unwrap_or(0).clamp(-2000, 2000) as i32;
            let dy = int_value(object.get("dy").or_else(|| object.get("y"))).unwrap_or(0).clamp(-2000, 2000) as i32;
            ((dx != 0) || (dy != 0)).then_some(AiAction::HudMove { dx, dy })
        }
        "hud_anchor" | "anchor_hud" | "hud_position" => {
            let anchor = object.get("anchor").and_then(Value::as_str).and_then(HudAnchor::parse)?;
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
            reply: if reply.is_empty() { "No reply from the local model.".to_owned() } else { reply },
            actions: Vec::new(),
        };
    };
    let raw_reply = object.get("reply").and_then(Value::as_str).map(clean_reply).unwrap_or_default();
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
        if actions.is_empty() { "Done.".to_owned() } else { "Applying the command.".to_owned() }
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
    std::thread::available_parallelism().map(|n| n.get().min(8) as u32).unwrap_or(4).max(2)
}

fn wait_with_timeout(mut child: std::process::Child, timeout: Duration) -> Result<std::process::ExitStatus, String> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("local AI timed out after {}s", timeout.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(format!("waiting for local AI: {e}")),
        }
    }
}

pub fn interpret(transcript: &str, screenshot: Option<&Path>, ctx: &AiContext) -> Result<AiResult, String> {
    interpret_in(&store::ai_dir(), transcript, screenshot, ctx)
}

pub fn interpret_in(
    dir: &Path,
    transcript: &str,
    screenshot: Option<&Path>,
    ctx: &AiContext,
) -> Result<AiResult, String> {
    let transcript = transcript.trim();
    if transcript.is_empty() {
        return Err("empty transcript".to_owned());
    }
    let cli = crate::catalog::vision_cli(dir);
    let model = crate::catalog::vision_model(dir);
    let mmproj = crate::catalog::vision_mmproj(dir);
    for path in [&cli, &model, &mmproj] {
        if !path.is_file() {
            return Err(format!("local AI is not installed ({})", path.display()));
        }
    }
    let blank_path: Option<PathBuf> = match screenshot {
        Some(path) if path.is_file() => None,
        Some(path) => return Err(format!("screenshot not found: {}", path.display())),
        None => Some(scratch_blank_image(dir)?),
    };
    let image: &Path = match screenshot {
        Some(path) => path,
        None => blank_path.as_deref().expect("blank placeholder image"),
    };
    let prompt = build_prompt(transcript, ctx);
    let mut command = Command::new(&cli);
    command
        .arg("-m").arg(&model)
        .arg("--mmproj").arg(&mmproj)
        .arg("--image").arg(image)
        .arg("-p").arg(&prompt)
        .arg("-n").arg(MAX_REPLY_TOKENS.to_string())
        .arg("-t").arg(thread_count().to_string())
        .arg("--temp").arg("0")
        .arg("-s").arg("1")
        .arg("--no-warmup")
        .arg("--image-max-tokens").arg(IMAGE_MAX_TOKENS.to_string())
        .arg("-j").arg(ACTION_SCHEMA);
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|e| format!("starting local AI: {e}"))?;
    let stdout = child.stdout.take();
    let status = wait_with_timeout(child, VLM_TIMEOUT);
    if let Some(path) = &blank_path {
        let _ = std::fs::remove_file(path);
    }
    let status = status?;
    let mut text = String::new();
    if let Some(mut pipe) = stdout {
        use std::io::Read;
        let _ = pipe.read_to_string(&mut text);
    }
    if !status.success() {
        return Err(format!("local AI exited with {status}"));
    }
    Ok(parse_model_output(&text))
}

pub fn scratch_blank_image(dir: &Path) -> Result<PathBuf, String> {
    let tmp_dir = dir.join("tmp");
    std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("creating {}: {e}", tmp_dir.display()))?;
    let path = tmp_dir.join(format!("blank-{}.bmp", std::process::id()));
    crate::screen::write_blank_bmp(&path, 64, 64).map_err(|e| format!("writing placeholder image: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_is_valid_json_and_lists_every_action() {
        let schema: Value = serde_json::from_str(ACTION_SCHEMA).unwrap();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["required"], json!(["reply", "actions"]));
        assert_eq!(schema["properties"]["reply"]["type"], "string");
        assert_eq!(schema["properties"]["actions"]["type"], "array");
        assert_eq!(schema["properties"]["actions"]["maxItems"], MAX_ACTIONS);
        let variants = schema["properties"]["actions"]["items"]["oneOf"].as_array().unwrap();
        let types: Vec<&str> = variants
            .iter()
            .map(|v| v["properties"]["type"]["enum"][0].as_str().unwrap())
            .collect();
        assert_eq!(types, vec!["hud_move", "hud_anchor", "hud_reset", "start_dab", "stop_dab", "boost"]);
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
                AiAction::HudAnchor { anchor: HudAnchor::BottomLeft },
                AiAction::StartDab { duration_s: Some(3600) },
            ]
        );
    }

    #[test]
    fn start_dab_duration_variants() {
        let none = parse_model_output(r#"{"reply":"Starting.","actions":[{"type":"start_dab"}]}"#);
        assert_eq!(none.actions, vec![AiAction::StartDab { duration_s: None }]);
        let zero = parse_model_output(r#"{"reply":"Starting.","actions":[{"type":"start_dab","duration_s":0}]}"#);
        assert_eq!(zero.actions, vec![AiAction::StartDab { duration_s: None }]);
        let small = parse_model_output(r#"{"reply":"Starting.","actions":[{"type":"start_dab","duration_s":2}]}"#);
        assert_eq!(small.actions, vec![AiAction::StartDab { duration_s: Some(5) }]);
    }

    #[test]
    fn malformed_or_empty_output_falls_back_to_reply_only() {
        let prose = parse_model_output("Moving the HUD to the top right.");
        assert_eq!(prose.reply, "Moving the HUD to the top right.");
        assert!(prose.actions.is_empty());
        let truncated = parse_model_output(r#"{"reply":"Temperature: 0, Heat: 0, Darkness: 0, Darkness: 0, Darkness..."#);
        assert!(!truncated.reply.is_empty());
        assert!(truncated.actions.is_empty());
        let empty = parse_model_output("   ");
        assert!(!empty.reply.is_empty());
        assert!(empty.actions.is_empty());
        let no_reply = parse_model_output(r#"{"reply":"","actions":[]}"#);
        assert_eq!(no_reply.reply, "Done.");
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
            hud: Some(HudRect { x: 40, y: 40, width: 470, height: 88 }),
            active_window_title: Some("map \"final\"".into()),
            active_process: Some("notepad.exe".into()),
            hint: Some("hud_anchor top_right".into()),
        };
        let prompt = build_prompt("move the hud away from the map", &ctx);
        assert!(prompt.contains("Screen: 1920x1080. HUD: x=40 y=40 w=470 h=88. Active window: notepad.exe \"map 'final'\".\n"));
        assert!(prompt.contains("Recognized command: hud_anchor top_right."));
        assert!(prompt.ends_with("Command: \"move the hud away from the map\""));
    }

    #[test]
    fn effective_actions_prefer_deterministic_commands() {
        let start = parse_model_output(r#"{"reply":"x","actions":[{"type":"hud_move","dx":1,"dy":1}]}"#);
        assert_eq!(
            effective_actions("start a dab for two minutes", &start.actions),
            vec![AiAction::StartDab { duration_s: Some(120) }]
        );
        assert!(effective_actions("what is the temperature", &start.actions).is_empty());
    }

    #[test]
    fn sight_placement_lets_the_model_choose_the_anchor() {
        let ai = parse_model_output(r#"{"reply":"Moved.","actions":[{"type":"hud_anchor","anchor":"bottom_left"}]}"#);
        assert_eq!(
            effective_actions("move the hud away from the map", &ai.actions),
            vec![AiAction::HudAnchor { anchor: HudAnchor::BottomLeft }]
        );
        assert_eq!(
            effective_actions("move the hud away from the map", &[]),
            vec![AiAction::HudAnchor { anchor: HudAnchor::TopRight }]
        );
        let bad = parse_model_output(r#"{"reply":"x","actions":[{"type":"start_dab","duration_s":120}]}"#);
        assert_eq!(
            effective_actions("move the hud away from the map", &bad.actions),
            vec![AiAction::HudAnchor { anchor: HudAnchor::TopRight }]
        );
    }

    #[test]
    fn action_json_roundtrip_shapes() {
        let result = parse_model_output(r#"{"reply":"ok","actions":[{"type":"start_dab","duration_s":"120"},{"type":"hud_move","dx":0,"dy":0}]}"#);
        assert_eq!(result.actions, vec![AiAction::StartDab { duration_s: Some(120) }]);
        assert_eq!(
            AiAction::HudAnchor { anchor: HudAnchor::TopLeft }.to_json(),
            json!({"type":"hud_anchor","anchor":"top_left"})
        );
        assert_eq!(actions_to_json(&result.actions).as_array().unwrap().len(), 1);
    }
}
