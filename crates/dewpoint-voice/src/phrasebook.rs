//! AI-expanded natural phrasebook. Each line is `code<TAB>phrase`; every
//! entry is validated by tests against the same parser and safety gates as
//! hand-written commands. Generated variants never bypass review-only routes.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::types::{AppPreference, HistoryFilterVoice, VoiceCommand, VoiceStatusQuery};

const RAW: &str = include_str!("../phrasebook.tsv");

fn parse_action(code: &str) -> Option<VoiceCommand> {
    use VoiceCommand as V;
    if let Some(arg) = code.strip_prefix("theme:") {
        return Some(V::SetTheme(arg.to_string()));
    }
    if let Some(arg) = code.strip_prefix("pref:") {
        let (option, state) = arg.split_once(':')?;
        let option = match option {
            "captions" => AppPreference::Captions,
            "contrast" => AppPreference::HighContrast,
            "motion" => AppPreference::ReducedMotion,
            "large_hud" => AppPreference::LargeHud,
            "ambient" => AppPreference::Ambient,
            "humor" => AppPreference::Humor,
            _ => return None,
        };
        let on = match state {
            "on" => Some(true),
            "off" => Some(false),
            "toggle" => None,
            _ => return None,
        };
        return Some(V::SetPreference { option, on });
    }
    if let Some(arg) = code.strip_prefix("text_size:") {
        return arg.parse::<u8>().ok().filter(|v| *v <= 2).map(V::SetTextSize);
    }
    if let Some(arg) = code.strip_prefix("reply_length:") {
        return arg.parse::<u8>().ok().filter(|v| *v <= 2).map(V::SetReplyLength);
    }
    if let Some(arg) = code.strip_prefix("tab:") {
        return Some(V::OpenTab(arg.to_string()));
    }
    if let Some(arg) = code.strip_prefix("status:") {
        return Some(V::ReadStatus(match arg {
            "week_best" => VoiceStatusQuery::WeekBest,
            "prev_profile" => VoiceStatusQuery::PreviousProfile,
            "latest_score" => VoiceStatusQuery::LatestScore,
            "battery" => VoiceStatusQuery::Battery,
            "temperature" => VoiceStatusQuery::Temperature,
            "session" => VoiceStatusQuery::Session,
            "device" => VoiceStatusQuery::Device,
            "profile" => VoiceStatusQuery::Profile,
            "theme" => VoiceStatusQuery::Theme,
            _ => return None,
        }));
    }
    if let Some(arg) = code.strip_prefix("hud:") {
        use crate::types::HudPosition as P;
        let position = match arg {
            "top_left" => P::TopLeft,
            "top_center" => P::TopCenter,
            "top_right" => P::TopRight,
            "middle_left" => P::MiddleLeft,
            "center" => P::Center,
            "middle_right" => P::MiddleRight,
            "bottom_left" => P::BottomLeft,
            "bottom_center" => P::BottomCenter,
            "bottom_right" => P::BottomRight,
            _ => return None,
        };
        return Some(V::MoveHud(position));
    }
    if let Some(arg) = code.strip_prefix("slot:") {
        return Some(V::SelectSlot(arg.parse().ok()?));
    }
    if let Some(arg) = code.strip_prefix("effect:") {
        return Some(V::LanternSelect(arg.to_string()));
    }
    if let Some(arg) = code.strip_prefix("palette:") {
        return Some(V::SetPalette(arg.to_string()));
    }
    Some(match code {
        "start" => V::StartSession,
        "stop" => V::StopSession,
        "boost" => V::Boost,
        "stop_curve" => V::StopCurve,
        "run_curve" => V::RunCurve(None),
        "lantern_on" => V::LanternOn,
        "lantern_off" => V::LanternOff,
        "brightness_up" => V::BrightnessUp,
        "brightness_down" => V::BrightnessDown,
        "speed_up" => V::LedSpeedUp,
        "speed_down" => V::LedSpeedDown,
        "show_run" => V::RunLedShow(None),
        "show_stop" => V::StopLedShow,
        "glow_on" => V::AutoSessionGlow(true),
        "glow_off" => V::AutoSessionGlow(false),
        "scan" => V::Scan,
        "disconnect" => V::Disconnect,
        "hud_open" => V::OpenHud,
        "hud_close" => V::CloseHud,
        "hud_reset" => V::ResetHudPosition,
        "scores" => V::ShowScores,
        "power_off" => V::PowerOff,
        "sleep" => V::Sleep,
        "mute" => V::Mute,
        "unmute" => V::Unmute,
        "next_theme" => V::NextTheme,
        "prev_theme" => V::PreviousTheme,
        "device_picker" => V::OpenDevicePicker,
        "shortcuts" => V::ShowShortcuts,
        "command_palette" => V::OpenCommandPalette,
        "close_dialog" => V::CloseDialog,
        "daily" => V::ShowDailyChallenge,
        "last_session" => V::OpenLastSession,
        "history_all" => V::FilterHistory(HistoryFilterVoice::All),
        "history_profiles" => V::FilterHistory(HistoryFilterVoice::Profiles),
        "history_curves" => V::FilterHistory(HistoryFilterVoice::Curves),
        _ => return None,
    })
}

fn build() -> HashMap<String, VoiceCommand> {
    let mut map = HashMap::new();
    for line in RAW.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((code, phrase)) = line.split_once('\t') else { continue };
        let Some(action) = parse_action(code.trim()) else { continue };
        let key = crate::parser::normalize(phrase).join(" ");
        if key.is_empty() {
            continue;
        }
        // First entry wins; the test module proves there are no conflicting
        // duplicates and that every phrase reaches its declared action.
        map.entry(key).or_insert(action);
    }
    map
}

fn table() -> &'static HashMap<String, VoiceCommand> {
    static TABLE: OnceLock<HashMap<String, VoiceCommand>> = OnceLock::new();
    TABLE.get_or_init(build)
}

pub(crate) fn lookup(tokens: &[String]) -> Option<VoiceCommand> {
    if tokens.is_empty() || table().is_empty() {
        return None;
    }
    table().get(&tokens.join(" ")).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn phrasebook_entries_are_valid_unique_and_reach_declared_actions() {
        let mut seen: HashMap<String, (String, VoiceCommand)> = HashMap::new();
        let mut valid: HashMap<String, (String, VoiceCommand)> = HashMap::new();
        let mut conflicts: Vec<String> = Vec::new();
        let mut effective = 0usize;
        for (line_no, line) in RAW.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (code, phrase) = line.split_once('\t').unwrap_or_else(|| panic!("line {}: missing tab: {line}", line_no + 1));
            let action = parse_action(code).unwrap_or_else(|| panic!("line {}: bad code: {code}", line_no + 1));
            let key = crate::parser::normalize(phrase).join(" ");
            assert!(!key.is_empty(), "line {}: empty normalization: {phrase}", line_no + 1);
            assert!(!phrase.contains(','), "line {}: comma-free phrasebook entries only: {phrase}", line_no + 1);
            if let Some((old_code, old_action)) = seen.get(&key) {
                assert_eq!(old_action, &action, "line {}: {code} '{phrase}' conflicts with {old_code} as '{key}'", line_no + 1);
                continue;
            }
            seen.insert(key.clone(), (code.to_string(), action.clone()));
            if let Some(base) = crate::parser::parse_command_base(phrase) {
                if base != action {
                    conflicts.push(format!("{code}\t{phrase}\tbase={base:?}"));
                    continue;
                }
                valid.insert(key, (code.to_string(), action));
                continue;
            }
            assert_eq!(crate::parse_command(phrase), Some(action.clone()), "phrasebook phrase {phrase}");
            valid.insert(key, (code.to_string(), action));
            effective += 1;
        }
        assert!(conflicts.is_empty(), "phrasebook conflicts with base parser:\n{}", conflicts.join("\n"));
        assert!(effective >= 800, "expected a substantial AI-expanded phrasebook, got {effective} unique effective phrases");
        for code in ["start", "stop", "boost", "lantern_on", "lantern_off", "brightness_up", "brightness_down", "speed_up", "speed_down", "hud_open", "hud_close", "mute", "unmute"] {
            let n = valid.values().filter(|(c, _)| c == code).count();
            assert!(n >= 30, "expected dozens of variants for {code}, got {n}");
        }
        for code in ["tab:dashboard", "tab:curves", "tab:profiles", "tab:lantern", "tab:sessions", "tab:achievements", "tab:settings", "tab:appearance", "status:battery", "status:temperature", "status:session", "status:device", "status:profile", "status:week_best", "status:prev_profile", "status:latest_score"] {
            let n = valid.values().filter(|(c, _)| c == code).count();
            assert!(n >= 20, "expected many variants for {code}, got {n}");
        }
        for code in ["effect:static", "effect:breathing", "effect:flicker", "effect:campfire", "effect:night_light", "effect:rainbow", "effect:waterfall", "effect:disco", "effect:aurora", "effect:pulse", "effect:strobe", "effect:fireworks", "effect:meteor", "effect:tide", "effect:glitter", "palette:ocean", "palette:neon", "palette:sunset", "palette:fire", "palette:ice", "slot:0", "slot:1", "slot:2", "slot:3", "hud:top_left", "hud:center"] {
            let n = valid.values().filter(|(c, _)| c == code).count();
            assert!(n >= 20, "expected many variants for {code}, got {n}");
        }
    }
}
