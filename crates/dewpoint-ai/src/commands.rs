//! Deterministic, model-free voice command parser. This is the authoritative action source for
//! both plain voice control and AI voice mode; the vision model only supplies the spoken reply
//! and optional HUD placement when the transcript needs sight ("away from the map").

use crate::vision::{AiAction, HudAnchor};

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CommandParse {
    pub actions: Vec<AiAction>,
    /// The transcript asks for a HUD position relative to screen content, so a sight-capable
    /// model may choose the placement instead of the default anchor.
    pub sight_placement: bool,
}

const DEFAULT_STEP_PX: i32 = 20;
const MIN_DAB_SECONDS: u32 = 5;
const MAX_DAB_SECONDS: u32 = 3600;

fn tokenize(transcript: &str) -> Vec<String> {
    let lower = transcript.to_lowercase().replace(['\'', '\u{2019}'], "");
    let mut tokens: Vec<String> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect();
    // whisper tiny often hears "dab" as "tab"; repair it only next to dab verbs.
    let dab_verb = tokens.iter().any(|t| {
        matches!(
            t.as_str(),
            "start" | "begin" | "stop" | "end" | "cancel" | "abort" | "boost" | "fire" | "kick" | "kill" | "halt" | "cease" | "quit" | "turbo" | "nuke" | "redline"
        )
    });
    for token in &mut tokens {
        if dab_verb && (token == "tab" || token == "tabs") {
            *token = "dab".to_owned();
        } else if token == "sesh" || token == "seshes" {
            *token = if token == "sesh" { "session".to_owned() } else { "sessions".to_owned() };
        }
    }
    tokens
}

fn word_number(token: &str) -> Option<i64> {
    match token {
        "zero" => Some(0),
        "one" | "a" | "an" => Some(1),
        "two" => Some(2),
        "three" => Some(3),
        "four" => Some(4),
        "five" => Some(5),
        "six" => Some(6),
        "seven" => Some(7),
        "eight" => Some(8),
        "nine" => Some(9),
        "ten" => Some(10),
        "eleven" => Some(11),
        "twelve" => Some(12),
        "thirteen" => Some(13),
        "fourteen" => Some(14),
        "fifteen" => Some(15),
        "sixteen" => Some(16),
        "seventeen" => Some(17),
        "eighteen" => Some(18),
        "nineteen" => Some(19),
        "twenty" => Some(20),
        "thirty" => Some(30),
        "forty" => Some(40),
        "fifty" => Some(50),
        "sixty" => Some(60),
        "seventy" => Some(70),
        "eighty" => Some(80),
        "ninety" => Some(90),
        other => other.parse::<i64>().ok().filter(|_| other.bytes().all(|b| b.is_ascii_digit())),
    }
}

fn number_at(tokens: &[String], index: usize) -> Option<(i64, usize)> {
    let first = word_number(tokens.get(index)?)?;
    if first >= 20 && first % 10 == 0
        && let Some(second) = tokens.get(index + 1).and_then(|t| word_number(t))
        && (1..10).contains(&second)
    {
        return Some((first + second, 2));
    }
    Some((first, 1))
}

fn skip_word(token: &str) -> bool {
    matches!(
        token,
        "pixels" | "pixel" | "px" | "points" | "point" | "to" | "the" | "by" | "and" | "of" | "it" | "some" | "about"
    )
}

fn direction(token: &str) -> Option<(i32, i32)> {
    match token {
        "left" | "leftward" | "leftwards" => Some((-1, 0)),
        "right" | "rightward" | "rightwards" => Some((1, 0)),
        "up" | "upward" | "upwards" | "higher" => Some((0, -1)),
        "down" | "downward" | "downwards" | "lower" => Some((0, 1)),
        _ => None,
    }
}

fn parse_move(tokens: &[String]) -> Option<(i32, i32)> {
    let mut dx = 0i64;
    let mut dy = 0i64;
    let mut found_dir = false;
    let mut consumed = vec![false; tokens.len()];
    for (i, token) in tokens.iter().enumerate() {
        let Some((sx, sy)) = direction(token) else { continue };
        if consumed[i] {
            continue;
        }
        found_dir = true;
        let mut value: Option<i64> = None;
        // Look backwards first ("2 pixels to the left"), then forwards ("left by 2 pixels").
        let mut j = i;
        let mut skipped = 0;
        while j > 0 && skipped < 4 {
            j -= 1;
            if consumed[j] || skip_word(&tokens[j]) {
                skipped += 1;
                continue;
            }
            if let Some((mut n, len)) = number_at(tokens, j) {
                if j + len <= i {
                    if (1..10).contains(&n) && j > 0 && !consumed[j - 1] {
                        if let Some(tens) = word_number(&tokens[j - 1])
                            && tens >= 20
                            && tens % 10 == 0
                        {
                            n += tens;
                            consumed[j - 1] = true;
                        }
                    }
                    value = Some(n);
                    for slot in &mut consumed[j..j + len] {
                        *slot = true;
                    }
                }
                break;
            }
            break;
        }
        if value.is_none() {
            let mut k = i + 1;
            let mut skipped = 0;
            while k < tokens.len() && skipped < 4 {
                if consumed[k] || skip_word(&tokens[k]) {
                    skipped += 1;
                    k += 1;
                    continue;
                }
                if let Some((n, len)) = number_at(tokens, k) {
                    value = Some(n);
                    for slot in &mut consumed[k..(k + len).min(tokens.len())] {
                        *slot = true;
                    }
                }
                break;
            }
        }
        let amount = value.unwrap_or(DEFAULT_STEP_PX as i64).clamp(0, 2000);
        dx += sx as i64 * amount;
        dy += sy as i64 * amount;
    }
    if !found_dir {
        return None;
    }
    let dx = dx.clamp(-2000, 2000) as i32;
    let dy = dy.clamp(-2000, 2000) as i32;
    ((dx != 0) || (dy != 0)).then_some((dx, dy))
}

fn parse_anchor(tokens: &[String]) -> Option<HudAnchor> {
    let has = |words: &[&str]| tokens.iter().any(|t| words.contains(&t.as_str()));
    let top = has(&["top", "upper", "topmost"]);
    let bottom = has(&["bottom", "lower"]);
    let left = has(&["left"]);
    let right = has(&["right"]);
    let center = has(&["center", "centre", "middle"]);
    if center {
        return Some(HudAnchor::Center);
    }
    match (top || bottom, left || right) {
        (true, true) => Some(match (top, left) {
            (true, true) => HudAnchor::TopLeft,
            (true, false) => HudAnchor::TopRight,
            (false, true) => HudAnchor::BottomLeft,
            (false, false) => HudAnchor::BottomRight,
        }),
        (true, false) => Some(if top { HudAnchor::TopRight } else { HudAnchor::BottomRight }),
        (false, true) => Some(if left { HudAnchor::TopLeft } else { HudAnchor::TopRight }),
        (false, false) => None,
    }
}

fn unit_seconds(token: &str) -> Option<i64> {
    match token {
        "second" | "seconds" | "sec" | "secs" | "s" => Some(1),
        "minute" | "minutes" | "min" | "mins" | "m" => Some(60),
        _ => None,
    }
}

fn parse_duration(tokens: &[String]) -> Option<u32> {
    let mut total: i64 = 0;
    let mut found = false;
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "half" {
            let mut k = i + 1;
            if tokens.get(k).is_some_and(|t| matches!(t.as_str(), "a" | "an")) {
                k += 1;
            }
            if let Some(unit) = tokens.get(k).and_then(|t| unit_seconds(t)) {
                total += unit / 2;
                found = true;
                i = k + 1;
                continue;
            }
        }
        if let Some((value, len)) = number_at(tokens, i) {
            let mut unit_index = i + len;
            // "2 minutes", "2 min", "2 min 30 sec"; allow one filler word ("more") only if next is unit.
            if let Some(unit) = tokens.get(unit_index).and_then(|t| unit_seconds(t)) {
                let mut seconds = value * unit;
                unit_index += 1;
                if tokens.get(unit_index).is_some_and(|t| t == "and")
                    && tokens.get(unit_index + 1).is_some_and(|t| t == "a")
                    && tokens.get(unit_index + 2).is_some_and(|t| t == "half")
                {
                    seconds += unit / 2;
                    unit_index += 3;
                }
                total += seconds;
                found = true;
                i = unit_index;
                continue;
            }
        }
        i += 1;
    }
    if !found || total <= 0 {
        return None;
    }
    Some(total.clamp(MIN_DAB_SECONDS as i64, MAX_DAB_SECONDS as i64) as u32)
}

pub fn has_hud_intent(transcript: &str) -> bool {
    let tokens = tokenize(transcript);
    tokens.iter().any(|t| matches!(t.as_str(), "hud" | "overlay" | "heads"))
        || (tokens.iter().any(|t| matches!(t.as_str(), "move" | "nudge" | "shift" | "put" | "place"))
            && (tokens.iter().any(|t| direction(t).is_some()) || tokens.iter().any(|t| t == "corner"))
            && tokens.iter().any(|t| matches!(t.as_str(), "pixels" | "pixel" | "px" | "it")))
}

pub fn has_dab_intent(transcript: &str) -> bool {
    let tokens = tokenize(transcript);
    tokens.iter().any(|t| matches!(t.as_str(), "dab" | "dabs" | "boost" | "session" | "heat" | "heating" | "temperature"))
}

pub fn parse(transcript: &str) -> CommandParse {
    let tokens = tokenize(transcript);
    if tokens.is_empty()
        || tokens.iter().any(|t| matches!(t.as_str(), "not" | "dont" | "doesnt" | "didnt" | "cant" | "cannot" | "wont" | "never" | "no" | "nope" | "nah" | "nor" | "neither"))
    {
        return CommandParse::default();
    }
    let mut out = CommandParse::default();
    let has = |words: &[&str]| tokens.iter().any(|t| words.contains(&t.as_str()));

    let hud_context = has(&["hud", "overlay"]) || (has(&["heads"]) && has(&["up"]));
    let move_context = hud_context
        || (has(&["move", "nudge", "shift"]) && has(&["pixels", "pixel", "px"]));
    if move_context {
        // A named corner/center is an absolute placement, not a pixel nudge.
        // Keep ordinary directional phrases (including "lower 7") relative,
        // and prefer an explicit numeric/pixel displacement when present.
        let explicit_displacement = has(&["pixels", "pixel", "px"])
            || tokens.iter().any(|token| word_number(token).is_some() && token != "a" && token != "an");
        let named_anchor = has(&["center", "centre", "middle", "corner", "topmost"])
            || (has(&["top", "upper", "bottom", "lower"]) && has(&["left", "right"]));
        if has(&["reset", "default", "restore"]) {
            out.actions.push(AiAction::HudReset);
        } else if let Some(anchor) = (named_anchor && !explicit_displacement)
            .then(|| parse_anchor(&tokens)).flatten()
        {
            out.actions.push(AiAction::HudAnchor { anchor });
        } else if let Some((dx, dy)) = parse_move(&tokens) {
            out.actions.push(AiAction::HudMove { dx, dy });
        } else if let Some(anchor) = parse_anchor(&tokens) {
            out.actions.push(AiAction::HudAnchor { anchor });
        } else if has(&["away", "clear", "hide"]) || (has(&["out"]) && has(&["way"])) || has(&["off"]) {
            // The default corner keeps plain voice control useful without a vision model; AI
            // mode lets the sight model pick the HUD placement from the screenshot instead.
            out.sight_placement = true;
            out.actions.push(AiAction::HudAnchor { anchor: HudAnchor::TopRight });
        }
    }

    let stop = has(&["stop", "end", "cancel", "abort", "finish", "halt", "kill", "terminate", "cease", "quit", "pause", "cut", "douse", "extinguish"]);
    let start = has(&["start", "begin", "run", "kick", "fire", "launch", "ignite", "commence", "engage", "preheat", "do", "roll"]);
    let dab_word = has(&["dab", "dabs", "session", "sessions", "cycle", "heat", "heating", "warmup", "dabbing", "bowl", "wax", "oil", "herb", "concentrate", "shatter", "rosin", "extract", "heater"]);
    let start_it = has(&["it"]) && has(&["up", "off"]) && has(&["start", "fire", "kick", "warm", "heat", "crank", "do", "preheat"]);
    let heat_up = has(&["up"]) && has(&["heat", "warm", "preheat", "heating"]);
    let boost = has(&["boost", "turbo", "overdrive", "nuke", "redline"])
        || (has(&["send"]) && has(&["it", "moon", "full"]))
        || (has(&["full", "max", "maximum", "all", "eleven"]) && has(&["power", "heat", "mode", "boost", "turbo", "beans", "out", "send", "crank"]))
        || (has(&["give", "gimme"]) && has(&["everything", "all"]));
    if stop && (dab_word || tokens.len() <= 3 || has(&["it", "device"])) {
        out.actions.push(AiAction::StopDab);
    } else if boost {
        out.actions.push(AiAction::Boost);
    } else if (start && dab_word) || start_it || heat_up {
        out.actions.push(AiAction::StartDab { duration_s: parse_duration(&tokens) });
    }
    out.actions.truncate(3);
    out
}

pub fn parse_command(transcript: &str) -> Vec<AiAction> {
    parse(transcript).actions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hud_move(dx: i32, dy: i32) -> AiAction {
        AiAction::HudMove { dx, dy }
    }

    #[test]
    fn hud_pixel_moves_parse_numbers_and_directions() {
        assert_eq!(parse_command("Move the HUD 2 pixels to the left."), vec![hud_move(-2, 0)]);
        assert_eq!(parse_command("move the hud two pixels to the left"), vec![hud_move(-2, 0)]);
        assert_eq!(parse_command("Nudge the HUD 20 pixels right"), vec![hud_move(20, 0)]);
        assert_eq!(parse_command("move the HUD left by 15 pixels"), vec![hud_move(-15, 0)]);
        assert_eq!(parse_command("move the hud 10 pixels right and 5 pixels down"), vec![hud_move(10, 5)]);
        assert_eq!(parse_command("move the hud up 7"), vec![hud_move(0, -7)]);
        assert_eq!(parse_command("move the hud left twice as far"), vec![hud_move(-20, 0)]);
        assert_eq!(parse_command("nudge the overlay twenty five pixels to the right"), vec![hud_move(25, 0)]);
    }

    #[test]
    fn hud_positioning_reset_and_sight_requests() {
        assert_eq!(parse_command("reset the hud"), vec![AiAction::HudReset]);
        assert_eq!(
            parse_command("put the hud in the bottom left corner"),
            vec![AiAction::HudAnchor { anchor: HudAnchor::BottomLeft }]
        );
        assert_eq!(
            parse_command("center the hud"),
            vec![AiAction::HudAnchor { anchor: HudAnchor::Center }]
        );
        assert_eq!(
            parse_command("move the hud to the top right"),
            vec![AiAction::HudAnchor { anchor: HudAnchor::TopRight }]
        );
        let away = parse("move the hud away from the map");
        assert!(away.sight_placement);
        assert_eq!(away.actions, vec![AiAction::HudAnchor { anchor: HudAnchor::TopRight }]);
        let out_of_way = parse("move the hud out of the way");
        assert!(out_of_way.sight_placement);
        assert_eq!(out_of_way.actions.len(), 1);
    }

    #[test]
    fn named_corner_precedes_nudges_without_changing_directional_moves() {
        for (phrase, anchor) in [
            ("move hud bottom left", HudAnchor::BottomLeft),
            ("move the overlay lower right", HudAnchor::BottomRight),
            ("put hud in upper left corner", HudAnchor::TopLeft),
            ("move hud to top right", HudAnchor::TopRight),
        ] {
            assert_eq!(parse_command(phrase), vec![AiAction::HudAnchor { anchor }], "{phrase}");
        }
        assert_eq!(parse_command("move hud left"), vec![hud_move(-20, 0)]);
        assert_eq!(parse_command("move hud lower 7"), vec![hud_move(0, 7)]);
        assert_eq!(parse_command("move hud right 25 pixels"), vec![hud_move(25, 0)]);
    }

    #[test]
    fn dab_commands_and_duration_overrides() {
        assert_eq!(
            parse_command("Start a dab for two minutes."),
            vec![AiAction::StartDab { duration_s: Some(120) }]
        );
        assert_eq!(
            parse_command("start a tab for 2 minutes"),
            vec![AiAction::StartDab { duration_s: Some(120) }]
        );
        assert_eq!(
            parse_command("start a dab for 90 seconds"),
            vec![AiAction::StartDab { duration_s: Some(90) }]
        );
        assert_eq!(
            parse_command("start a dab for one minute and a half"),
            vec![AiAction::StartDab { duration_s: Some(90) }]
        );
        assert_eq!(
            parse_command("start a dab for half a minute"),
            vec![AiAction::StartDab { duration_s: Some(30) }]
        );
        assert_eq!(parse_command("start a dab"), vec![AiAction::StartDab { duration_s: None }]);
        assert_eq!(parse_command("start a dab for 99 minutes"), vec![AiAction::StartDab { duration_s: Some(3600) }]);
        assert_eq!(parse_command("start a dab for 1 second"), vec![AiAction::StartDab { duration_s: Some(5) }]);
        assert_eq!(parse_command("Stop the dab"), vec![AiAction::StopDab]);
        assert_eq!(parse_command("stop the dab and boost for 10 seconds"), vec![AiAction::StopDab]);
        assert_eq!(parse_command("boost"), vec![AiAction::Boost]);
        assert_eq!(parse_command("boost for ten seconds"), vec![AiAction::Boost]);
        assert_eq!(parse_command("fire it up"), vec![AiAction::StartDab { duration_s: None }]);
        assert_eq!(parse_command("kick it off"), vec![AiAction::StartDab { duration_s: None }]);
        assert_eq!(parse_command("warm up for two minutes"), vec![AiAction::StartDab { duration_s: Some(120) }]);
        assert_eq!(parse_command("start a sesh for 90 seconds"), vec![AiAction::StartDab { duration_s: Some(90) }]);
        assert_eq!(parse_command("start a 2 minute dab"), vec![AiAction::StartDab { duration_s: Some(120) }]);
        assert_eq!(parse_command("send it"), vec![AiAction::Boost]);
        assert_eq!(parse_command("nuke it"), vec![AiAction::Boost]);
        assert_eq!(parse_command("crank it to eleven"), vec![AiAction::Boost]);
        assert_eq!(parse_command("send it to the moon"), vec![AiAction::Boost]);
        assert_eq!(parse_command("cut the heat"), vec![AiAction::StopDab]);
        assert_eq!(parse_command("kill the sesh"), vec![AiAction::StopDab]);
        assert_eq!(parse_command("extinguish the dab"), vec![AiAction::StopDab]);
        assert!(parse_command("don't send it").is_empty());
        assert!(parse_command("never boost").is_empty());
        assert!(parse_command("do not fire it up").is_empty());
        assert!(parse_command("don't start a dab for 2 minutes").is_empty());
    }

    #[test]
    fn non_commands_and_unrelated_requests_do_nothing() {
        assert!(parse_command("what is the temperature").is_empty());
        assert!(parse_command("what is on my screen").is_empty());
        assert!(parse_command("open the settings page").is_empty());
        assert!(parse_command("start the app").is_empty());
        assert!(parse_command("").is_empty());
        assert!(parse_command("stop").contains(&AiAction::StopDab));
    }

    #[test]
    fn combined_commands_keep_both_actions_in_order() {
        let actions = parse_command("move the hud 20 pixels left and start a dab for 2 minutes");
        assert_eq!(actions, vec![hud_move(-20, 0), AiAction::StartDab { duration_s: Some(120) }]);
    }
}
