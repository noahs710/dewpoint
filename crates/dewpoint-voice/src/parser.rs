//! Pure phrase parsing for voice commands.
//!
//! Normalizes dictated text (case, punctuation, fillers, wake words, number words) and maps it to a
//! [`VoiceCommand`]. Every matcher validates that *all* tokens belong to the pattern, so unrelated
//! speech such as "stop the music" is rejected instead of triggering a partial match.

use crate::types::{AppPreference, HistoryFilterVoice, HudPosition, VoiceCommand, VoiceStatusQuery};

/// Delta applied by "more time" / "less time" / "add time" when no number is spoken.
pub const DEFAULT_TIME_STEP: f64 = 30.0;

const FILLER_TOKENS: &[&str] = &[
    "please", "pls", "plz", "kindly", "lets", "cheers", "thanks", "thank", "ta", "asap",
    "mate", "buddy", "bro", "bruh", "dude", "man", "hun", "honey", "hon", "love", "boss", "friend",
    "fella", "folks", "yall", "now", "quickly", "quick", "simply", "actually", "basically",
    "honestly", "literally", "just", "um", "umm", "uh", "er", "erm", "ah", "hmm", "well", "so",
    "oh", "wee", "kinda", "sorta", "like", "im", "id", "ill", "imma", "gonna", "wanna",
    "gotta", "hafta", "finna", "oughta", "lemme", "then", "too", "ok", "okay", "yeah", "yea",
    "yep", "yup", "aye",
];
const LEAD_IN_TOKENS: &[&str] = &[
    "hey", "ok", "okay", "yo", "um", "umm", "uh", "er", "erm", "ah", "hmm", "well",
    "so", "right", "alright", "righto", "yeah", "yea", "yep", "yup", "aye", "just", "now", "please",
];
const NEGATION_TOKENS: &[&str] = &[
    "not", "dont", "doesnt", "didnt", "cant", "cannot", "wont", "wouldnt", "shouldnt", "couldnt",
    "mustnt", "neednt", "mightnt", "isnt", "arent", "wasnt", "werent", "havent", "hasnt", "hadnt",
    "aint", "never", "nope", "nah", "no", "none", "neither", "nor",
];

/// A selectable wake word. The engine only accepts a command that starts with the active word
/// (optionally preceded by a lead-in such as "hey"), or follows a wake-only phrase within the
/// armed phrase window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WakeWord {
    /// Stable id persisted in voice preferences.
    pub id: &'static str,
    /// Human-readable name shown in the UI.
    pub label: &'static str,
    /// Normalized tokens (after phrase merging) accepted as this wake word.
    pub aliases: &'static [&'static str],
}

/// Wake word ids the user can select.
pub const WAKE_WORDS: &[WakeWord] = &[
    WakeWord { id: "puffco", label: "Puffco", aliases: &["puffco", "puffcoo"] },
    WakeWord { id: "carta", label: "Carta", aliases: &["carta", "cartah"] },
];

/// Default wake word id.
pub const DEFAULT_WAKE_WORD: &str = "puffco";

/// Every normalized token that can act as a wake word (including recognizer variants).
const WAKE_NAMES: &[&str] = &["puffco", "puffcoo", "carta", "cartah"];

/// Looks up a selectable wake word by id.
pub fn wake_word(id: &str) -> Option<&'static WakeWord> {
    WAKE_WORDS.iter().find(|w| w.id == id)
}

/// A custom wake phrase must remain recognizable after normalization, and
/// cannot itself be a command or consist only of a filler/lead-in.
pub fn custom_wake_phrase(input: &str) -> Option<String> {
    let canonical = input.split_whitespace().collect::<Vec<_>>().join(" ");
    if !(2..=40).contains(&canonical.len()) || canonical.split_whitespace().count() > 4
        || !canonical.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ') {
        return None;
    }
    let words = normalize(&canonical);
    let first = canonical.split_whitespace().next()?.to_ascii_lowercase();
    if LEAD_IN_TOKENS.contains(&first.as_str()) || FILLER_TOKENS.contains(&first.as_str()) {
        return None;
    }
    if words.is_empty() || words.iter().all(|word| LEAD_IN_TOKENS.contains(&word.as_str()))
        || parse_command(&canonical).is_some() {
        return None;
    }
    Some(canonical.to_ascii_lowercase())
}

fn is_wake_alias(tok: &str) -> bool {
    WAKE_NAMES.contains(&tok)
}

/// An explicit different brand wake must not be stripped by the plain
/// command parser when a previous wake-only phrase is still armed.
pub(crate) fn starts_with_builtin_wake(input: &str) -> bool {
    normalize(input).first().is_some_and(|word| is_wake_alias(word))
}

const TEMP_UNITS: &[&str] = &["degrees", "degree", "deg", "f", "fahrenheit"];
const TEMP_NOUNS: &[&str] = &["temp", "temperature", "heat"];
const TIME_NOUNS: &[&str] = &["time", "timer", "duration", "countdown"];
const TIME_UNIT_WORDS: &[&str] = &["second", "seconds", "sec", "secs", "minute", "minutes", "min", "mins", "hour", "hours", "hr", "hrs"];

/// Parse a spoken number (digits or English words) that makes up the entire input.
///
/// Handles "ten", "twenty five", "twenty-five", "five hundred", "one hundred and five",
/// "two thousand five", "2.5", "two point five", "half", "a half", "one and a half",
/// "minus five" and "negative ten". Returns `None` when the input is not a number or has
/// leftover words ("ten degrees").
pub fn parse_number_words(input: &str) -> Option<f64> {
    let tokens = tokenize(input);
    if tokens.is_empty() {
        return None;
    }
    let (value, next) = scan_number(&tokens, 0)?;
    if next == tokens.len() {
        Some(value)
    } else {
        None
    }
}

/// Result of checking a finalized phrase against the wake word gate.
#[derive(Debug, Clone, PartialEq)]
pub enum WakePhrase {
    /// The phrase does not start with the configured wake word.
    NoWake,
    /// Only the wake word was spoken; the engine may arm the phrase window for a follow-up command.
    WakeOnly,
    /// The wake word was followed by speech naming this command.
    Command(VoiceCommand),
    /// The wake word was followed by speech that is not a command.
    Unparsed,
}

/// Parse a dictated phrase into a command, or `None` when it is not a command.
///
/// This is the raw command grammar: fillers and a leading wake word are ignored, and no wake
/// word is required. The engine only calls it after the wake gate ([`parse_wake_phrase`] or the
/// armed follow-up phrase window).
pub fn parse_command(input: &str) -> Option<VoiceCommand> {
    let tokens = normalize(input);
    if tokens.is_empty() {
        return None;
    }
    parse_tokens(&strip_leading_wake(tokens))
}

fn strip_leading_wake(mut tokens: Vec<String>) -> Vec<String> {
    while tokens.len() > 1 && is_wake_alias(&tokens[0]) {
        tokens.remove(0);
    }
    tokens
}

/// Applies the wake word gate. With `wake_id` active, a command is returned only when the phrase
/// starts with that wake word (after fillers/lead-ins) and the remaining words form a command.
pub fn parse_wake_phrase(input: &str, wake_id: &str) -> WakePhrase {
    let tokens = normalize(input);
    let Some(first) = tokens.first() else {
        return WakePhrase::NoWake;
    };
    let prefix_len = if let Some(wake) = wake_word(&wake_id.to_ascii_lowercase()) {
        if wake.aliases.contains(&first.as_str()) { 1 } else { return WakePhrase::NoWake; }
    } else {
        let prefix = normalize(wake_id);
        if prefix.is_empty() || !tokens.starts_with(&prefix) { return WakePhrase::NoWake; }
        prefix.len()
    };
    let mut rest = &tokens[prefix_len..];
    // Fillers and lead-ins between the wake word and the command are not part of the command.
    while let Some(first) = rest.first() {
        if LEAD_IN_TOKENS.contains(&first.as_str()) || is_wake_alias(first) {
            rest = &rest[1..];
        } else {
            break;
        }
    }
    if rest.is_empty() {
        return WakePhrase::WakeOnly;
    }
    match parse_tokens(rest) {
        Some(command) => WakePhrase::Command(command),
        None => WakePhrase::Unparsed,
    }
}

fn parse_tokens(tokens: &[String]) -> Option<VoiceCommand> {
    if tokens.is_empty() || tokens.iter().any(|t| NEGATION_TOKENS.contains(&t.as_str())) {
        return None;
    }
    parse_tokens_base(tokens).or_else(|| crate::phrasebook::lookup(tokens))
}

#[cfg(test)]
pub(crate) fn parse_command_base(input: &str) -> Option<VoiceCommand> {
    let tokens = normalize(input);
    if tokens.is_empty() {
        return None;
    }
    let tokens = strip_leading_wake(tokens);
    if tokens.is_empty() || tokens.iter().any(|t| NEGATION_TOKENS.contains(&t.as_str())) {
        return None;
    }
    parse_tokens_base(&tokens)
}

fn parse_tokens_base(tokens: &[String]) -> Option<VoiceCommand> {
    if tokens.is_empty() {
        return None;
    }
    parse_read_status(tokens)
        .or_else(|| parse_natural_alias(tokens))
        .or_else(|| parse_mute(tokens))
        .or_else(|| parse_preferences(tokens))
        .or_else(|| parse_display_style(tokens))
        .or_else(|| parse_theme(tokens))
        .or_else(|| parse_app_actions(tokens))
        .or_else(|| parse_hud(&tokens))
        .or_else(|| parse_scores(&tokens))
        .or_else(|| parse_stop_curve(&tokens))
        .or_else(|| parse_stop_led_show(&tokens))
        .or_else(|| parse_run_led_show(&tokens))
        .or_else(|| parse_set_palette(&tokens))
        .or_else(|| parse_auto_session_glow(&tokens))
        .or_else(|| parse_set_brightness(&tokens))
        .or_else(|| parse_brightness_up(&tokens))
        .or_else(|| parse_brightness_down(&tokens))
        .or_else(|| parse_led_speed_up(&tokens))
        .or_else(|| parse_led_speed_down(&tokens))
        .or_else(|| parse_lantern(&tokens))
        .or_else(|| parse_stop_session(&tokens))
        .or_else(|| parse_power(&tokens))
        .or_else(|| parse_sleep(&tokens))
        .or_else(|| parse_scan(&tokens))
        .or_else(|| parse_disconnect(&tokens))
        .or_else(|| parse_slot(&tokens))
        .or_else(|| parse_run_curve(&tokens))
        .or_else(|| parse_open_tab(&tokens))
        .or_else(|| parse_boost(&tokens))
        .or_else(|| parse_quick_alias(&tokens))
        .or_else(|| parse_set_temp(&tokens))
        .or_else(|| parse_add_temp(&tokens))
        .or_else(|| parse_set_time(&tokens))
        .or_else(|| parse_start_specified(&tokens))
        .or_else(|| parse_start_timed(&tokens))
        .or_else(|| parse_add_time(&tokens))
        .or_else(|| parse_start_session(&tokens))
}

// -------------------------------------------------------------------------------------------------
// Normalization
// -------------------------------------------------------------------------------------------------

fn tokenize(input: &str) -> Vec<String> {
    let lower = input.to_lowercase().replace('\u{00b0}', " degrees ");
    let chars: Vec<char> = lower.chars().collect();
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let prev = if i > 0 { Some(chars[i - 1]) } else { None };
        if c.is_alphanumeric() {
            cur.push(c);
        } else if c == '\'' || c == '\u{2019}' {
            // Drop apostrophes so "what's" becomes "whats" and "let's" becomes "lets".
        } else if c == '.' && next.is_some_and(|n| n.is_ascii_digit()) && cur.chars().last().is_none_or(|p| p.is_ascii_digit()) {
            cur.push('.');
        } else if c == ',' && next.is_some_and(|n| n.is_ascii_digit()) && cur.chars().last().is_some_and(|p| p.is_ascii_digit()) {
            // Thousands separator ("1,000"); drop it.
        } else if c == '-' && cur.is_empty() && next.is_some_and(|n| n.is_ascii_digit()) && prev.is_none_or(|p| !p.is_alphanumeric()) {
            cur.push('-');
        } else if c == '%' {
            // A percentage is a unit, not ignorable punctuation. Preserve it
            // for brightness and prevent accidental numeric physical commands.
            if !cur.is_empty() { tokens.push(std::mem::take(&mut cur)); }
            tokens.push("percent".into());
        } else if !cur.is_empty() {
            tokens.push(std::mem::take(&mut cur));
        }
        i += 1;
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn canonical_token(tok: &str) -> &str {
    match tok {
        "colour" => "color",
        "colours" => "colors",
        "centre" => "center",
        "centres" => "centers",
        "sesh" => "session",
        "seshes" => "sessions",
        "farenheit" | "farenheight" => "fahrenheit",
        "celcius" => "celsius",
        "batt" => "battery",
        "brighness" | "brightnes" => "brightness",
        "tempature" | "temprature" => "temperature",
        "chamber" | "atomizer" | "atty" | "rig" => "device",
        "ya" => "you",
        "yer" | "ur" => "your",
        "da" => "the",
        "dis" => "this",
        "dat" => "that",
        _ => tok,
    }
}

fn phrase_merge(rest: &[String]) -> Option<(Option<&'static str>, usize)> {
    let t = |i: usize| rest.get(i).map(String::as_str);
    let three = (t(0), t(1), t(2));
    let four = (t(0), t(1), t(2), t(3));
    let five = (t(0), t(1), t(2), t(3), t(4));
    match five {
        (Some("i"), Some("would"), Some("like"), Some("you"), Some("to"))
        | (Some("do"), Some("you"), Some("think"), Some("you"), Some("could"))
        | (Some("do"), Some("you"), Some("think"), Some("you"), Some("can"))
        | (Some("when"), Some("you"), Some("get"), Some("a"), Some("chance"))
        | (Some("as"), Some("soon"), Some("as"), Some("you"), Some("can"))
        | (Some("as"), Some("soon"), Some("as"), Some("you"), Some("could")) => {
            return Some((None, 5));
        }
        _ => {}
    }
    match four {
        (Some("i"), Some("would"), Some("like"), Some("to"))
        | (Some("i"), Some("want"), Some("you"), Some("to"))
        | (Some("i"), Some("need"), Some("you"), Some("to"))
        | (Some("id"), Some("like"), Some("you"), Some("to"))
        | (Some("do"), Some("me"), Some("a"), Some("favor" | "favour"))
        | (Some("i"), Some("am"), Some("going"), Some("to"))
        | (Some("we"), Some("are"), Some("going"), Some("to"))
        | (Some("i"), Some("have"), Some("got"), Some("to"))
        | (Some("if"), Some("you"), Some("dont"), Some("mind"))
        | (Some("if"), Some("you"), Some("would"), Some("please"))
        | (Some("if"), Some("you"), Some("could"), Some("please"))
        | (Some("as"), Some("soon"), Some("as"), Some("possible")) => {
            return Some((None, 4));
        }
        (Some("take"), Some("me"), Some("back"), Some("to"))
        | (Some("bring"), Some("me"), Some("back"), Some("to")) => {
            return Some((Some("open"), 4));
        }
        _ => {}
    }
    match three {
        (Some("heat"), Some("curve"), Some("studio")) => return Some((Some("curvestudio"), 3)),
        (Some("a"), Some("couple"), Some("of")) => return Some((Some("two"), 3)),
        (Some("a"), Some("few"), Some("of")) => return Some((Some("three"), 3)),
        (Some("take"), Some("me"), Some("to"))
        | (Some("take"), Some("us"), Some("to"))
        | (Some("bring"), Some("me"), Some("to"))
        | (Some("bring"), Some("us"), Some("to"))
        | (Some("go"), Some("back"), Some("to"))
        | (Some("go"), Some("over"), Some("to"))
        | (Some("switch"), Some("over"), Some("to")) => return Some((Some("open"), 3)),
        (Some("heads"), Some("up"), Some("display")) | (Some("head"), Some("up"), Some("display")) => {
            return Some((Some("hud"), 3));
        }
        (Some("dab"), Some("a"), Some("i")) => return Some((Some("dabai"), 3)),
        (Some("i"), Some("want"), Some("to"))
        | (Some("i"), Some("need"), Some("to"))
        | (Some("i"), Some("would"), Some("like"))
        | (Some("i"), Some("got"), Some("to"))
        | (Some("i"), Some("have"), Some("to"))
        | (Some("we"), Some("have"), Some("to"))
        | (Some("we"), Some("need"), Some("to"))
        | (Some("im"), Some("going"), Some("to"))
        | (Some("i"), Some("am"), Some("gonna"))
        | (Some("we"), Some("are"), Some("gonna"))
        | (Some("go"), Some("ahead"), Some("and"))
        | (Some("can"), Some("i"), Some("get"))
        | (Some("can"), Some("i"), Some("have"))
        | (Some("could"), Some("i"), Some("get"))
        | (Some("could"), Some("i"), Some("have"))
        | (Some("may"), Some("i"), Some("get"))
        | (Some("may"), Some("i"), Some("have"))
        | (Some("can"), Some("we"), Some("get"))
        | (Some("can"), Some("we"), Some("have"))
        | (Some("could"), Some("we"), Some("get"))
        | (Some("could"), Some("we"), Some("have"))
        | (Some("let"), Some("me"), Some("get"))
        | (Some("let"), Some("me"), Some("have"))
        | (Some("hurry"), Some("up"), Some("and"))
        | (Some("all"), Some("of"), Some("you"))
        | (Some("if"), Some("you"), Some("can"))
        | (Some("if"), Some("you"), Some("could"))
        | (Some("if"), Some("you"), Some("would"))
        | (Some("when"), Some("you"), Some("can"))
        | (Some("when"), Some("you"), Some("could")) => {
            return Some((None, 3));
        }
        _ => {}
    }
    match (t(0), t(1)) {
        (Some("dab"), Some("ai")) => Some((Some("dabai"), 2)),
        (Some("a"), Some("couple")) | (Some("couple"), Some("of")) => Some((Some("two"), 2)),
        (Some("a"), Some("few")) => Some((Some("three"), 2)),
        (Some("go"), Some("to")) | (Some("switch"), Some("to")) | (Some("navigate"), Some("to")) | (Some("jump"), Some("to"))
        | (Some("back"), Some("to")) | (Some("return"), Some("to")) => {
            Some((Some("open"), 2))
        }
        (Some("pull"), Some("up")) | (Some("bring"), Some("up")) | (Some("pop"), Some("up")) | (Some("pop"), Some("open")) | (Some("open"), Some("up")) => {
            Some((Some("open"), 2))
        }
        (Some("shut"), Some("down")) => Some((Some("shutdown"), 2)),
        (Some("un"), Some("mute")) => Some((Some("unmute"), 2)),
        (Some("re"), Some("scan")) => Some((Some("rescan"), 2)),
        (Some("per"), Some("cent")) => Some((Some("percent"), 2)),
        (Some("night"), Some("light")) | (Some("night"), Some("lights")) => Some((Some("nightlight"), 2)),
        (Some("nighty"), Some("night")) => Some((Some("goodnight"), 2)),
        (Some("northern"), Some("lights")) => Some((Some("aurora"), 2)),
        (Some("aurora"), Some("borealis")) => Some((Some("aurora"), 2)),
        (Some("camp"), Some("fire")) | (Some("camp"), Some("fires")) => Some((Some("campfire"), 2)),
        (Some("water"), Some("fall")) | (Some("water"), Some("falls")) => Some((Some("waterfall"), 2)),
        (Some("fire"), Some("works")) | (Some("fire"), Some("work")) => Some((Some("fireworks"), 2)),
        (Some("shooting"), Some("star")) | (Some("shooting"), Some("stars")) => Some((Some("meteor"), 2)),
        (Some("color"), Some("palette")) | (Some("colour"), Some("palette"))
        | (Some("color"), Some("scheme")) | (Some("colors"), Some("scheme")) => Some((Some("palette"), 2)),
        (Some("control"), Some("deck")) => Some((Some("dashboard"), 2)),
        (Some("flash"), Some("profiles")) => Some((Some("profiles"), 2)),
        (Some("mood"), Some("lights")) => Some((Some("lantern"), 2)),
        (Some("curve"), Some("studio")) => Some((Some("curvestudio"), 2)),
        (Some("session"), Some("history")) => Some((Some("sessions"), 2)),
        (Some("good"), Some("night")) | (Some("night"), Some("night")) => Some((Some("goodnight"), 2)),
        (Some("dew"), Some("point")) | (Some("due"), Some("point")) | (Some("do"), Some("point")) => Some((Some("Puffco"), 2)),
        (Some("puff"), Some("co")) | (Some("puff"), Some("coo")) => Some((Some("puffco"), 2)),
        (Some("car"), Some("ta")) | (Some("car"), Some("tah")) => Some((Some("carta"), 2)),
        (Some("can"), Some("you"))
        | (Some("could"), Some("you"))
        | (Some("would"), Some("you"))
        | (Some("will"), Some("you"))
        | (Some("do"), Some("you"))
        | (Some("let"), Some("us"))
        | (Some("i"), Some("wanna"))
        | (Some("i"), Some("want"))
        | (Some("i"), Some("need"))
        | (Some("id"), Some("like"))
        | (Some("i"), Some("gotta"))
        | (Some("i"), Some("am"))
        | (Some("im"), Some("gonna"))
        | (Some("we"), Some("gonna"))
        | (Some("for"), Some("me"))
        | (Some("for"), Some("us"))
        | (Some("a"), Some("lot"))
        | (Some("a"), Some("bunch"))
        | (Some("thank"), Some("you"))
        | (Some("you"), Some("all"))
        | (Some("you"), Some("guys"))
        | (Some("if"), Some("possible"))
        | (Some("kind"), Some("of"))
        | (Some("sort"), Some("of"))
        | (Some("right"), Some("away"))
        | (Some("right"), Some("now"))
        | (Some("straight"), Some("away"))
        | (Some("come"), Some("on"))
        | (Some("all"), Some("right"))
        | (Some("you"), Some("know"))
        | (Some("i"), Some("guess"))
        | (Some("i"), Some("think"))
        | (Some("or"), Some("something"))
        | (Some("or"), Some("whatever")) => Some((None, 2)),
        (Some("in"), Some("to")) => Some((Some("into"), 2)),
        (Some("do"), Some("not")) => Some((Some("dont"), 2)),
        (Some("does"), Some("not")) => Some((Some("doesnt"), 2)),
        (Some("did"), Some("not")) => Some((Some("didnt"), 2)),
        (Some("can"), Some("not")) => Some((Some("cant"), 2)),
        (Some("will"), Some("not")) => Some((Some("wont"), 2)),
        (Some("would"), Some("not")) => Some((Some("wouldnt"), 2)),
        (Some("should"), Some("not")) => Some((Some("shouldnt"), 2)),
        (Some("could"), Some("not")) => Some((Some("couldnt"), 2)),
        (Some("is"), Some("not")) => Some((Some("isnt"), 2)),
        (Some("are"), Some("not")) => Some((Some("arent"), 2)),
        (Some("was"), Some("not")) => Some((Some("wasnt"), 2)),
        (Some("were"), Some("not")) => Some((Some("werent"), 2)),
        (Some("have"), Some("not")) => Some((Some("havent"), 2)),
        (Some("has"), Some("not")) => Some((Some("hasnt"), 2)),
        (Some("had"), Some("not")) => Some((Some("hadnt"), 2)),
        (Some("must"), Some("not")) => Some((Some("mustnt"), 2)),
        (Some("need"), Some("not")) => Some((Some("neednt"), 2)),
        (Some("might"), Some("not")) => Some((Some("mightnt"), 2)),
        _ => None,
    }
}

pub(crate) fn normalize(input: &str) -> Vec<String> {
    let raw: Vec<String> = tokenize(input)
        .into_iter()
        .map(|token| canonical_token(&token).to_string())
        .collect();
    let mut merged: Vec<String> = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        match phrase_merge(&raw[i..]) {
            Some((replacement, consumed)) => {
                if let Some(r) = replacement {
                    merged.push(r.to_string());
                }
                i += consumed;
            }
            None => {
                merged.push(raw[i].clone());
                i += 1;
            }
        }
    }
    merged.retain(|t| !FILLER_TOKENS.contains(&t.as_str()));
    while merged.len() > 1 {
        let first = merged[0].as_str();
        if LEAD_IN_TOKENS.contains(&first) {
            merged.remove(0);
        } else {
            break;
        }
    }
    merged
}

// -------------------------------------------------------------------------------------------------
// Shared helpers
// -------------------------------------------------------------------------------------------------

fn any(s: &[String], words: &[&str]) -> bool {
    s.iter().any(|t| words.contains(&t.as_str()))
}

fn all_in(s: &[String], allowed: &[&str]) -> bool {
    s.iter().all(|t| allowed.contains(&t.as_str()))
}

// -------------------------------------------------------------------------------------------------
// Number parsing
// -------------------------------------------------------------------------------------------------

fn small_word(tok: &str) -> Option<f64> {
    Some(match tok {
        "zero" => 0.0,
        "one" => 1.0,
        "two" => 2.0,
        "three" => 3.0,
        "four" => 4.0,
        "five" => 5.0,
        "six" => 6.0,
        "seven" => 7.0,
        "eight" => 8.0,
        "nine" => 9.0,
        "ten" => 10.0,
        "eleven" => 11.0,
        "twelve" => 12.0,
        "thirteen" => 13.0,
        "fourteen" => 14.0,
        "fifteen" => 15.0,
        "sixteen" => 16.0,
        "seventeen" => 17.0,
        "eighteen" => 18.0,
        "nineteen" => 19.0,
        _ => return None,
    })
}

fn tens_word(tok: &str) -> Option<f64> {
    Some(match tok {
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        "seventy" => 70.0,
        "eighty" => 80.0,
        "ninety" => 90.0,
        _ => return None,
    })
}

fn decimal_digit(tok: &str) -> Option<f64> {
    match tok {
        "zero" | "oh" | "0" => Some(0.0),
        "one" | "1" => Some(1.0),
        "two" | "2" => Some(2.0),
        "three" | "3" => Some(3.0),
        "four" | "4" => Some(4.0),
        "five" | "5" => Some(5.0),
        "six" | "6" => Some(6.0),
        "seven" | "7" => Some(7.0),
        "eight" | "8" => Some(8.0),
        "nine" | "9" => Some(9.0),
        _ => None,
    }
}

fn parse_number_literal(tok: &str) -> Option<f64> {
    let body = tok.strip_prefix('-').unwrap_or(tok);
    if body.is_empty() || !body.chars().all(|c| c.is_ascii_digit() || c == '.') || !body.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    tok.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Scans one numeric expression starting at `start`. Returns the value and the index after it.
fn scan_number(tokens: &[String], start: usize) -> Option<(f64, usize)> {
    let mut i = start;
    let sign = if matches!(tokens.get(i).map(String::as_str), Some("minus" | "negative")) {
        i += 1;
        // One explicit sign only; avoid recursive scanning and reject double
        // signs rather than converting them into a different positive value.
        if tokens.get(i).is_some_and(|tok| tok.starts_with('-') || matches!(tok.as_str(), "minus" | "negative")) {
            return None;
        }
        -1.0
    } else { 1.0 };

    let mut total = 0.0f64;
    let mut chunk = 0.0f64;
    let mut saw = false;
    let mut unit_set = false;
    let mut tens_set = false;
    let mut hundred_set = false;

    while let Some(tok) = tokens.get(i).map(String::as_str) {
        if let Some(v) = parse_number_literal(tok) {
            if saw {
                break;
            }
            chunk = v;
            saw = true;
            i += 1;
            break;
        }
        if tok == "and" && saw {
            let n1 = tokens.get(i + 1).map(String::as_str);
            let n2 = tokens.get(i + 2).map(String::as_str);
            if matches!(n1, Some("a") | Some("an")) && matches!(n2, Some("half") | Some("quarter")) {
                chunk += if n2 == Some("half") { 0.5 } else { 0.25 };
                i += 3;
                break;
            }
            let joins = n1
                .is_some_and(|n| small_word(n).is_some() || tens_word(n).is_some() || matches!(n, "hundred" | "thousand" | "a" | "an" | "half" | "quarter"));
            if joins {
                i += 1;
                continue;
            }
            break;
        }
        if tok == "a" || tok == "an" {
            match tokens.get(i + 1).map(String::as_str) {
                Some("hundred") | Some("thousand") => {
                    if chunk != 0.0 || unit_set || tens_set || hundred_set {
                        break;
                    }
                    chunk = 1.0;
                    saw = true;
                    unit_set = true;
                    i += 1;
                    continue;
                }
                Some(word @ ("half" | "quarter")) => {
                    if saw || chunk != 0.0 {
                        break;
                    }
                    chunk += if word == "half" { 0.5 } else { 0.25 };
                    saw = true;
                    i += 2;
                    continue;
                }
                _ => break,
            }
        }
        if let Some(v) = small_word(tok) {
            if unit_set {
                break;
            }
            chunk += v;
            saw = true;
            unit_set = true;
            i += 1;
            continue;
        }
        if let Some(v) = tens_word(tok) {
            if tens_set || unit_set {
                break;
            }
            chunk += v;
            saw = true;
            tens_set = true;
            i += 1;
            continue;
        }
        if tok == "hundred" {
            if hundred_set {
                break;
            }
            if chunk == 0.0 {
                chunk = 1.0;
            }
            chunk *= 100.0;
            saw = true;
            hundred_set = true;
            tens_set = false;
            unit_set = false;
            i += 1;
            continue;
        }
        if tok == "thousand" {
            let v = if chunk == 0.0 { 1.0 } else { chunk };
            total += v * 1000.0;
            chunk = 0.0;
            saw = true;
            hundred_set = false;
            tens_set = false;
            unit_set = false;
            i += 1;
            continue;
        }
        if tok == "half" || tok == "quarter" {
            let v = if tok == "half" { 0.5 } else { 0.25 };
            if !saw {
                chunk += v;
                saw = true;
                i += 1;
            } else if total == 0.0 && !hundred_set && !tens_set && !unit_set && chunk > 0.0 {
                chunk += v;
                i += 1;
            }
            break;
        }
        if tok == "point" || tok == "dot" {
            let mut j = i + 1;
            let mut scale = 0.1;
            let mut frac = 0.0;
            let mut digits = 0;
            while let Some(d) = tokens.get(j).and_then(|t| decimal_digit(t)) {
                frac += d * scale;
                scale *= 0.1;
                digits += 1;
                j += 1;
            }
            if digits == 0 {
                break;
            }
            chunk += frac;
            saw = true;
            i = j;
            break;
        }
        break;
    }

    if !saw {
        return None;
    }
    let value = sign * (total + chunk);
    value.is_finite().then_some((value, i))
}

fn find_number(tokens: &[String]) -> Option<(f64, usize, usize)> {
    (0..tokens.len()).find_map(|i| scan_number(tokens, i).map(|(v, end)| (v, i, end)))
}

// -------------------------------------------------------------------------------------------------
// Time quantities
// -------------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum TimeUnit {
    Second,
    Minute,
    Hour,
}

impl TimeUnit {
    fn from_token(tok: &str) -> Option<Self> {
        match tok {
            "second" | "seconds" | "sec" | "secs" => Some(Self::Second),
            "minute" | "minutes" | "min" | "mins" => Some(Self::Minute),
            "hour" | "hours" | "hr" | "hrs" => Some(Self::Hour),
            _ => None,
        }
    }

    fn seconds(self) -> f64 {
        match self {
            Self::Second => 1.0,
            Self::Minute => 60.0,
            Self::Hour => 3600.0,
        }
    }
}

fn is_time_unit(tok: &str) -> bool {
    TIME_UNIT_WORDS.contains(&tok)
}

/// Scans compound durations such as "1 minute 30 seconds", "half a minute", "a minute and a half".
/// Returns (seconds, index after duration, whether any component had a unit).
fn scan_duration(tokens: &[String], start: usize, allow_unitless: bool) -> Option<(f64, usize, bool)> {
    let mut i = start;
    let mut secs = 0.0;
    let mut any = false;
    let mut had_unit = false;
    while let Some(tok) = tokens.get(i).map(String::as_str) {
        if tok == "and" && any {
            if scan_number(tokens, i + 1).is_some() {
                i += 1;
                continue;
            }
            break;
        }
        let (value, mut j) = if let Some((v, next)) = scan_number(tokens, i) {
            let mut after = next;
            // "half a minute": skip the article between value and unit.
            if matches!(tokens.get(after).map(String::as_str), Some("a") | Some("an"))
                && tokens.get(after + 1).and_then(|t| TimeUnit::from_token(t)).is_some()
            {
                after += 1;
            }
            // "one more minute" / "30 extra seconds": keep the intensifier inside the quantity.
            if matches!(tokens.get(after).map(String::as_str), Some("more") | Some("extra"))
                && tokens.get(after + 1).and_then(|t| TimeUnit::from_token(t)).is_some()
            {
                after += 1;
            }
            (v, after)
        } else if matches!(tok, "a" | "an" | "another") {
            match tokens.get(i + 1).and_then(|t| TimeUnit::from_token(t)) {
                Some(_) => (1.0, i + 1),
                None => break,
            }
        } else {
            break;
        };
        if let Some(unit) = tokens.get(j).and_then(|t| TimeUnit::from_token(t)) {
            secs += value * unit.seconds();
            had_unit = true;
            any = true;
            j += 1;
            // "a minute and a half" / "an hour and a half"
            if tokens.get(j).map(String::as_str) == Some("and")
                && matches!(tokens.get(j + 1).map(String::as_str), Some("a") | Some("an"))
                && tokens.get(j + 2).map(String::as_str) == Some("half")
            {
                secs += unit.seconds() * 0.5;
                j += 3;
            }
            i = j;
            continue;
        }
        if allow_unitless && !any {
            secs += value;
            any = true;
            i = j;
        }
        break;
    }
    if any {
        Some((secs, i, had_unit))
    } else {
        None
    }
}

fn find_duration(tokens: &[String]) -> Option<(f64, usize, usize, bool)> {
    for i in 0..tokens.len() {
        if let Some((secs, end, true)) = scan_duration(tokens, i, false) {
            return Some((secs, i, end, true));
        }
    }
    for i in 0..tokens.len() {
        if let Some((secs, end, had_unit)) = scan_duration(tokens, i, true) {
            return Some((secs, i, end, had_unit));
        }
    }
    None
}

// -------------------------------------------------------------------------------------------------
// Matchers (checked in parse_command order)
// -------------------------------------------------------------------------------------------------

/// Exact complete read-only utterances: never extract an operation from
/// conversational text, and do not treat multiple unrelated nouns as a query.
fn parse_read_status(s: &[String]) -> Option<VoiceCommand> {
    let text = s.join(" ");
    let query = match text.as_str() {
        "what was my best session this week" | "best session this week" | "my best score this week" | "what was my best score this week" => VoiceStatusQuery::WeekBest,
        "what profile was that" | "which profile was that" | "what profile was it" => VoiceStatusQuery::PreviousProfile,
        "last score" | "what was my last score" | "how did i do" => VoiceStatusQuery::LatestScore,
        "battery" | "battery status" | "battery level" | "check battery" | "check the battery" | "show battery" | "show battery level" | "show my battery" | "whats the battery" | "whats my battery" | "whats my battery level" | "what is my battery level" | "what is the battery level" | "how much battery is left" | "how much battery do i have" | "how much charge is left" | "how much battery left" | "how charged is it" | "hows my battery" | "how much juice do i have left" | "how much charge do i have" | "how much battery have i got" | "is my battery low" => VoiceStatusQuery::Battery,
        "how about my temperature" | "what about my temperature" | "temperature" | "current temperature" | "current temp" | "check temperature" | "check the temperature" | "whats the temp" | "whats the temperature" | "what is the temperature" | "what is the current temperature" | "whats my temperature" | "show current temperature" | "show temperature" | "how hot is it" | "how hot is my device" | "how hot is the chamber" | "how hot is the device" | "how hot is my rig" | "how hot is my atomizer" | "hows the temperature" | "whats the chamber temperature" | "whats the device temperature" | "whats my current temp" | "whats the temp right now" | "is the chamber hot" | "is my device hot" | "how hot am i running" => VoiceStatusQuery::Temperature,
        "session status" | "check session" | "check my session" | "show session status" | "how much time is left" | "how much time left" | "time remaining" | "session time left" | "whats the session status" | "is my session running" | "is my sesh running" | "is the session running" | "is it heating" | "am i still heating" | "how much longer on my sesh" | "how much longer on my session" | "how much longer is my session" | "how much longer is my sesh" | "is my dab done" | "hows my sesh going" | "is the session done" => VoiceStatusQuery::Session,
        "device status" | "connection status" | "check device" | "check connection" | "show device status" | "is my device connected" | "is the device connected" | "am i connected" | "what device am i connected to" | "which device is connected" | "whats connected" | "which device am i using" | "which device am i connected to" | "whats my connected device" | "hows the connection" | "is it still connected" => VoiceStatusQuery::Device,
        "active profile" | "current profile" | "selected profile" | "check active profile" | "show current profile" | "show active profile" | "what profile am i on" | "what profile is active" | "which profile is active" | "whats my profile" | "whats my active profile" | "what slot am i on" | "which slot is selected" | "which profile am i using" | "whats my current profile" | "which preset am i on" | "what active profile do i have" => VoiceStatusQuery::Profile,
        "what theme is this" | "what theme am i using" | "what theme am i on" | "current theme" | "active theme" | "which theme is active" | "whats my theme" | "whats the theme" | "show current theme" | "which theme am i using" | "which theme am i on" | "theme" => VoiceStatusQuery::Theme,
        _ => return parse_status_flexible(s),
    };
    Some(VoiceCommand::ReadStatus(query))
}

/// Word-set status questions that preserve the read-only surface while
/// accepting many more phrasings than the exact alias lists above. Every
/// token must belong to the family, so unrelated sentences stay ignored.
fn parse_status_flexible(s: &[String]) -> Option<VoiceCommand> {
    let all = |words: &[&str]| s.iter().all(|t| words.contains(&t.as_str()));
    let has = |words: &[&str]| s.iter().any(|t| words.contains(&t.as_str()));
    const BATTERY: &[&str] = &[
        "battery", "charge", "juice", "power", "left", "remaining", "remains", "percent", "percentage",
        "level", "status", "how", "much", "many", "what", "whats", "hows", "is", "are", "my", "the",
        "a", "an", "it", "device", "dab", "puffco", "carta", "rig", "check", "show", "tell", "give",
        "me", "us", "gimme", "do", "i", "we", "have", "got", "has", "currently", "current", "right", "now", "low",
        "full", "good", "on", "of", "still", "plenty", "enough", "about", "at", "read", "reading",
    ];
    if all(BATTERY)
        && (has(&["battery"]) || (has(&["charge", "juice"]) && has(&["left", "remaining", "remaining", "level", "percent", "percentage", "status"])) || (has(&["power"]) && has(&["left", "remaining"])))
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::Battery));
    }
    const TEMPERATURE: &[&str] = &[
        "temperature", "temp", "heat", "heater", "hot", "warm", "warmth", "cool", "cooler", "cold",
        "chamber", "device", "rig", "atomizer", "dab", "it", "this", "that", "my", "the", "a", "an",
        "is", "are", "what", "whats", "hows", "how", "much", "currently", "current", "right", "now",
        "check", "show", "tell", "give", "me", "status", "reading", "read", "degrees", "degree",
        "f", "c", "fahrenheit", "celsius", "centigrade", "level", "at", "of", "too", "still",
        "running", "getting", "up", "on", "for",
    ];
    if all(TEMPERATURE)
        && has(&["temperature", "temp", "heat", "heater", "hot", "warm", "warmth", "cool", "cooler", "cold", "degrees"])
        && has(&["is", "are", "what", "whats", "how", "hows", "check", "show", "tell", "give", "me", "status", "reading", "read", "current", "currently", "running", "getting", "still"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::Temperature));
    }
    const SESSION: &[&str] = &[
        "session", "dab", "dabs", "heat", "heating", "heater", "it", "this", "that", "my",
        "the", "a", "an", "is", "are", "what", "whats", "hows", "how", "much", "many", "long", "longer", "left",
        "remaining", "remains", "time", "timer", "status", "going", "done", "running", "still", "check",
        "show", "tell", "give", "me", "current", "currently", "now", "on", "track", "progress", "complete",
        "completed", "finished", "finish", "started", "elapsed", "duration", "countdown", "clock",
        "minutes", "minute", "seconds", "second", "half", "way", "through", "over", "about", "at", "am",
        "i", "we", "do", "have", "got", "any", "yet", "cooking", "toast",
    ];
    if all(SESSION)
        && (has(&["session", "dab", "dabs", "heat", "heating", "heater"])
            || (has(&["time", "timer", "countdown", "clock"]) && has(&["left", "remaining", "longer", "status", "on", "running", "elapsed", "duration", "done", "finished", "going", "started", "progress", "track", "complete", "completed", "over", "about", "at"])))
        && has(&["is", "are", "am", "what", "whats", "hows", "how", "status", "left", "remaining", "remains", "longer", "long", "going", "progress", "still", "running", "done", "complete", "completed", "finished", "elapsed", "duration", "current", "currently", "track", "countdown", "time", "any", "yet", "over", "about"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::Session));
    }
    const DEVICE: &[&str] = &[
        "device", "devices", "connection", "connect", "connected", "connecting", "bluetooth", "bt",
        "link", "linked", "pair", "paired", "pairing", "status", "is", "are", "am", "i", "we", "it",
        "my", "the", "a", "an", "what", "whats", "which", "hows", "how", "check", "show", "tell",
        "give", "me", "currently", "current", "now", "still", "to", "using", "use", "on", "up",
        "running", "active", "online", "available", "ready", "good", "strong", "weak", "dropped",
        "lost", "disconnected", "attached", "selected", "bound", "puffco", "carta", "dab", "rig",
    ];
    if all(DEVICE)
        && has(&["device", "devices", "connection", "connect", "connected", "connecting", "bluetooth", "bt", "link", "linked", "pair", "paired", "pairing", "online", "disconnected", "attached", "bound"])
        && has(&["is", "are", "am", "what", "whats", "which", "hows", "how", "check", "show", "tell", "give", "me", "status", "current", "currently", "still", "connected", "using", "use", "online", "ready"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::Device));
    }
    const PROFILE: &[&str] = &[
        "profile", "slot", "preset", "active", "current", "selected", "selection", "what", "whats", "which",
        "is", "are", "am", "i", "we", "on", "using", "use", "have", "got", "do", "the", "my", "a", "an",
        "now", "currently", "status", "me", "running", "loaded", "chosen", "in", "at",
    ];
    if all(PROFILE)
        && has(&["profile", "slot", "preset"])
        && has(&["what", "whats", "which", "is", "are", "am", "status", "current", "currently", "running", "selected", "active", "using", "use", "loaded", "chosen"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::Profile));
    }
    const WEEK_BEST: &[&str] = &[
        "what", "whats", "was", "is", "my", "the", "this", "week", "weeks", "best", "top", "highest",
        "greatest", "session", "sessions", "score", "scores", "dab", "dabs", "result", "results", "run",
        "runs", "of", "in", "for", "from", "so", "far", "did", "do", "have", "had", "i", "show", "tell",
        "give", "me", "check", "current", "last", "seven", "days", "on",
    ];
    if all(WEEK_BEST)
        && has(&["week", "weeks"])
        && has(&["best", "top", "highest", "greatest"])
        && has(&["session", "sessions", "score", "scores", "dab", "dabs", "result", "results", "run", "runs"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::WeekBest));
    }
    const PREVIOUS_PROFILE: &[&str] = &[
        "what", "whats", "which", "was", "is", "that", "this", "the", "a", "an", "profile", "slot", "preset",
        "one", "just", "used", "using", "running", "ran", "last", "previous", "prior", "before", "on", "i",
        "did", "do", "have", "had", "show", "tell", "give", "me", "check",
    ];
    if all(PREVIOUS_PROFILE)
        && has(&["profile", "slot", "preset"])
        && has(&["last", "previous", "prior", "before", "that", "just", "was"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::PreviousProfile));
    }
    const LATEST_SCORE: &[&str] = &[
        "what", "whats", "was", "is", "my", "the", "last", "latest", "recent", "score", "scores", "result",
        "results", "session", "dab", "run", "did", "do", "have", "i", "get", "got", "how", "tell",
        "give", "me", "check", "in", "on", "from", "that", "this", "just", "previous", "prior", "went",
        "go", "scored", "rate", "rating", "well", "session",
    ];
    if all(LATEST_SCORE)
        && has(&["score", "scores", "result", "results", "session", "dab", "run", "rating", "scored"])
        && has(&["last", "latest", "recent", "how", "did", "just", "previous", "prior", "that", "went", "scored"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::LatestScore));
    }
    const THEME_Q: &[&str] = &[
        "what", "whats", "which", "is", "am", "i", "using", "on", "current", "active", "theme", "themes",
        "appearance", "color", "scheme", "my", "the", "a", "an", "now", "currently", "show", "tell", "me",
        "check", "right",
    ];
    if all(THEME_Q)
        && has(&["theme", "themes", "appearance"])
        && has(&["what", "whats", "which", "is", "current", "active", "using", "tell", "check", "am"])
    {
        return Some(VoiceCommand::ReadStatus(VoiceStatusQuery::Theme));
    }
    None
}

fn theme_id(words: &[String]) -> Option<&'static str> {
    Some(match words.join(" ").as_str() {
        "aurora" | "dewpoint aurora" | "default" | "signature" | "lime" | "cool ink" => "aurora",
        "nord" | "nordic" | "nordic frost" | "frost" | "glacial" => "nord",
        "tokyo" | "tokyo night" | "tokyo-night" | "indigo" | "indigo city" | "after rain" => "tokyo-night",
        "mocha" | "mocha dream" | "catppuccin" | "pastel" | "pastels" | "pastel dream" => "mocha",
        "dracula" | "night ritual" | "violet" | "violet mint" => "dracula",
        "solarized" | "solarized deep" | "solar" | "petrol" | "amber" | "petrol glass" => "solarized",
        "gruvbox" | "retro ember" | "retro" | "vintage" | "vintage warm" => "gruvbox",
        "oceanic" | "oceanic glass" | "midnight teal" | "teal" | "material" => "oceanic",
        "graphite" | "monochrome" | "monochromatic" | "grey" | "gray" | "graphite glass" => "graphite",
        "rose" | "rose quartz" | "quartz" | "dusty rose" | "pink" => "rose",
        "forest" | "forest mist" | "forest green" | "botanical" | "sage" => "forest",
        "ember" | "ember glass" | "copper" | "burnished copper" | "honey" => "ember",
        "vaporwave" | "neon" | "synthwave" | "cyberpunk" | "digital cyan" => "vaporwave",
        "lavender" | "lavender haze" | "lilac" | "moonlight" | "soft lilac" => "lavender",
        "sapphire" | "blue" | "electric blue" | "icy blue" | "icy cyan" => "sapphire",
        "jade" | "jade and gold" | "jade gold" | "jade & gold" | "gold" | "polished jade" => "jade",
        _ => return None,
    })
}

/// Theme switching stays local and reversible. Ambiguous filler like "open the
/// theme page" falls through to OpenTab; only a known theme name is selected.
fn parse_theme(s: &[String]) -> Option<VoiceCommand> {
    let has_theme_word = any(s, &["theme", "themes", "appearance", "look"]);
    if !has_theme_word {
        return None;
    }
    if any(s, &["default", "reset", "restore", "original", "signature"]) {
        return Some(VoiceCommand::SetTheme("aurora".into()));
    }
    if any(s, &["previous", "prev", "prior", "last", "earlier", "back", "backward", "backwards"]) {
        return Some(VoiceCommand::PreviousTheme);
    }
    if any(s, &["next", "cycle", "forward"]) {
        return Some(VoiceCommand::NextTheme);
    }
    const VERBS: &[&str] = &[
        "set", "change", "switch", "use", "make", "turn", "put", "activate", "enable", "apply", "flip",
        "pick", "select", "open", "go", "try", "give",
    ];
    const CONNECTORS: &[&str] = &[
        "theme", "themes", "appearance", "look", "to", "into", "for", "as", "the", "a", "an", "my", "it",
        "this", "that", "on", "over", "color", "colors", "scheme", "mode", "new",
    ];
    let mut words: Vec<String> = Vec::new();
    let mut has_verb = false;
    let mut changes = false;
    for t in s {
        let t = t.as_str();
        if matches!(t, "theme" | "themes" | "appearance" | "look") {
            continue;
        }
        if VERBS.contains(&t) {
            has_verb = true;
            if matches!(t, "change" | "switch" | "flip") {
                changes = true;
            }
            continue;
        }
        if CONNECTORS.contains(&t) {
            continue;
        }
        words.push(t.to_string());
    }
    if words.is_empty() {
        return (has_verb && changes).then_some(VoiceCommand::NextTheme);
    }
    theme_id(&words).map(|id| VoiceCommand::SetTheme(id.to_string()))
}

fn parse_preferences(s: &[String]) -> Option<VoiceCommand> {
    use AppPreference as P;
    let has = |w: &str| s.iter().any(|t| t == w);
    let any_word = |ws: &[&str]| s.iter().any(|t| ws.contains(&t.as_str()));
    const CONTROL: &[&str] = &[
        "set", "turn", "switch", "put", "make", "keep", "flip", "toggle", "change", "enable", "disable",
        "activate", "deactivate", "start", "stop", "show", "hide", "on", "off", "the", "a", "an", "my",
        "it", "this", "that", "me", "for", "to", "into", "mode", "right", "back", "up", "down", "be", "get",
        "with", "without", "currently", "active", "all", "please", "now", "just", "really", "use", "apply",
        "some", "say", "more", "less",
    ];
    const ON: &[&str] = &["on", "enable", "enabled", "activate", "start", "show", "increase", "more", "some"];
    const OFF: &[&str] = &["off", "disable", "disabled", "deactivate", "stop", "hide", "less", "decrease", "without"];
    const TOGGLE: &[&str] = &["toggle", "flip", "cycle", "switch", "change"];

    // Captions and subtitles are stored inverted: 0 means captions on.
    if any_word(&["caption", "captions", "subtitle", "subtitles"]) {
        const EXTRA: &[&str] = &["caption", "captions", "subtitle", "subtitles", "closed", "cc"];
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || EXTRA.contains(&t.as_str())) {
            return None;
        }
        let on = if any_word(ON) && !any_word(OFF) {
            Some(true)
        } else if any_word(OFF) && !any_word(ON) {
            Some(false)
        } else if any_word(ON) && any_word(OFF) {
            return None;
        } else {
            None
        };
        return Some(VoiceCommand::SetPreference { option: P::Captions, on });
    }

    if has("contrast") {
        const EXTRA: &[&str] = &[
            "contrast", "high", "low", "max", "maximum", "boost", "full", "stronger", "soft", "normal",
        ];
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || EXTRA.contains(&t.as_str())) {
            return None;
        }
        let toggle = any_word(TOGGLE) && !any_word(&["on", "off", "enable", "disable", "start", "stop"]);
        let on = if any_word(ON) && any_word(OFF) {
            return None;
        } else if any_word(ON) {
            Some(true)
        } else if any_word(OFF) {
            Some(false)
        } else if toggle {
            None
        } else if any_word(&["high", "stronger", "full", "max", "maximum", "boost"]) {
            Some(true)
        } else if any_word(&["low", "soft", "normal"]) {
            Some(false)
        } else {
            None
        };
        return Some(VoiceCommand::SetPreference { option: P::HighContrast, on });
    }

    let animation = any_word(&["animation", "animations", "animating", "transitions", "transition", "movement"]);
    let motion = has("motion") || has("moving");
    if animation || motion {
        const EXTRA: &[&str] = &[
            "motion", "moving", "reduce", "reduced", "reducing", "less", "animation", "animations",
            "animating", "transitions", "transition", "movement", "minimal", "minimum", "smooth", "more", "full",
        ];
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || EXTRA.contains(&t.as_str())) {
            return None;
        }
        let explicit_on = any_word(&["on", "enable", "enabled", "activate", "start"]);
        let explicit_off = any_word(&["off", "disable", "disabled", "deactivate", "stop"]);
        let toggle = any_word(TOGGLE) && !explicit_on && !explicit_off;
        if explicit_on && explicit_off {
            return None;
        }
        if animation && !motion {
            let on = if explicit_on {
                Some(false)
            } else if explicit_off || any_word(&["reduce", "reduced", "reducing", "less", "minimal", "minimum"]) {
                Some(true)
            } else {
                None
            };
            return Some(VoiceCommand::SetPreference { option: P::ReducedMotion, on });
        }
        let on = if has("reduced") || has("reduce") || has("reducing") {
            if explicit_on || any_word(&["more"]) {
                Some(true)
            } else if explicit_off || any_word(&["less"]) {
                Some(false)
            } else if toggle {
                None
            } else {
                Some(true)
            }
        } else if toggle {
            None
        } else if explicit_off || any_word(&["reduce", "less", "minimal", "minimum"]) {
            Some(true)
        } else if explicit_on || any_word(&["more", "smooth"]) {
            Some(false)
        } else {
            None
        };
        return Some(VoiceCommand::SetPreference { option: P::ReducedMotion, on });
    }

    if any_word(&["hud", "overlay"])
        && any_word(&["large", "big", "bigger", "larger", "largest", "huge", "small", "smaller", "compact", "size", "shrink"])
    {
        const EXTRA: &[&str] = &[
            "hud", "overlay", "large", "big", "bigger", "larger", "largest", "huge", "small", "smaller",
            "compact", "size", "shrink", "normal", "default", "regular",
        ];
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || EXTRA.contains(&t.as_str())) {
            return None;
        }
        let explicit_on = any_word(&["on", "enable", "enabled", "activate", "start", "show"]);
        let explicit_off = any_word(&["off", "disable", "disabled", "deactivate", "stop", "hide"]);
        let toggle = any_word(TOGGLE) && !explicit_on && !explicit_off;
        let on = if explicit_on && explicit_off {
            return None;
        } else if explicit_off {
            Some(false)
        } else if explicit_on {
            Some(true)
        } else if toggle {
            None
        } else if any_word(&["small", "smaller", "compact", "shrink", "normal", "default", "regular"]) {
            Some(false)
        } else if any_word(&["large", "big", "bigger", "larger", "largest", "huge"]) {
            Some(true)
        } else {
            None
        };
        return Some(VoiceCommand::SetPreference { option: P::LargeHud, on });
    }

    if any_word(&["ambient", "particles", "particle", "starfield"]) {
        const EXTRA: &[&str] = &["ambient", "particles", "particle", "starfield", "background", "bg", "effect", "animation", "animations", "stars"];
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || EXTRA.contains(&t.as_str())) {
            return None;
        }
        let on = if any_word(ON) && any_word(OFF) {
            return None;
        } else if any_word(ON) {
            Some(true)
        } else if any_word(OFF) {
            Some(false)
        } else {
            None
        };
        return Some(VoiceCommand::SetPreference { option: P::Ambient, on });
    }

    if any_word(&["humor", "humour", "jokes", "joke", "funny", "funnier", "serious", "laugh", "laughs", "laughing"]) {
        const EXTRA: &[&str] = &[
            "humor", "humour", "jokes", "joke", "funny", "funnier", "serious", "straight", "tell", "say",
            "laugh", "laughs", "laughing", "mode", "replies", "reply", "answers", "something", "anything",
        ];
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || EXTRA.contains(&t.as_str())) {
            return None;
        }
        let off = any_word(&["off", "disable", "disabled", "deactivate", "stop", "hide", "serious", "straight", "less", "without"]);
        let on = any_word(&["on", "enable", "enabled", "activate", "start", "show", "more", "funny", "funnier", "laugh", "laughs", "laughing"])
            || (has("tell") && any_word(&["joke", "jokes"]));
        if on && off {
            return None;
        }
        return Some(VoiceCommand::SetPreference { option: P::Humor, on: if off { Some(false) } else if on { Some(true) } else { None } });
    }
    None
}

fn parse_display_style(s: &[String]) -> Option<VoiceCommand> {
    let has = |w: &str| s.iter().any(|t| t == w);
    let any_word = |ws: &[&str]| s.iter().any(|t| ws.contains(&t.as_str()));
    const CONTROL: &[&str] = &[
        "set", "make", "change", "use", "put", "keep", "turn", "switch", "flip", "give", "choose", "pick",
        "reset", "restore", "default", "the", "a", "an", "my", "it", "to", "for", "of", "on", "off", "up",
        "down", "more", "less", "size", "style", "mode", "be", "length", "into",
    ];
    const TEXT_EXTRA: &[&str] = &[
        "text", "font", "type", "typography", "letters", "standard", "normal", "regular", "medium",
        "compact", "small", "smaller", "dense", "tight", "tiny", "large", "big", "bigger", "larger",
        "huge", "giant", "increase", "decrease", "bump",
    ];
    if any_word(&["text", "font", "type", "typography", "letters"]) {
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || TEXT_EXTRA.contains(&t.as_str())) {
            return None;
        }
        let value = if any_word(&["standard", "normal", "regular", "medium", "reset", "restore", "default"]) {
            0
        } else if any_word(&["compact", "small", "smaller", "dense", "tight", "tiny", "decrease"]) {
            1
        } else if any_word(&["large", "big", "bigger", "larger", "huge", "giant", "increase"]) {
            2
        } else {
            return None;
        };
        return Some(VoiceCommand::SetTextSize(value));
    }
    const REPLY_EXTRA: &[&str] = &[
        "reply", "replies", "answer", "answers", "response", "responses", "short", "shorter", "brief",
        "briefer", "concise", "terse", "quick", "normal", "standard", "regular", "medium", "detailed",
        "detail", "details", "long", "longer", "full", "verbose", "elaborate", "complete", "budget",
    ];
    let reply_trigger = any_word(&["reply", "replies", "answer", "answers", "response", "responses", "detail", "details", "verbose", "elaborate"])
        || (any_word(&["brief", "concise"]) && any_word(&["keep", "make", "be", "it"]));
    if reply_trigger {
        if !s.iter().all(|t| CONTROL.contains(&t.as_str()) || REPLY_EXTRA.contains(&t.as_str())) {
            return None;
        }
        let value = if any_word(&["normal", "standard", "regular", "medium", "reset", "restore", "default"]) {
            0
        } else if any_word(&["short", "shorter", "brief", "briefer", "concise", "terse", "quick"])
            || (has("less") && any_word(&["detail", "details", "detailed", "long", "longer", "full"]))
        {
            1
        } else if any_word(&["detailed", "detail", "details", "long", "longer", "full", "verbose", "elaborate", "complete", "more"]) {
            2
        } else {
            return None;
        };
        return Some(VoiceCommand::SetReplyLength(value));
    }
    None
}

fn parse_app_actions(s: &[String]) -> Option<VoiceCommand> {
    let has = |w: &str| s.iter().any(|t| t == w);
    let any_word = |ws: &[&str]| s.iter().any(|t| ws.contains(&t.as_str()));
    let all_in = |ws: &[&str]| s.iter().all(|t| ws.contains(&t.as_str()));
    if any_word(&["picker"]) && any_word(&["device", "devices", "connection"]) {
        return Some(VoiceCommand::OpenDevicePicker);
    }
    const PICKER_VERBS: &[&str] = &["choose", "pick", "select", "change", "switch", "connect", "manage"];
    const PICKER_ALLOWED: &[&str] = &[
        "device", "devices", "picker", "list", "choose", "pick", "select", "change", "switch", "connect",
        "manage", "another", "new", "different", "bluetooth", "open", "show", "the", "a", "an", "my", "to",
        "for", "me", "now", "pairing",
    ];
    if any_word(PICKER_VERBS) && any_word(&["device", "devices"]) && all_in(PICKER_ALLOWED) {
        return Some(VoiceCommand::OpenDevicePicker);
    }

    const HELP_ALLOWED: &[&str] = &[
        "help", "voice", "show", "give", "me", "list", "commands", "command", "shortcuts", "shortcut",
        "sheet", "keyboard", "keys", "what", "can", "i", "say", "the", "my", "available", "options",
        "quick", "guide", "how", "do", "use", "open", "view", "see", "check", "display", "all",
    ];
    let help_trigger = any_word(&["help", "shortcuts", "shortcut", "guide"])
        || (has("commands") && any_word(&["show", "list", "what", "voice", "available", "my"]))
        || (has("what") && any_word(&["say", "commands"]))
        || (has("keyboard") && has("shortcuts"));
    if help_trigger && all_in(HELP_ALLOWED) {
        return Some(VoiceCommand::ShowShortcuts);
    }

    const PALETTE_ALLOWED: &[&str] = &[
        "open", "show", "view", "launch", "command", "commands", "palette", "actions", "action",
        "search", "find", "the", "my", "a", "an", "menu", "popup", "dialog",
    ];
    if all_in(PALETTE_ALLOWED)
        && (any_word(&["actions", "action"])
            || (has("palette") && any_word(&["command", "commands"]))
            || (any_word(&["search", "find"]) && any_word(&["command", "commands", "palette"])))
    {
        return Some(VoiceCommand::OpenCommandPalette);
    }

    const DIALOG_ALLOWED: &[&str] = &[
        "close", "dismiss", "hide", "cancel", "exit", "get", "rid", "of", "the", "a", "this", "that", "my",
        "it", "now", "dialog", "dialogue", "popup", "modal", "prompt",
    ];
    if all_in(DIALOG_ALLOWED) && any_word(&["dialog", "dialogue", "popup", "modal"]) {
        return Some(VoiceCommand::CloseDialog);
    }

    const DAILY_ALLOWED: &[&str] = &[
        "show", "open", "view", "see", "check", "whats", "what", "how", "is", "the", "my", "today",
        "todays", "daily", "challenge", "progress", "status", "now", "on", "go", "to", "lets", "give",
        "me", "bring", "up",
    ];
    if (has("daily") && all_in(DAILY_ALLOWED))
        || ((has("challenges") || has("challenge")) && all_in(&["open","show","view","my","the","challenge","challenges","weekly","monthly"])) {
        return Some(VoiceCommand::ShowDailyChallenge);
    }

    const REPLAY_ALLOWED: &[&str] = &[
        "open", "show", "view", "see", "play", "replay", "load", "pull", "up", "the", "my", "a", "an",
        "last", "latest", "recent", "most", "session", "sessions", "dab", "dabs", "record", "recording",
        "history", "again", "it", "one", "that", "this", "for", "me",
    ];
    if (any_word(&["replay", "play"]) || any_word(&["open", "show", "view", "see", "load", "pull"]))
        && any_word(&["last", "latest", "recent"])
        && any_word(&["session", "sessions", "dab", "dabs", "replay", "record", "recording"])
        && all_in(REPLAY_ALLOWED)
    {
        return Some(VoiceCommand::OpenLastSession);
    }

    const HIST_WORDS: &[&str] = &["history", "sessions", "session", "dabs", "dab", "records", "record", "log", "logs"];
    const FILTER_ALLOWED: &[&str] = &[
        "show", "view", "open", "filter", "history", "to", "for", "from", "by", "the", "my", "all",
        "everything", "every", "session", "sessions", "dabs", "dab", "profile", "profiles", "preset",
        "presets", "curve", "curves", "records", "record", "only", "just", "me", "display", "list",
        "kind", "type", "logs", "log",
    ];
    if all_in(FILTER_ALLOWED) && any_word(HIST_WORDS) {
        let profile = any_word(&["profile", "profiles", "preset", "presets"]);
        let curve = any_word(&["curve", "curves"]);
        let all = any_word(&["all", "everything", "every"]);
        if profile && !curve && !all {
            return Some(VoiceCommand::FilterHistory(HistoryFilterVoice::Profiles));
        }
        if curve && !profile && !all {
            return Some(VoiceCommand::FilterHistory(HistoryFilterVoice::Curves));
        }
        if all && !profile && !curve {
            return Some(VoiceCommand::FilterHistory(HistoryFilterVoice::All));
        }
    }
    None
}

/// Natural, complete alternative utterances. This intentionally matches an
/// entire normalized phrase, not a keyword inside arbitrary conversation.
/// Device-affecting aliases retain their existing typed review route.
fn parse_natural_alias(s: &[String]) -> Option<VoiceCommand> {
    use VoiceCommand as V;
    let joined = s.join(" ");
    let tab = match joined.as_str() {
        "take me home" | "back to home" | "back to dashboard" | "back to the dashboard" | "show me the main screen" | "bring me back to the dashboard" | "let me see the dashboard" => Some("dashboard"),
        "let me see my profiles" | "show me my profiles" | "where are my profiles" | "bring me to my profiles" | "get me to the profiles" => Some("profiles"),
        "let me see my curves" | "show me my heat curves" | "where are my curves" | "bring me to the curvestudio" | "let me edit my curves" => Some("curves"),
        "show the light settings" | "show the mood lighting settings" | "let me see my lantern effects" | "where are my moodlights" => Some("lantern"),
        "let me see my sessions" | "show me my past sessions" | "show me my session history" | "where is my history" => Some("sessions"),
        "show me my progress" | "how am i doing on achievements" | "show me what ive unlocked" | "let me see my achievements" => Some("achievements"),
        "let me change my settings" | "where are the settings" | "bring me to settings" | "let me see the settings" => Some("settings"),
        "let me change the look" | "show me the theme settings" | "where are the themes" | "let me see my themes" => Some("appearance"),
        _ => None,
    };
    if let Some(tab) = tab { return Some(V::OpenTab(tab.into())); }
    Some(match joined.as_str() {
        "show the floating overlay" | "bring back the overlay" | "bring back the hud" | "let me see the hud" | "put the hud back on screen" => V::OpenHud,
        "get the overlay out of the way" | "get the hud out of the way" | "take the hud off the screen" | "take the overlay off the screen" | "hide the floating overlay" => V::CloseHud,
        "put the hud back in its default spot" | "put the overlay back where it was" | "restore the default hud position" => V::ResetHudPosition,
        "put the hud in the middle of the screen" | "center the floating overlay" => V::MoveHud(HudPosition::Center),
        "show me the live score" | "let me see my score" => V::ShowScores,
        "turn on the mood lighting" | "turn the leds on" | "turn on the leds" | "enable the led lights" => V::LanternOn,
        "turn off the mood lighting" | "turn the leds off" | "turn off the leds" | "disable the led lights" | "kill the led lights" => V::LanternOff,
        "make the mood lighting brighter" | "make the led lights a little brighter" | "give me brighter lights" => V::BrightnessUp,
        "make the mood lighting dimmer" | "take the brightness down a little" | "give me dimmer lights" => V::BrightnessDown,
        "speed the lights up a little" | "make the light animation go faster" => V::LedSpeedUp,
        "slow the lights down a little" | "make the light animation go slower" => V::LedSpeedDown,
        // Only a constrained exact complete prefix and one known effect name;
        // no arbitrary strings or vague "light it up" heater-like speech.
        _ => {
            let words = s.iter().map(String::as_str).collect::<Vec<_>>();
            return match words.as_slice() {
                ["make", "the", "lights", effect] | ["give", "me", effect, "lights"] |
                ["set", "the", "mood", "lighting", "to", effect] => lantern_effect(effect).map(|id| V::LanternSelect(id.into())),
                _ => None,
            };
        }
    })
}

fn parse_mute(s: &[String]) -> Option<VoiceCommand> {
    const UNMUTE: &[&str] = &[
        "unmute", "resume", "start", "back", "on", "turn", "switch", "flip", "bring", "wake", "up", "again",
        "now", "the", "my", "your", "it", "mic", "microphone", "voice", "listening", "input", "audio", "sound",
        "speaker", "yourself", "can", "hear", "me", "us",
    ];
    if all_in(s, UNMUTE) {
        let direct = any(s, &["unmute"]);
        let resume = any(s, &["resume", "start", "back", "wake"]) && any(s, &["listening", "voice", "mic", "microphone", "audio", "input", "sound", "yourself"]);
        let switch_on = any(s, &["on"]) && any(s, &["mic", "microphone", "voice", "listening", "input", "audio", "sound", "speaker", "yourself"]);
        let bring_back = any(s, &["bring", "turn", "switch", "flip"]) && any(s, &["back", "up"]) && any(s, &["voice", "mic", "microphone", "listening", "audio", "sound"]);
        if direct || resume || switch_on || bring_back {
            return Some(VoiceCommand::Unmute);
        }
    }
    const MUTE: &[&str] = &[
        "mute", "stop", "turn", "switch", "flip", "cut", "kill", "shut", "off", "be", "quiet", "silence", "silent",
        "hush", "shush", "zip", "it", "up", "the", "my", "your", "now", "mic", "microphone", "voice",
        "yourself", "listening", "input", "audio", "sound", "speaker", "speech", "hear", "talking", "mouth", "lips",
    ];
    if all_in(s, MUTE) {
        let direct = any(s, &["mute"]);
        let stop_listening = any(s, &["stop", "cut", "kill", "shut", "turn", "switch", "flip"])
            && any(s, &["listening", "voice", "mic", "microphone", "audio", "input", "sound", "speaker", "speech"]);
        let switch_off = any(s, &["off"]) && any(s, &["mic", "microphone", "voice", "listening", "input", "audio", "sound", "speaker"]);
        let quiet = (any(s, &["be"]) && any(s, &["quiet", "silent"])) || any(s, &["silence", "silent", "hush", "shush"]);
        let zip = (any(s, &["zip"]) && any(s, &["it", "up"])) || (any(s, &["shut", "hush"]) && any(s, &["up"]));
        if direct || stop_listening || switch_off || quiet || zip {
            return Some(VoiceCommand::Mute);
        }
    }
    None
}

fn parse_hud_position(s: &[String]) -> Option<HudPosition> {
    let top = any(s, &["top", "upper", "topmost"]);
    let bottom = any(s, &["bottom", "lower"]);
    let left = any(s, &["left"]);
    let right_in_middle = s.windows(4).any(|w| w[0] == "right" && w[1] == "in" && w[2] == "the" && matches!(w[3].as_str(), "middle" | "center"))
        || s.windows(4).any(|w| w[0] == "right" && w[1] == "in" && w[2] == "my" && matches!(w[3].as_str(), "middle" | "center"));
    let right = any(s, &["right"]) && !right_in_middle;
    let center = any(s, &["center", "middle", "mid"]);
    match (top, bottom, left, right, center) {
        (true, false, true, false, false) => Some(HudPosition::TopLeft),
        (true, false, false, true, false) => Some(HudPosition::TopRight),
        (false, true, true, false, false) => Some(HudPosition::BottomLeft),
        (false, true, false, true, false) => Some(HudPosition::BottomRight),
        (true, false, false, false, true) => Some(HudPosition::TopCenter),
        (false, true, false, false, true) => Some(HudPosition::BottomCenter),
        (false, false, true, false, true) => Some(HudPosition::MiddleLeft),
        (false, false, false, true, true) => Some(HudPosition::MiddleRight),
        (false, false, false, false, true) => Some(HudPosition::Center),
        _ => None,
    }
}

fn hud_direction(tok: &str) -> Option<(i32, i32)> {
    Some(match tok {
        "left" | "leftward" | "leftwards" => (-1, 0),
        "right" | "rightward" | "rightwards" => (1, 0),
        "up" | "upward" | "upwards" => (0, -1),
        "down" | "downward" | "downwards" => (0, 1),
        _ => return None,
    })
}

fn parse_hud_move(s: &[String]) -> Option<VoiceCommand> {
    if let Some(first) = s.first() {
        if matches!(first.as_str(), "reset" | "restore" | "recenter") {
            let mut rest = &s[1..];
            while rest.first().is_some_and(|w| matches!(w.as_str(), "the" | "my" | "default" | "floating")) {
                rest = &rest[1..];
            }
            if !matches!(rest.first().map(String::as_str), Some("hud" | "overlay" | "stats" | "statistics" | "panel" | "widget")) {
                return None;
            }
            rest = &rest[1..];
            return match rest {
                [] => Some(VoiceCommand::ResetHudPosition),
                [tail] if matches!(tail.as_str(), "position" | "placement" | "location" | "now" | "spot" | "place" | "back") => {
                    Some(VoiceCommand::ResetHudPosition)
                }
                _ => None,
            };
        }
    }
    let verb = s.first()?.as_str();
    if !matches!(verb, "move" | "nudge" | "shift" | "push" | "slide" | "budge" | "bump" | "drag" | "reposition" | "relocate" | "send" | "place" | "put") {
        return None;
    }
    let mut i = 1;
    while s.get(i).is_some_and(|w| matches!(w.as_str(), "the" | "my" | "floating")) {
        i += 1;
    }
    if !matches!(s.get(i).map(String::as_str), Some("hud" | "overlay" | "stats" | "statistics" | "panel" | "widget")) {
        return None;
    }
    i += 1;
    if s.get(i).map(String::as_str) == Some("by") {
        i += 1;
    }
    let skip_to = |mut j: usize| {
        while matches!(s.get(j).map(String::as_str), Some("to") | Some("the") | Some("toward") | Some("towards")) {
            j += 1;
        }
        j
    };
    // Direction may come before ("up 5 pixels") or after ("2 pixels to the left") the number.
    let mut direction: Option<(i32, i32)> = None;
    let j = skip_to(i);
    if let Some(dir) = s.get(j).and_then(|t| hud_direction(t)) {
        direction = Some(dir);
        i = j + 1;
        if s.get(i).map(String::as_str) == Some("by") {
            i += 1;
        }
    }
    if let Some((ux, uy)) = direction {
        let tail = s[i..].iter().map(String::as_str).collect::<Vec<_>>();
        let explicitly_small = matches!(tail.as_slice(), ["a", "bit" | "little" | "touch" | "tad" | "smidge" | "smidgen" | "hair" | "notch" | "wee"]);
        // Bare "move HUD left" is ambiguous with left-side anchor placement.
        // "Nudge" explicitly requests a small relative change; dangling "by"
        // still needs an amount rather than silently choosing one.
        let bare_nudge = verb == "nudge" && s[i..].is_empty()
            && s.last().is_some_and(|word| hud_direction(word).is_some());
        if explicitly_small || bare_nudge {
            return Some(VoiceCommand::NudgeHud { dx: ux * 24, dy: uy * 24 });
        }
    }
    let (value, next) = scan_number(s, i)?;
    if next == i || !value.is_finite() || value.fract() != 0.0 {
        return None;
    }
    i = next;
    if matches!(s.get(i).map(String::as_str), Some("pixel") | Some("pixels") | Some("px")) {
        i += 1;
    }
    if direction.is_none() {
        let j = skip_to(i);
        direction = Some(hud_direction(s.get(j)?)?);
        i = j + 1;
    }
    if i != s.len() {
        return None;
    }
    let magnitude = value as i64;
    if !(1..=2000).contains(&magnitude) {
        return None;
    }
    let (ux, uy) = direction?;
    let magnitude = magnitude as i32;
    Some(VoiceCommand::NudgeHud { dx: ux * magnitude, dy: uy * magnitude })
}

fn parse_hud(s: &[String]) -> Option<VoiceCommand> {
    if let Some(command) = parse_hud_move(s) {
        return Some(command);
    }
    const TARGETS: &[&str] = &["hud", "overlay", "stats", "statistics", "panel", "widget", "heads", "box", "mini"];
    const CLOSE_ALLOWED: &[&str] = &[
        "close", "hide", "dismiss", "turn", "shut", "shutdown", "switch", "off", "remove", "exit", "kill",
        "banish", "minimize", "collapse", "drop", "lose", "take", "get", "away", "out", "down", "the", "my",
        "a", "an", "it", "its", "now", "that", "this", "hud", "overlay", "stats", "statistics", "panel",
        "widget", "heads", "display", "floating", "box", "mini", "deactivate", "disable",
    ];
    if all_in(s, CLOSE_ALLOWED) {
        let target = any(s, TARGETS) || (any(s, &["heads"]) && any(s, &["display"]));
        let verb = any(s, &["close", "hide", "dismiss", "off", "remove", "exit", "shutdown", "shut", "kill", "banish", "minimize", "collapse", "drop", "lose", "take", "get", "deactivate", "disable"]);
        if target && verb {
            return Some(VoiceCommand::CloseHud);
        }
    }
    const HUD_POS_ALLOWED: &[&str] = &[
        "open", "show", "display", "enable", "view", "see", "launch", "start", "turn", "switch", "on", "bring",
        "up", "put", "place", "move", "send", "dock", "snap", "position", "set", "pin", "stick", "park", "tuck",
        "anchor", "shift", "slide", "summon", "reveal", "keep", "have", "float", "pop", "the", "my", "a", "an",
        "it", "now", "mode", "hud", "overlay", "stats", "statistics", "panel", "widget", "heads", "display",
        "floating", "box", "mini", "to", "in", "into", "at", "on", "corner", "screen", "top", "upper", "topmost",
        "bottom", "lower", "left", "right", "center", "middle", "mid", "back",
    ];
    if all_in(s, HUD_POS_ALLOWED) {
        let target = any(s, TARGETS);
        if target {
            if let Some(pos) = parse_hud_position(s) {
                let verb = any(s, &["open", "show", "display", "enable", "view", "see", "launch", "start", "on", "up", "put", "place", "move", "send", "dock", "snap", "position", "set", "pin", "stick", "park", "tuck", "anchor", "shift", "slide", "summon", "reveal", "keep", "have", "float", "pop"]);
                if verb || s.len() <= 4 {
                    return Some(VoiceCommand::MoveHud(pos));
                }
            }
        }
    }
    const OPEN_ALLOWED: &[&str] = &[
        "open", "show", "display", "enable", "view", "see", "launch", "start", "turn", "switch", "on", "bring",
        "up", "back", "put", "summon", "reveal", "pop", "float", "pin", "keep", "show", "the", "my", "a", "an", "it",
        "now", "mode", "hud", "overlay", "stats", "statistics", "panel", "widget", "heads", "box", "mini", "floating",
    ];
    if all_in(s, OPEN_ALLOWED) {
        let target = any(s, TARGETS);
        let verb = any(s, &["open", "show", "display", "enable", "view", "see", "launch", "start", "on", "up", "bring", "back", "put", "summon", "reveal", "pop", "float", "pin"]);
        if target && (verb || s.len() == 1) {
            return Some(VoiceCommand::OpenHud);
        }
    }
    None
}

fn parse_scores(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "show", "display", "open", "view", "see", "live", "the", "my", "our", "score", "scores", "whats", "what",
        "is", "now", "me", "tab", "window", "panel", "screen", "page", "read", "check", "tell", "give", "look",
        "up", "pull", "current", "session", "high", "best", "points", "number", "latest", "last", "result",
    ];
    if !all_in(s, ALLOWED) || !any(s, &["score", "scores", "points"]) {
        return None;
    }
    let bare = s.iter().all(|t| matches!(t.as_str(), "score" | "scores" | "points" | "live" | "the"));
    let verb = any(s, &["show", "display", "open", "view", "see", "live", "whats", "read", "check", "tell", "give", "look"]);
    if bare || verb {
        Some(VoiceCommand::ShowScores)
    } else {
        None
    }
}

fn parse_stop_curve(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "stop", "halt", "end", "cancel", "abort", "kill", "exit", "quit", "pause", "finish", "terminate",
        "cease", "cut", "drop", "disable", "deactivate", "ditch", "break", "the", "a", "an", "it", "now",
        "curve", "curves", "current", "active", "running", "my", "this", "that",
    ];
    const VERBS: &[&str] = &[
        "stop", "halt", "end", "cancel", "abort", "kill", "exit", "quit", "pause", "finish", "terminate",
        "cease", "cut", "drop", "disable", "deactivate", "ditch", "break",
    ];
    if any(s, &["curve", "curves"]) && all_in(s, ALLOWED) && any(s, VERBS) {
        Some(VoiceCommand::StopCurve)
    } else {
        None
    }
}

fn lantern_effect(tok: &str) -> Option<&'static str> {
    Some(match tok {
        "nightlight" => "night_light",
        "campfire" | "bonfire" | "flame" | "flames" | "embers" | "cozy" => "campfire",
        "waterfall" | "water" | "falls" | "cascade" => "waterfall",
        "static" | "steady" | "solid" | "still" | "fixed" => "static",
        "breathing" | "breathe" | "calm" | "relax" | "relaxing" | "zen" => "breathing",
        "flicker" | "flickering" | "candle" | "candlelight" | "torch" => "flicker",
        "rainbow" | "rainbows" | "pride" => "rainbow",
        "disco" | "party" | "club" | "dance" | "dancing" => "disco",
        "aurora" | "borealis" => "aurora",
        "pulse" | "pulsing" | "pulses" | "heartbeat" | "throb" | "throbbing" => "pulse",
        "strobe" | "strobes" | "strobing" | "flash" | "flashing" | "blink" | "blinking" | "lightning" => "strobe",
        "fireworks" | "firework" | "explosion" | "celebration" => "fireworks",
        "meteor" | "meteors" | "meteorite" | "comet" | "comets" => "meteor",
        "tide" | "tides" | "tidal" | "wave" | "waves" | "ripple" | "ripples" | "flow" | "flowing" => "tide",
        "glitter" | "glittering" | "sparkle" | "sparkles" | "sparkling" | "shimmer" | "shimmering" | "twinkle" | "twinkling" | "stars" | "starry" | "star" => "glitter",
        _ => return None,
    })
}

fn parse_stop_led_show(s: &[String]) -> Option<VoiceCommand> {
    const VERBS: &[&str] = &[
        "stop", "halt", "end", "cancel", "abort", "kill", "exit", "quit", "pause", "finish", "terminate",
        "cease", "cut", "disable", "deactivate", "turn", "switch", "shut",
    ];
    const ALLOWED: &[&str] = &[
        "stop", "halt", "end", "cancel", "abort", "kill", "exit", "quit", "pause", "finish", "terminate",
        "cease", "cut", "disable", "deactivate", "turn", "switch", "shut", "off", "down", "the", "a", "an",
        "it", "now", "led", "leds", "light", "lights", "lantern", "lanterns", "lamp", "lamps", "moodlight",
        "moodlights", "show", "shows", "sequence", "current", "active", "running", "my", "this", "that", "mode", "animation",
    ];
    if all_in(s, ALLOWED) && any(s, &["show", "shows", "sequence"]) && any(s, VERBS) {
        Some(VoiceCommand::StopLedShow)
    } else {
        None
    }
}

fn parse_run_led_show(s: &[String]) -> Option<VoiceCommand> {
    const VERBS: &[&str] = &["run", "start", "play", "launch", "begin", "activate", "execute", "put", "fire", "kick", "trigger", "throw", "crank", "do", "spin", "roll", "switch", "get", "go"];
    const FILLERS: &[&str] = &[
        "the", "a", "an", "my", "this", "that", "now", "on", "off", "called", "named", "to", "for", "of",
        "some", "me", "us", "up", "right", "away", "quick", "gwan", "playing",
    ];
    const LED_WORDS: &[&str] = &[
        "led", "leds", "light", "lights", "lantern", "lanterns", "lamp", "lamps", "mood", "moodlight",
        "moodlights", "glow", "lighting", "pattern", "animation",
    ];
    let show_idx = s.iter().position(|t| matches!(t.as_str(), "show" | "shows" | "sequence"))?;
    let verb_idx = s[..show_idx].iter().position(|t| VERBS.contains(&t.as_str()))?;
    let mut name: Vec<&str> = Vec::new();
    for (i, tok) in s[..show_idx].iter().enumerate() {
        if i == verb_idx || FILLERS.contains(&tok.as_str()) || LED_WORDS.contains(&tok.as_str()) {
            continue;
        }
        if !tok.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
            return None;
        }
        name.push(tok.as_str());
    }
    let post: Vec<&str> = s[show_idx + 1..]
        .iter()
        .map(String::as_str)
        .filter(|t| !matches!(*t, "now" | "please"))
        .collect();
    let mut post_start = 0;
    while post.get(post_start).is_some_and(|t| matches!(*t, "the" | "a" | "an" | "my" | "called" | "named" | "to" | "for" | "of" | "some")) {
        post_start += 1;
    }
    for tok in &post[post_start..] {
        if !tok.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-') {
            return None;
        }
        name.push(tok);
    }
    while name.last().is_some_and(|t| matches!(*t, "on" | "off" | "up" | "back" | "going" | "playing" | "gwan")) {
        name.pop();
    }
    const ACTIVE: &[&str] = &["active", "current", "default", "running", "last", "selected", "it", "that", "this", "going", "playing"];
    if name.is_empty() || (name.len() == 1 && ACTIVE.contains(&name[0])) {
        return Some(VoiceCommand::RunLedShow(None));
    }
    if name.len() > 6 {
        return None;
    }
    Some(VoiceCommand::RunLedShow(Some(name.join(" ").to_lowercase())))
}

fn parse_set_palette(s: &[String]) -> Option<VoiceCommand> {
    const PREFIX: &[&str] = &[
        "set", "change", "switch", "use", "put", "apply", "pick", "select", "turn", "flip", "make", "give",
        "me", "lantern", "lanterns", "led", "leds", "light", "lights", "lamp", "lamps", "mood", "lighting",
        "palette", "palettes", "colors", "color", "scheme", "theme", "mode", "vibe", "flavor", "flavour",
        "style", "to", "at", "on", "into", "as", "the", "a", "an", "my", "it", "now", "for", "of",
    ];
    const TRIGGER: &[&str] = &[
        "set", "change", "switch", "use", "put", "apply", "pick", "select", "turn", "flip", "make", "give",
        "lantern", "lanterns", "led", "leds", "light", "lights", "lamp", "lamps", "palette", "palettes",
        "mode", "theme", "scheme", "vibe", "style",
    ];
    let idx = s.iter().position(|t| matches!(t.as_str(), "palette" | "colors" | "color"))?;
    if !s[..idx].iter().all(|t| PREFIX.contains(&t.as_str())) {
        return None;
    }
    if !s[..idx].is_empty() && !s[..idx].iter().any(|t| TRIGGER.contains(&t.as_str())) {
        return None;
    }
    let mut name: Vec<&str> = s[idx + 1..].iter().map(String::as_str).collect();
    while name
        .first()
        .is_some_and(|t| matches!(*t, "to" | "at" | "on" | "into" | "as" | "the" | "a" | "an" | "my" | "called" | "named" | "for" | "of" | "palette" | "palettes" | "scheme" | "theme" | "style" | "mode"))
    {
        name.remove(0);
    }
    while name
        .last()
        .is_some_and(|t| matches!(*t, "now" | "mode" | "please" | "colors" | "color" | "scheme" | "theme" | "palette" | "style" | "vibe"))
    {
        name.pop();
    }
    if name.is_empty() || name.len() > 4 {
        return None;
    }
    if name.iter().any(|t| matches!(*t, "move" | "moving" | "faster" | "slower" | "fast" | "slow" | "brighter" | "dimmer" | "bright" | "dim" | "on" | "off" | "up" | "down" | "next" | "previous" | "back" | "forward" | "stop" | "start" | "change" | "turn" | "set" | "make" | "go" | "going" | "show" | "cycle" | "direction")) {
        return None;
    }
    if name.len() == 1 && lantern_effect(name[0]).is_some() {
        return None;
    }
    if !name.iter().all(|w| w.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-')) {
        return None;
    }
    Some(VoiceCommand::SetPalette(name.join(" ").to_lowercase()))
}

fn parse_auto_session_glow(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "session", "sessions", "auto", "automatic", "automatically", "glow", "on", "off", "enable",
        "disable", "turn", "switch", "put", "flip", "keep", "set", "lights", "light", "led", "leds",
        "lantern", "lanterns", "moodlight", "moodlights", "the", "my", "it", "now", "back", "mode", "with",
        "when", "dab", "dabs", "heating", "heat", "active", "running", "follow", "follows", "sync", "syncs",
        "synced", "linked", "during", "start", "starts", "end", "ends", "up", "to", "stop", "kill", "cut",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let has_glow = any(s, &["glow"]);
    let has_session = any(s, &["session", "sessions", "dab", "dabs"]);
    let has_auto = any(s, &["auto", "automatic", "automatically"]) && has_session;
    let has_follow = any(s, &["follow", "follows", "sync", "syncs", "synced", "linked"])
        && (has_session || any(s, &["heating", "heat"]));
    if !has_auto && !has_follow && !(has_glow && has_session) {
        return None;
    }
    if any(s, &["off", "disable", "stop", "kill", "cut"]) {
        return Some(VoiceCommand::AutoSessionGlow(false));
    }
    if any(s, &["on", "enable", "back"]) || has_follow {
        return Some(VoiceCommand::AutoSessionGlow(true));
    }
    None
}

fn parse_set_brightness(s: &[String]) -> Option<VoiceCommand> {
    if s.iter().any(|t| lantern_effect(t).is_some()) {
        return None;
    }
    let words = s.iter().map(String::as_str).collect::<Vec<_>>();
    if matches!(words.as_slice(), ["full" | "max" | "maximum", "brightness"] | ["brightness", "full" | "max" | "maximum"]) {
        return Some(VoiceCommand::SetBrightness(255));
    }
    if matches!(words.as_slice(), ["half", "brightness"] | ["brightness", "half"]) {
        return Some(VoiceCommand::SetBrightness(128));
    }
    if matches!(words.as_slice(), ["minimum" | "min" | "lowest", "brightness"] | ["brightness", "minimum" | "min" | "lowest"]) {
        return Some(VoiceCommand::SetBrightness(0));
    }
    let has_metric = any(s, &["brightness", "level"]);
    let has_lights = any(s, &["light", "lights", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "moodlight", "moodlights", "glow", "lighting"]);
    if !has_metric && !has_lights {
        return None;
    }
    if any(s, &["full", "max", "maximum"]) && !any(s, &["percent"]) {
        return Some(VoiceCommand::SetBrightness(255));
    }
    if any(s, &["half"]) && !any(s, &["percent"]) {
        return Some(VoiceCommand::SetBrightness(128));
    }
    if any(s, &["minimum", "min", "lowest", "zero"]) && !any(s, &["percent"]) {
        return Some(VoiceCommand::SetBrightness(0));
    }
    if find_number(s).is_none() {
        return None;
    }
    let (value, start, end) = find_number(s)?;
    let percent = s.get(end).is_some_and(|word| word == "percent");
    if (percent && !(0.0..=100.0).contains(&value)) || (!percent && !(0.0..=255.0).contains(&value)) {
        return None;
    }
    if !has_metric && !percent {
        return None;
    }
    if s.iter().enumerate().any(|(i, word)| word == "percent" && (!percent || i != end)) {
        return None;
    }
    let value = if percent { value * 255.0 / 100.0 } else { value };
    const ALLOWED: &[&str] = &[
        "set", "change", "adjust", "make", "put", "dial", "turn", "crank", "bump", "push", "pull",
        "bring", "keep", "get", "go", "flip", "drop", "trim", "shave", "dim", "lower", "raise",
        "increase", "decrease", "reduce", "brighten", "to", "at", "by", "on", "up", "down", "about",
        "around", "roughly", "like", "the", "a", "an", "my", "it", "now", "for", "brightness", "level",
        "led", "leds", "light", "lights", "lantern", "lanterns", "lamp", "lamps", "moodlight", "moodlights",
        "glow", "lighting", "percent", "full", "max", "maximum", "half", "minimum", "min", "lowest", "zero",
    ];
    for (i, tok) in s.iter().enumerate() {
        if i >= start && i < end {
            continue;
        }
        if !ALLOWED.contains(&tok.as_str()) {
            return None;
        }
    }
    Some(VoiceCommand::SetBrightness(value.round().clamp(0.0, 255.0) as u8))
}

fn parse_brightness_up(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "brighter", "brighten", "bright", "brightness", "level", "intensity", "output", "up", "upwards",
        "increase", "raise", "turn", "crank", "bump", "boost", "push", "pull", "give", "bring", "make",
        "go", "set", "fire", "flip", "higher", "max", "full", "more", "the", "lights", "light", "led",
        "leds", "lantern", "lanterns", "lamp", "lamps", "mood", "moodlight", "moodlights", "glow", "lighting",
        "it", "a", "bit", "little", "notch", "tad", "touch", "smidge", "smidgen", "hair", "slightly", "way",
        "lots", "much", "heaps", "tons", "bunch", "couple", "few", "two", "three", "one", "some", "me", "us",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let direct = any(s, &["brighter", "brighten", "bright"]);
    let metric = any(s, &["brightness", "level", "intensity", "output"]);
    let up = any(s, &["up", "upwards", "increase", "raise", "crank", "bump", "boost", "higher", "more", "max", "full"]);
    let via_metric = metric && up;
    let lights = any(s, &["lights", "light", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "moodlight", "moodlights", "glow", "lighting"]);
    let verbs = any(s, &["turn", "crank", "bump", "boost", "push", "pull", "give", "bring", "make", "go", "set", "flip"]);
    let switch_up = lights && up && verbs;
    if direct || via_metric || switch_up {
        Some(VoiceCommand::BrightnessUp)
    } else {
        None
    }
}

fn parse_brightness_down(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "dimmer", "dim", "darken", "darker", "brightness", "level", "intensity", "output", "down",
        "downwards", "lower", "decrease", "drop", "reduce", "less", "cut", "trim", "shave", "soften",
        "calm", "back", "turn", "crank", "bump", "push", "pull", "take", "bring", "make", "go", "set",
        "flip", "the", "lights", "light", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "mood",
        "moodlight", "moodlights", "glow", "lighting", "it", "a", "bit", "little", "notch", "tad", "touch",
        "smidge", "smidgen", "hair", "slightly", "way", "lots", "much", "heaps", "tons", "bunch", "couple",
        "few", "two", "three", "one", "some", "me", "us",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    if s.len() == 2 && s[0] == "lights" && s[1] == "down" {
        return Some(VoiceCommand::BrightnessDown);
    }
    let direct = any(s, &["dimmer", "dim", "darken", "darker"]);
    let metric = any(s, &["brightness", "level", "intensity", "output"]);
    let down = any(s, &["down", "downwards", "lower", "decrease", "drop", "reduce", "less", "trim", "shave", "soften", "calm"]);
    let via_metric = metric && (down || any(s, &["cut"]));
    let lights = any(s, &["lights", "light", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "moodlight", "moodlights", "glow", "lighting"]);
    let verbs = any(s, &["turn", "crank", "bump", "push", "pull", "take", "bring", "make", "go", "set", "flip", "trim", "shave", "drop"]);
    let switch_down = lights && down && verbs;
    if direct || via_metric || switch_down {
        Some(VoiceCommand::BrightnessDown)
    } else {
        None
    }
}

fn parse_led_speed_up(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "faster", "quicker", "fast", "rapid", "brisk", "snappy", "lively", "zip", "hurry", "speed", "pace",
        "tempo", "rate", "up", "upwards", "on", "increase", "raise", "crank", "bump", "boost", "push", "pull",
        "turn", "give", "bring", "make", "go", "set", "fire", "flip", "get", "move", "moving", "motion", "higher", "max", "full", "more", "the",
        "lights", "light", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "mood", "moodlight",
        "moodlights", "effect", "effects", "animation", "animations", "mode", "show", "pattern", "glow",
        "lighting", "colors", "color", "palette", "palettes", "it", "a", "bit", "little", "notch", "tad", "touch", "smidge", "smidgen", "hair",
        "slightly", "way", "lots", "much", "heaps", "tons", "bunch", "couple", "few", "two", "three", "one",
        "some", "me", "us",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let light_subjects = any(s, &["lights", "light", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "moodlight", "moodlights", "effect", "effects", "animation", "animations", "mode", "show", "pattern", "glow", "lighting", "colors", "color", "palette", "palettes"]);
    let pace_subjects = any(s, &["speed", "pace", "tempo", "rate"]);
    let direct = any(s, &["faster", "quicker"])
        || (any(s, &["fast", "rapid", "brisk", "snappy", "lively", "zip", "hurry"]) && (light_subjects || pace_subjects));
    let up = any(s, &["up", "upwards", "increase", "raise", "crank", "bump", "push", "pull", "higher", "more", "max", "full"]);
    let via_speed = pace_subjects && (up || any(s, &["boost"]));
    let verbs = any(s, &["turn", "crank", "bump", "boost", "push", "pull", "give", "bring", "make", "go", "set", "flip"]);
    let switch_up = light_subjects && up && verbs;
    if direct || via_speed || switch_up {
        Some(VoiceCommand::LedSpeedUp)
    } else {
        None
    }
}

fn parse_led_speed_down(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "slower", "slow", "speed", "pace", "tempo", "rate", "down", "downwards", "on", "lower", "decrease",
        "drop", "reduce", "less", "cut", "trim", "shave", "soften", "calm", "relax", "settle", "back",
        "ease", "turn", "crank", "bump", "push", "pull", "take", "bring", "make", "go", "set", "flip",
        "the", "lights", "light", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "mood",
        "moodlight", "moodlights", "effect", "effects", "animation", "animations", "mode", "show",
        "pattern", "glow", "lighting", "colors", "color", "palette", "palettes", "move", "moving", "it", "a", "bit", "little", "notch", "tad", "touch", "smidge",
        "smidgen", "hair", "slightly", "way", "lots", "much", "heaps", "tons", "bunch", "couple", "few",
        "two", "three", "one", "some", "me", "us",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let light_subjects = any(s, &["lights", "light", "led", "leds", "lantern", "lanterns", "lamp", "lamps", "moodlight", "moodlights", "effect", "effects", "animation", "animations", "mode", "show", "pattern", "glow", "lighting", "colors", "color", "palette", "palettes"]);
    let pace_subjects = any(s, &["speed", "pace", "tempo", "rate"]);
    let down = any(s, &["down", "downwards", "lower", "decrease", "drop", "reduce", "less", "trim", "shave", "soften", "calm", "relax", "settle", "back", "ease"]);
    let direct = any(s, &["slower"]) || (any(s, &["slow"]) && (down || light_subjects));
    let via_speed = pace_subjects && (down || any(s, &["cut"]));
    let verbs = any(s, &["turn", "crank", "bump", "push", "pull", "take", "make", "go", "set", "flip", "trim", "shave", "ease"]);
    let switch_down = light_subjects && down && verbs;
    if direct || via_speed || switch_down {
        Some(VoiceCommand::LedSpeedDown)
    } else {
        None
    }
}

fn parse_lantern(s: &[String]) -> Option<VoiceCommand> {
    const NOUNS: &[&str] = &["lantern", "lanterns", "lamp", "lamps", "light", "lights", "led", "leds", "moodlights", "moodlight", "lighting"];
    let direct_noun = any(s, NOUNS);
    let has_noun = direct_noun || any(s, &["glow"]);

    if let Some(effect) = s.iter().find_map(|t| lantern_effect(t)) {
        const ALLOWED: &[&str] = &[
            "lantern", "lanterns", "lamp", "lamps", "light", "lights", "led", "leds", "mood", "moodlight",
            "moodlights", "lighting", "turn", "switch", "set", "change", "put", "open", "mode", "effect",
            "style", "to", "on", "into", "the", "a", "an", "my", "it", "its", "now", "enable", "start",
            "activate", "go", "use", "make", "give", "me", "us", "flip", "run", "do", "show", "pattern",
            "vibe", "vibes", "up", "back", "play", "fire", "full", "colors", "color", "palette", "palettes",
        ];
        let mut skipped = false;
        let mut rest_ok = true;
        for tok in s {
            if !skipped && lantern_effect(tok) == Some(effect) {
                skipped = true;
                continue;
            }
            if !ALLOWED.contains(&tok.as_str()) {
                rest_ok = false;
                break;
            }
        }
        let switch_cue = any(s, &["turn", "switch", "set", "change", "put", "flip", "make", "give", "start", "activate", "enable", "go", "run", "use"])
            && any(s, &["on", "to", "into", "it", "me", "us", "up", "back", "mode", "effect", "style", "show", "pattern", "vibe", "the", "lights", "light", "lantern", "lamp"]);
        let implicit = any(s, &["mode", "effect", "style", "show", "pattern", "vibe"]);
        if rest_ok && skipped && (has_noun || switch_cue || implicit) {
            return Some(VoiceCommand::LanternSelect(effect.to_string()));
        }
    }

    const OFF_WORDS: &[&str] = &["off", "out", "stop", "disable", "kill", "shutdown", "shut", "hide", "dismiss", "cut", "down", "dark", "blackout"];
    const OFF_ALLOWED: &[&str] = &[
        "lantern", "lanterns", "lamp", "lamps", "light", "lights", "led", "leds", "moodlight", "moodlights",
        "lighting", "glow", "turn", "switch", "shut", "put", "cut", "kill", "shutdown", "off", "out", "stop",
        "disable", "hide", "dismiss", "down", "dark", "blackout", "the", "a", "an", "my", "it", "its", "now",
        "up", "back", "all", "right", "away", "flip",
    ];
    if has_noun && all_in(s, OFF_ALLOWED) && any(s, OFF_WORDS) {
        return Some(VoiceCommand::LanternOff);
    }

    const ON_ALLOWED: &[&str] = &[
        "lantern", "lanterns", "lamp", "lamps", "light", "lights", "led", "leds", "moodlight", "moodlights",
        "lighting", "glow", "turn", "switch", "put", "on", "enable", "start", "activate", "back", "bring", "fire",
        "flip", "wake", "resume", "return", "the", "a", "an", "my", "it", "its", "now", "up",
    ];
    let fire_up = s.windows(2).any(|w| w[0] == "fire" && w[1] == "up");
    if has_noun && all_in(s, ON_ALLOWED) && (any(s, &["on", "enable", "start", "activate", "back", "resume", "return", "wake"]) || fire_up || (s.len() == 1 && direct_noun)) {
        return Some(VoiceCommand::LanternOn);
    }
    None
}

fn parse_stop_session(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "stop", "abort", "kill", "end", "cancel", "finish", "terminate", "halt", "cease", "quit", "pause",
        "cut", "drop", "douse", "extinguish", "disable", "suspend", "deactivate", "the", "a", "an", "this",
        "my", "it", "now", "session", "sessions", "heat", "dab", "dabs", "heating", "dabbing", "current",
        "everything", "all", "immediately", "right", "away", "sesh", "cycle", "bowl", "wax", "oil", "herb",
        "concentrate", "shatter", "rosin", "extract", "load", "heater", "cool", "down", "dead", "cold", "fast",
    ];
    const VERBS: &[&str] = &[
        "stop", "abort", "kill", "end", "cancel", "finish", "terminate", "halt", "cease", "quit", "pause",
        "cut", "drop", "douse", "extinguish", "disable", "suspend", "deactivate",
    ];
    if all_in(s, ALLOWED) && any(s, VERBS) {
        return Some(VoiceCommand::StopSession);
    }
    const TURN_ALLOWED: &[&str] = &[
        "turn", "switch", "shut", "off", "down", "cut", "kill", "the", "a", "my", "it", "heat", "heating",
        "heater", "dab", "dabs", "session", "sesh", "now", "everything", "all", "immediately", "right", "away",
        "that", "this", "thing", "machine", "device", "unit",
    ];
    if all_in(s, TURN_ALLOWED)
        && any(s, &["turn", "switch", "shut", "cut", "kill"])
        && any(s, &["off", "down"])
        && (any(s, &["heat", "heating", "heater", "session", "sesh"])
            || (any(s, &["everything", "all"]) && !any(s, &["device", "unit", "machine"])))
    {
        return Some(VoiceCommand::StopSession);
    }
    None
}

fn parse_power(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "power", "off", "down", "shutdown", "shut", "turn", "switch", "flip", "kill", "cut", "device",
        "devices", "dab", "unit", "machine", "everything", "it", "the", "this", "that", "my", "now",
        "completely", "fully", "all", "full", "way", "right", "puffco", "carta", "rig", "heater", "box",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let shutdown = any(s, &["shutdown"]);
    let power_off = any(s, &["power"]) && any(s, &["off", "down"]);
    let switch_off = any(s, &["turn", "switch", "shut", "flip"]) && any(s, &["off"]);
    let shut_down = any(s, &["shut", "turn", "switch", "flip"]) && any(s, &["down"]);
    let kill = any(s, &["kill"])
        && any(s, &["power", "device", "unit", "machine", "everything", "it", "puffco", "carta", "rig"]);
    if shutdown || power_off || switch_off || shut_down || kill {
        Some(VoiceCommand::PowerOff)
    } else {
        None
    }
}

fn parse_sleep(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "sleep", "goodnight", "mode", "go", "open", "to", "enter", "put", "it", "device", "dab", "unit",
        "into", "the", "now", "my", "bed", "night", "nighty", "rest", "off", "sleeping", "time", "turn",
        "switch", "set", "on", "for", "a", "an",
    ];
    if all_in(s, ALLOWED) && any(s, &["sleep", "goodnight", "bed", "night", "nighty", "rest", "sleeping"]) {
        Some(VoiceCommand::Sleep)
    } else {
        None
    }
}

fn parse_scan(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "scan", "rescan", "again", "now", "for", "devices", "device", "dabs", "dab", "bluetooth", "bt",
        "my", "the", "a", "an", "new", "start", "find", "search", "look", "pair", "nearby", "hunt",
        "seek", "locate", "detect", "discover", "around", "connection", "connections", "puffco", "carta",
        "rig", "kick", "off", "do", "run", "another", "more",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let direct = any(s, &["scan", "rescan"]);
    let search = any(s, &["find", "search", "look", "hunt", "seek", "locate", "detect", "discover", "pair"])
        && any(s, &["devices", "device", "dabs", "dab", "bluetooth", "bt", "puffco", "carta", "rig", "connection", "connections"]);
    if direct || search {
        Some(VoiceCommand::Scan)
    } else {
        None
    }
}

fn parse_disconnect(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "disconnect", "unpair", "sever", "drop", "cut", "kill", "break", "the", "my", "a", "an", "it",
        "from", "device", "devices", "dab", "heater", "lantern", "bluetooth", "bt", "connection", "now",
        "this", "that", "fully", "completely", "puffco", "carta", "rig", "link", "pairing", "pair",
        "switch", "turn", "off",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let direct = any(s, &["disconnect", "unpair", "sever"]);
    let other = any(s, &["drop", "cut", "kill", "break", "turn", "switch"])
        && any(s, &["device", "devices", "dab", "heater", "lantern", "bluetooth", "bt", "connection", "link", "pairing", "pair", "puffco", "carta", "rig"]);
    if direct || other {
        Some(VoiceCommand::Disconnect)
    } else {
        None
    }
}

fn slot_value(tok: &str) -> Option<u8> {
    Some(match tok {
        "one" | "1" | "first" | "1st" => 0,
        "two" | "2" | "second" | "2nd" => 1,
        "three" | "3" | "third" | "3rd" => 2,
        "four" | "4" | "fourth" | "4th" => 3,
        _ => return None,
    })
}

fn parse_slot(s: &[String]) -> Option<VoiceCommand> {
    const NOUNS: &[&str] = &["profile", "profiles", "slot", "slots", "preset", "presets", "loadout", "loadouts"];
    const VERBS: &[&str] = &[
        "select", "open", "load", "use", "choose", "activate", "pick", "set", "apply", "change", "switch",
        "swap", "flip", "go", "jump", "grab", "bring", "call", "run", "fire", "pull", "throw", "put", "engage",
    ];
    const FILLERS: &[&str] = &["the", "a", "an", "my", "number", "no", "now", "to", "onto", "over", "up", "on", "one", "numero", "num", "id"];
    let noun_idx = s.iter().position(|t| NOUNS.contains(&t.as_str()))?;
    let (slot_idx, value) = s
        .iter()
        .enumerate()
        .find_map(|(i, t)| if i == noun_idx { None } else { slot_value(t).map(|v| (i, v)) })?;
    for (i, tok) in s.iter().enumerate() {
        if i == noun_idx || i == slot_idx {
            continue;
        }
        if !(VERBS.contains(&tok.as_str()) || FILLERS.contains(&tok.as_str())) {
            return None;
        }
    }
    Some(VoiceCommand::SelectSlot(value))
}

fn parse_run_curve(s: &[String]) -> Option<VoiceCommand> {
    const VERBS: &[&str] = &[
        "run", "start", "play", "launch", "execute", "load", "activate", "begin", "apply", "use", "engage",
        "fire", "kick", "trigger", "do", "roll", "spin", "open", "switch",
    ];
    let curve_idx = s.iter().position(|t| t == "curve")?;
    let verb_idx = s[..curve_idx].iter().position(|t| VERBS.contains(&t.as_str()))?;
    let verb = s[verb_idx].as_str();
    for tok in &s[..verb_idx] {
        if !matches!(tok.as_str(), "the" | "a" | "an" | "now" | "and" | "just") {
            return None;
        }
    }
    let mut name: Vec<&str> = s
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != verb_idx && *i != curve_idx)
        .map(|(_, t)| t.as_str())
        .collect();
    name.retain(|t| !matches!(*t, "the" | "a" | "an" | "my" | "this" | "that" | "its" | "to" | "on" | "off" | "up" | "called" | "named" | "of" | "for" | "already" | "gwan" | "current" | "active" | "running" | "default" | "selected" | "last" | "heat" | "mode" | "now" | "please"));
    if name.is_empty() || name.iter().all(|t| matches!(*t, "it" | "same")) {
        if matches!(verb, "open" | "switch") {
            return None;
        }
        return Some(VoiceCommand::RunCurve(None));
    }
    if matches!(verb, "open" | "switch") && name.iter().all(|t| matches!(*t, "editor" | "studio" | "page" | "tab" | "screen")) {
        return None;
    }
    if name.len() > 8 {
        return None;
    }
    Some(VoiceCommand::RunCurve(Some(name.join(" "))))
}

fn parse_open_tab(s: &[String]) -> Option<VoiceCommand> {
    const VERBS: &[&str] = &[
        "open", "show", "view", "display", "launch", "load", "pull", "bring", "take", "navigate", "jump",
        "switch", "visit", "enter", "access", "check", "find", "see", "pop", "go", "hop", "head", "flip",
    ];
    const FILLERS: &[&str] = &["the", "my", "a", "an", "now", "me", "up", "over", "to", "into", "on", "of", "us", "right", "away", "quick"];
    const SUFFIXES: &[&str] = &[
        "tab", "page", "screen", "view", "window", "section", "panel", "area", "dialog", "dialogue", "menu",
        "list", "tool", "workspace", "place", "spot", "editor",
    ];
    // (alias, tab id, needs a verb or tab suffix)
    const ALIASES: &[(&str, &str, bool)] = &[
        ("dashboard", "dashboard", false),
        ("home", "dashboard", true),
        ("curvestudio", "curves", false),
        ("curves", "curves", false),
        ("curve", "curves", true),
        ("profiles", "profiles", false),
        ("profile", "profiles", true),
        ("lantern", "lantern", true),
        ("lanterns", "lantern", true),
        ("lights", "lantern", true),
        ("lighting", "lantern", true),
        ("moodlights", "lantern", true),
        ("sessions", "sessions", false),
        ("session", "sessions", true),
        ("history", "sessions", true),
        ("log", "sessions", true),
        ("logs", "sessions", true),
        ("logbook", "sessions", true),
        ("achievements", "achievements", false),
        ("achievement", "achievements", true),
        ("awards", "achievements", true),
        ("badges", "achievements", true),
        ("trophies", "achievements", true),
        ("progress", "achievements", true),
        ("settings", "settings", false),
        ("setting", "settings", true),
        ("preferences", "settings", true),
        ("prefs", "settings", true),
        ("config", "settings", true),
        ("configuration", "settings", true),
        ("options", "settings", true),
        ("appearance", "appearance", false),
        ("themes", "appearance", true),
        ("theme", "appearance", true),
        ("look", "appearance", true),
        ("style", "appearance", true),
        ("colors", "appearance", true),
        ("color", "appearance", true),
    ];
    let (idx, tab, needs_verb) = s.iter().enumerate().find_map(|(i, tok)| {
        ALIASES
            .iter()
            .find(|(alias, _, _)| *alias == tok.as_str())
            .map(|(_, tab, needs_verb)| (i, *tab, *needs_verb))
    })?;
    let mut has_verb = false;
    let mut has_suffix = false;
    for (i, tok) in s.iter().enumerate() {
        if i == idx {
            continue;
        }
        let t = tok.as_str();
        if ALIASES.iter().any(|(alias, _, _)| *alias == t) {
            return None;
        }
        if SUFFIXES.contains(&t) {
            has_suffix = true;
        } else if VERBS.contains(&t) {
            has_verb = true;
        } else if !FILLERS.contains(&t) {
            return None;
        }
    }
    if needs_verb && !has_verb && !has_suffix {
        return None;
    }
    Some(VoiceCommand::OpenTab(tab.to_string()))
}

fn parse_boost(s: &[String]) -> Option<VoiceCommand> {
    const ALLOWED: &[&str] = &[
        "boost", "it", "now", "full", "max", "maximum", "the", "heat", "heater", "temp", "temperature", "a",
        "an", "give", "gimme", "me", "us", "quick", "mode", "power", "on", "up", "turbo", "overdrive", "nuke",
        "send", "blast", "redline", "crank", "go", "all", "way", "beans", "moon", "eleven", "rocket", "super",
        "hot", "fast", "everything", "to", "for", "some", "this", "that", "right", "away", "out", "you", "got",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let direct = any(s, &["boost", "turbo", "overdrive", "nuke", "blast", "redline"]);
    let send = any(s, &["send"]) && any(s, &["it", "moon", "full"]);
    let maxed = any(s, &["full", "max", "maximum", "all", "eleven"])
        && any(s, &["power", "heat", "mode", "beans", "boost", "turbo", "temp", "temperature", "up", "way", "out", "send", "it", "got", "you", "crank"]);
    let give_all = any(s, &["give", "gimme"]) && any(s, &["everything", "all", "max", "maximum"]);
    if direct || send || maxed || give_all {
        Some(VoiceCommand::Boost)
    } else {
        None
    }
}

const HEAT_UP: &[&str] = &[
    "add", "increase", "raise", "up", "upwards", "plus", "higher", "bump", "more", "warmer", "hotter",
    "another", "warm", "boost", "elevate", "lift", "escalate", "upgrade",
];
const HEAT_DOWN: &[&str] = &[
    "subtract", "deduct", "decrease", "lower", "reduce", "drop", "minus", "down", "downwards", "less",
    "cooler", "colder", "cool", "cut", "decrement", "chill", "back", "trim", "shave", "knock", "off",
];

fn parse_set_temp(s: &[String]) -> Option<VoiceCommand> {
    const SET_VERBS: &[&str] = &["set", "change", "adjust", "make", "target", "preset", "put", "dial", "take", "bring", "keep", "hold", "program", "run"];
    const LINK: &[&str] = &["to", "at", "equals", "equal", "toward", "towards"];
    const ALLOWED: &[&str] = &[
        "set", "change", "adjust", "make", "target", "preset", "put", "dial", "crank", "turn", "bring",
        "take", "push", "pull", "nudge", "bump", "kick", "keep", "hold", "program", "run", "go", "step",
        "to", "at", "equals", "equal", "toward", "towards", "up", "down", "it", "the", "a", "an", "my",
        "now", "for", "temp", "temperature", "heat", "degrees", "degree", "deg", "f", "fahrenheit",
    ];
    let has_temp = any(s, TEMP_NOUNS) || any(s, TEMP_UNITS);
    if !has_temp {
        return None;
    }
    let (value, start, end) = find_number(s)?;
    let before_link = start > 0 && LINK.contains(&s[start - 1].as_str());
    let has_delta = any(s, HEAT_UP) || any(s, HEAT_DOWN) || any(s, &["by"]);
    if has_delta && !before_link {
        return None;
    }
    let mut has_set_verb = false;
    let mut bare_temp_only = true;
    for (i, tok) in s.iter().enumerate() {
        if i >= start && i < end {
            continue;
        }
        let t = tok.as_str();
        if !ALLOWED.contains(&t) {
            return None;
        }
        if SET_VERBS.contains(&t) {
            has_set_verb = true;
        }
        if !(TEMP_NOUNS.contains(&t) || matches!(t, "the" | "a" | "an" | "now" | "it")) {
            bare_temp_only = false;
        }
    }
    if has_set_verb || before_link || bare_temp_only {
        Some(VoiceCommand::SetTemp(value))
    } else {
        None
    }
}

/// Bare quick corrections: "cooler", "hotter", "shorter", "longer", "cool it down"
/// and polite/dialect variants. They stay bounded and review-only.
fn parse_quick_alias(s: &[String]) -> Option<VoiceCommand> {
    const FILLER: &[&str] = &[
        "make", "it", "a", "an", "little", "bit", "slightly", "just", "please", "now", "the", "temp",
        "temperature", "time", "timer", "countdown", "tad", "touch", "smidge", "smidgen", "hair", "be",
        "turn", "go", "set", "keep", "wee", "very", "only", "right", "away", "quick", "a", "some", "me",
        "that", "this", "heat", "heater",
    ];
    let words = s.iter().filter(|w| !FILLER.contains(&w.as_str())).map(String::as_str).collect::<Vec<_>>();
    match words.as_slice() {
        ["cooler"] | ["cool"] | ["colder"] | ["cool", "down"] | ["cooler", "down"] => Some(VoiceCommand::AddTemp(-5.0)),
        ["hotter"] | ["warmer"] | ["hotter", "up"] => Some(VoiceCommand::AddTemp(5.0)),
        ["shorter"] | ["shorten"] | ["shorter", "time"] => Some(VoiceCommand::AddTime(-DEFAULT_TIME_STEP)),
        ["longer"] | ["lengthen"] | ["extend"] | ["longer", "time"] => Some(VoiceCommand::AddTime(DEFAULT_TIME_STEP)),
        _ => None,
    }
}

fn parse_add_temp(s: &[String]) -> Option<VoiceCommand> {
    const NEUTRAL: &[&str] = &[
        "the", "a", "an", "by", "to", "of", "it", "now", "turn", "some", "bit", "little", "just", "heat",
        "temp", "temperature", "degrees", "degree", "deg", "f", "fahrenheit", "crank", "kick", "push",
        "pull", "nudge", "bump", "bring", "take", "go", "dial", "tad", "touch", "smidge", "smidgen", "hair",
        "slightly", "only", "right", "away", "quick", "around", "about", "set", "change", "adjust", "target",
        "make", "preset", "equals", "equal", "at",
    ];
    let has_temp = any(s, TEMP_NOUNS) || any(s, TEMP_UNITS);
    if !has_temp {
        return None;
    }
    let (value, start, end) = find_number(s)?;
    let has_delta = any(s, HEAT_UP) || any(s, HEAT_DOWN);
    if !has_delta && any(s, &["set", "change", "adjust", "target", "at", "make", "preset", "equals", "equal"]) {
        return None;
    }
    let mut up_idx: Option<usize> = None;
    let mut down_idx: Option<usize> = None;
    let mut has_unit = false;
    for (i, tok) in s.iter().enumerate() {
        if i >= start && i < end {
            continue;
        }
        let t = tok.as_str();
        if HEAT_UP.contains(&t) {
            if t == "up" && s.get(i + 1).map(String::as_str) == Some("to") {
                return None;
            }
            if up_idx.is_none() {
                up_idx = Some(i);
            }
        } else if HEAT_DOWN.contains(&t) {
            if t == "down" && s.get(i + 1).map(String::as_str) == Some("to") {
                return None;
            }
            if down_idx.is_none() {
                down_idx = Some(i);
            }
        } else if !NEUTRAL.contains(&t) {
            return None;
        }
        if TEMP_UNITS.contains(&t) {
            has_unit = true;
        }
    }
    if up_idx.is_none() && down_idx.is_none() && !has_unit && value >= 0.0 {
        return None;
    }
    let magnitude = value.abs();
    let delta = match (up_idx, down_idx) {
        (Some(u), Some(d)) => {
            if u < d {
                magnitude
            } else {
                -magnitude
            }
        }
        (Some(_), None) => {
            if value < 0.0 {
                value
            } else {
                magnitude
            }
        }
        (None, Some(_)) => -magnitude,
        (None, None) => value,
    };
    Some(VoiceCommand::AddTemp(delta))
}

fn parse_set_time(s: &[String]) -> Option<VoiceCommand> {
    const SET_VERBS: &[&str] = &[
        "set", "start", "change", "adjust", "make", "give", "put", "dial", "crank", "run", "program",
        "schedule", "apply", "engage", "arm", "throw", "load",
    ];
    const LINK: &[&str] = &["to", "at", "for", "of", "on", "around", "about"];
    const NEUTRAL: &[&str] = &[
        "the", "a", "an", "now", "new", "it", "me", "us", "time", "timer", "duration", "countdown", "to",
        "at", "for", "of", "on", "around", "about", "set", "start", "change", "adjust", "make", "give",
        "put", "dial", "crank", "run", "program", "schedule", "apply", "engage", "arm", "throw", "load",
        "i", "we", "want", "need", "my", "our", "one", "single", "exactly", "right", "quick",
    ];
    const DELTA_CUES: &[&str] = &[
        "add", "more", "extra", "another", "plus", "longer", "extend", "subtract", "deduct", "decrease",
        "remove", "less", "minus", "shorter", "shorten", "lengthen", "reduce", "cut", "take", "off",
    ];
    let time_words: &[&str] = &["time", "timer", "duration", "countdown"];
    if !any(s, time_words) {
        return None;
    }
    let (secs, start, end, had_unit) = find_duration(s)?;
    let before_link = start > 0 && LINK.contains(&s[start - 1].as_str());
    let mut has_set_verb = false;
    for (i, tok) in s.iter().enumerate() {
        if i >= start && i < end {
            continue;
        }
        let t = tok.as_str();
        if DELTA_CUES.contains(&t) {
            return None;
        }
        if SET_VERBS.contains(&t) {
            has_set_verb = true;
        } else if !NEUTRAL.contains(&t) {
            return None;
        }
    }
    if has_set_verb || before_link || had_unit {
        Some(VoiceCommand::SetTime(secs))
    } else {
        None
    }
}

fn parse_add_time(s: &[String]) -> Option<VoiceCommand> {
    const NEUTRAL: &[&str] = &[
        "the", "a", "an", "by", "to", "of", "it", "now", "some", "little", "bit", "just", "time", "timer",
        "duration", "countdown", "me", "us", "i", "we", "please", "tad", "touch", "smidge", "smidgen", "hair",
        "slightly", "only", "right", "away", "on", "for", "quick", "around", "about", "roughly", "my", "our",
        "one", "couple", "few", "two", "three",
    ];
    const UP: &[&str] = &[
        "add", "increase", "more", "extra", "another", "plus", "longer", "extend", "grant", "gimme", "give",
        "want", "need", "top", "boost", "pad", "raise", "bump", "push", "crank", "tack", "stick", "lend",
        "throw", "roll", "put", "get",
    ];
    const DOWN: &[&str] = &[
        "subtract", "deduct", "decrease", "remove", "less", "minus", "shorter", "shorten", "reduce", "cut",
        "take", "off", "trim", "shave", "chop", "knock", "drop", "pull", "dial", "back", "dock", "siphon",
    ];
    let time_words: &[&str] = &["time", "timer", "duration", "countdown"];

    if let Some((secs, start, end, _)) = find_duration(s) {
        if any(s, &["set", "change", "adjust", "target", "at", "for", "preset"]) {
            return None;
        }
        let mut up_idx: Option<usize> = None;
        let mut down_idx: Option<usize> = None;
        for (i, tok) in s.iter().enumerate() {
            if i >= start && i < end {
                continue;
            }
            let t = tok.as_str();
            if UP.contains(&t) {
                if up_idx.is_none() {
                    up_idx = Some(i);
                }
            } else if DOWN.contains(&t) {
                if down_idx.is_none() {
                    down_idx = Some(i);
                }
            } else if !NEUTRAL.contains(&t) {
                return None;
            }
        }
        let had_unit = s[start..end].iter().any(|t| is_time_unit(t));
        let has_time_noun = any(s, time_words);
        if !had_unit && !has_time_noun {
            return None;
        }
        let magnitude = secs.abs();
        let delta = match (up_idx, down_idx) {
            (Some(u), Some(d)) => {
                if u < d {
                    magnitude
                } else {
                    -magnitude
                }
            }
            (Some(_), None) => {
                if secs < 0.0 {
                    secs
                } else {
                    magnitude
                }
            }
            (None, Some(_)) => -magnitude,
            (None, None) => secs,
        };
        return Some(VoiceCommand::AddTime(delta));
    }

    if !any(s, time_words) {
        return None;
    }
    let mut up_idx: Option<usize> = None;
    let mut down_idx: Option<usize> = None;
    for (i, tok) in s.iter().enumerate() {
        let t = tok.as_str();
        if UP.contains(&t) {
            if up_idx.is_none() {
                up_idx = Some(i);
            }
        } else if DOWN.contains(&t) {
            if down_idx.is_none() {
                down_idx = Some(i);
            }
        } else if !NEUTRAL.contains(&t) {
            return None;
        }
    }
    let positive = match (up_idx, down_idx) {
        (Some(u), Some(d)) => u < d,
        (Some(_), None) => true,
        (None, Some(_)) => false,
        (None, None) => return None,
    };
    Some(VoiceCommand::AddTime(if positive { DEFAULT_TIME_STEP } else { -DEFAULT_TIME_STEP }))
}

const DAB_OBJECTS: &[&str] = &[
    "dab", "dabs", "session", "sessions", "sesh", "heat", "heating", "heater", "cycle", "bowl",
    "wax", "oil", "herb", "concentrate", "shatter", "rosin", "extract", "dabbing", "warmup",
    "it", "this", "that",
];

/// Review-only complete temperature + duration, accepted in either order and
/// with a wider set of dab/heat verbs and objects. Never clamped or truncated.
fn parse_start_specified(s: &[String]) -> Option<VoiceCommand> {
    const VERBS: &[&str] = &["start", "begin", "fire", "kick", "heat", "warm", "preheat", "crank", "run", "launch", "ignite", "commence"];
    const DETS: &[&str] = &["a", "an", "the", "my", "this", "that", "one"];
    const MODS: &[&str] = &["it", "up", "off", "new", "fresh", "quick"];
    let at = s.iter().position(|word| matches!(word.as_str(), "at" | "to"))?;
    let sep = s.iter().position(|word| word == "for")?;
    let prefix_end = at.min(sep);
    let prefix = &s[..prefix_end];
    if prefix.is_empty()
        || !prefix.iter().all(|t| {
            VERBS.contains(&t.as_str()) || DETS.contains(&t.as_str()) || DAB_OBJECTS.contains(&t.as_str()) || MODS.contains(&t.as_str())
        })
        || !prefix.iter().any(|t| VERBS.contains(&t.as_str()))
        || !prefix.iter().any(|t| DAB_OBJECTS.contains(&t.as_str()))
    {
        return None;
    }
    let (temp_slice, duration): (&[String], &[String]) = if at < sep {
        (&s[at + 1..sep], &s[sep + 1..])
    } else {
        (&s[at + 1..], &s[sep + 1..at])
    };
    let mut temp = temp_slice.to_vec();
    if temp.is_empty() || duration.is_empty() {
        return None;
    }
    let mut celsius = false;
    // Separate explicit F/C suffixes (including compact `550f` / `290c`).
    if let Some(last) = temp.last_mut() {
        let lower = last.as_str();
        if matches!(lower, "f" | "fahrenheit" | "c" | "celsius" | "centigrade") {
            celsius = matches!(lower, "c" | "celsius" | "centigrade");
            temp.pop();
        } else if let Some((number, unit)) = lower.split_at_checked(lower.len().saturating_sub(1)) {
            if matches!(unit, "f" | "c") && parse_number_literal(number).is_some() {
                celsius = unit == "c";
                *last = number.to_owned();
            }
        }
    }
    if temp.last().is_some_and(|t| matches!(t.as_str(), "degree" | "degrees" | "deg")) {
        temp.pop();
    }
    let (mut temp_f, end) = scan_number(&temp, 0)?;
    if end != temp.len() {
        // Spoken shorthand inside the temperature field: "five fifty" / "five fifty five".
        let hundreds = small_word(temp.first()?)?;
        if !(1.0..=9.0).contains(&hundreds) || end != 1 {
            return None;
        }
        let (rest, consumed) = scan_number(&temp, 1)?;
        if consumed != temp.len() || !(10.0..100.0).contains(&rest) {
            return None;
        }
        temp_f = hundreds * 100.0 + rest;
    }
    if celsius {
        temp_f = temp_f * 9.0 / 5.0 + 32.0;
    }
    if !temp_f.is_finite() || !(400.0..=590.0).contains(&temp_f) {
        return None;
    }
    if duration.iter().any(|t| t.starts_with('-') || matches!(t.as_str(), "minus" | "negative" | "more" | "extra" | "another")) {
        return None;
    }
    for unit in [TimeUnit::Second, TimeUnit::Minute, TimeUnit::Hour] {
        if duration.iter().filter_map(|t| TimeUnit::from_token(t)).filter(|u| u.seconds() == unit.seconds()).count() > 1 {
            return None;
        }
    }
    let (seconds, end, had_unit) = scan_duration(duration, 0, false)?;
    if !had_unit || end != duration.len() || !seconds.is_finite() || seconds.fract() != 0.0 || !(15.0..=120.0).contains(&seconds) {
        return None;
    }
    Some(VoiceCommand::StartDabSpecified { temp_f, duration_s: seconds as u32 })
}

/// "start a dab for 2 minutes", "fire it up for 90 seconds", "start a 2 minute
/// session". Length is the only override; temperature stays the profile's own.
fn parse_start_timed(s: &[String]) -> Option<VoiceCommand> {
    const PREFIX_ALLOWED: &[&str] = &[
        "start", "begin", "launch", "heat", "fire", "kick", "crank", "ignite", "commence", "warm",
        "preheat", "run", "roll", "do", "throw", "put", "a", "an", "the", "my", "this", "that", "one",
        "new", "fresh", "quick", "little", "short", "full", "it", "up", "off", "dab", "dabs",
        "session", "sessions", "sesh", "heating", "warmup", "dabbing", "cycle", "bowl", "wax", "oil",
        "herb", "concentrate", "shatter", "rosin", "extract",
    ];
    const VERBS: &[&str] = &[
        "start", "begin", "launch", "heat", "fire", "kick", "crank", "ignite", "commence", "warm",
        "preheat", "run", "roll", "do", "throw", "put",
    ];
    const OBJECTS: &[&str] = &[
        "dab", "dabs", "session", "sessions", "sesh", "heating", "warmup", "dabbing", "cycle", "bowl",
        "wax", "oil", "herb", "concentrate", "shatter", "rosin", "extract", "heat", "it", "this", "that", "one",
        "warm", "preheat", "fire",
    ];
    let finish = |seconds: f64| -> Option<VoiceCommand> {
        if !seconds.is_finite() || seconds <= 0.0 {
            return None;
        }
        let rounded = seconds.round();
        (1.0..=3600.0).contains(&rounded).then_some(VoiceCommand::StartDabTimed { duration_s: rounded as u32 })
    };
    if let Some(split) = s.iter().position(|t| t == "for") {
        let prefix = &s[..split];
        let rest = &s[split + 1..];
        if !prefix.is_empty()
            && all_in(prefix, PREFIX_ALLOWED)
            && prefix.iter().any(|t| VERBS.contains(&t.as_str()))
            && prefix.iter().any(|t| OBJECTS.contains(&t.as_str()))
        {
            if let Some((seconds, end, had_unit)) = scan_duration(rest, 0, false) {
                if had_unit && end == rest.len() {
                    return finish(seconds);
                }
            }
        }
    }
    // Duration before or after the object without "for": "start a 2 minute dab".
    if let Some((seconds, start, end, had_unit)) = find_duration(s) {
        if !had_unit || s[start..end].iter().any(|t| TIME_NOUNS.contains(&t.as_str())) {
            return None;
        }
        let outside = s[..start].iter().chain(s[end..].iter());
        let outside: Vec<&String> = outside.collect();
        let outside_ok = outside.iter().all(|t| PREFIX_ALLOWED.contains(&t.as_str()));
        let has_verb = outside.iter().any(|t| VERBS.contains(&t.as_str()));
        let has_object = outside.iter().any(|t| OBJECTS.contains(&t.as_str()));
        if outside_ok && has_verb && has_object {
            return finish(seconds);
        }
    }
    None
}

fn parse_start_session(s: &[String]) -> Option<VoiceCommand> {
    const VERBS: &[&str] = &[
        "start", "begin", "launch", "commence", "fire", "kick", "crank", "ignite", "warm", "preheat",
        "heat", "run", "engage", "initiate", "trigger", "do", "roll",
    ];
    const OBJECTS: &[&str] = &[
        "session", "sessions", "heat", "dab", "dabs", "heating", "dabbing", "warmup", "sesh", "cycle",
        "bowl", "wax", "oil", "herb", "concentrate", "shatter", "rosin", "extract", "heater", "it",
        "this", "that", "one", "thing", "load",
    ];
    const ALLOWED: &[&str] = &[
        "start", "begin", "launch", "new", "commence", "session", "sessions", "heat", "dab", "dabs",
        "heating", "dabbing", "warmup", "sesh", "cycle", "bowl", "wax", "oil", "herb", "concentrate",
        "shatter", "rosin", "extract", "heater", "the", "a", "an", "my", "this", "that", "fresh",
        "it", "now", "up", "off", "one", "time", "preheat", "fire", "kick", "crank", "ignite", "warm",
        "run", "engage", "initiate", "trigger", "do", "roll", "turn", "switch", "flip", "on", "right",
        "away", "thing", "load", "full", "quick",
    ];
    if !all_in(s, ALLOWED) {
        return None;
    }
    let verb_and_object = any(s, VERBS) && any(s, OBJECTS);
    let bare_words = ["start", "begin", "launch", "commence", "fire", "kick", "ignite", "preheat"];
    let bare_verb = any(s, &bare_words)
        && s.iter().all(|t| {
            bare_words.contains(&t.as_str())
                || matches!(t.as_str(), "the" | "a" | "an" | "my" | "it" | "now" | "this" | "fresh" | "new" | "up" | "off")
        });
    let heat_up = any(s, &["up"]) && any(s, &["heat", "dab", "heating", "warmup", "sesh", "session", "thing"]);
    let start_it_up = any(s, &["it"])
        && any(s, &["up", "off"])
        && s.iter().all(|t| matches!(t.as_str(), "start" | "it" | "up" | "off" | "now" | "fire" | "kick" | "warm" | "heat" | "crank" | "do"));
    let warm_up = any(s, &["warm"]) && any(s, &["up", "it"]);
    let turn_on = any(s, &["turn", "switch", "flip"]) && any(s, &["on"]) && any(s, &["heat", "dab", "session", "sesh", "heater"]);
    if verb_and_object || bare_verb || heat_up || start_it_up || warm_up || turn_on {
        Some(VoiceCommand::StartSession)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use VoiceCommand::*;

    fn assert_parse(phrases: &[&str], expected: VoiceCommand) {
        for phrase in phrases {
            assert_eq!(parse_command(phrase), Some(expected.clone()), "phrase: {phrase}");
        }
    }

    fn assert_none(phrases: &[&str]) {
        for phrase in phrases {
            assert_eq!(parse_command(phrase), None, "phrase: {phrase}");
        }
    }

    #[test]
    fn start_session_variants() {
        assert_parse(
            &[
                "start session",
                "Start the dab!",
                "begin heat",
                "start",
                "Let's start a new dab session",
                "Puffco, start heating",
                "can you start a session please",
                "heat up",
                "begin heating",
                "start a dab",
                "i want to start the session",
            ],
            StartSession,
        );
    }

    #[test]
    fn stop_session_variants() {
        assert_parse(
            &[
                "stop",
                "stop the session",
                "abort",
                "kill it",
                "end the dab",
                "cancel session",
                "STOP EVERYTHING NOW",
                "turn off the heat",
                "stop heating",
                "terminate dab session",
                "halt",
                "turn off the dab session",
            ],
            StopSession,
        );
    }

    #[test]
    fn stop_session_false_positives() {
        assert_none(&[
            "stop the music",
            "stop the video",
            "stop talking",
            "stop the timer",
            "dont stop the music",
        ]);
    }

    #[test]
    fn boost_variants() {
        assert_parse(
            &[
                "boost",
                "Boost it now",
                "full boost",
                "give me a boost",
                "max heat",
                "full power",
                "boost the heater",
                "maximum boost",
            ],
            Boost,
        );
    }

    #[test]
    fn boost_false_positives() {
        assert_none(&["boost the music", "that gave me a boost", "the booster is broken"]);
    }

    #[test]
    fn add_temp_variants() {
        assert_parse(
            &[
                "add 10 degrees",
                "add ten degrees",
                "add ten degrees fahrenheit",
                "temp up 10",
                "turn up the heat by 10",
                "add 10 degrees to the temp",
                "another 10 degrees",
                "10 degrees warmer",
                "boost temp by 10",
                "add ten degrees",
            ],
            AddTemp(10.0),
        );
        assert_parse(&["increase temperature by 15 degrees"], AddTemp(15.0));
        assert_parse(&["raise temp 5"], AddTemp(5.0));
        assert_parse(&["heat up 5 degrees"], AddTemp(5.0));
        assert_parse(&["bump temp by 2.5"], AddTemp(2.5));
        assert_parse(&["add two and a half degrees"], AddTemp(2.5));
        assert_parse(&["add a hundred degrees"], AddTemp(100.0));
        assert_parse(&["add one hundred and five degrees"], AddTemp(105.0));
    }

    #[test]
    fn subtract_temp_variants() {
        assert_parse(
            &[
                "lower the temperature by 10 degrees",
                "decrease the heat by 10 degrees",
                "cool down 10 degrees",
                "ten degrees cooler",
                "subtract ten degrees",
            ],
            AddTemp(-10.0),
        );
        assert_parse(&["subtract 5 degrees"], AddTemp(-5.0));
        assert_parse(&["minus five degrees"], AddTemp(-5.0));
        assert_parse(&["5 degrees less"], AddTemp(-5.0));
        assert_parse(&["temp down 5"], AddTemp(-5.0));
        assert_parse(&["drop temp 5"], AddTemp(-5.0));
    }

    #[test]
    fn set_temp_variants() {
        assert_parse(
            &[
                "set temp to 500",
                "Set Temp To 500!",
                "set temperature to five hundred",
                "set the temp to 500 degrees",
                "change temp to 500",
                "turn temp up to 500",
                "turn the temperature up to 500",
                "make it 500 degrees",
                "heat to 500 degrees",
                "temperature 500",
            ],
            SetTemp(500.0),
        );
        assert_parse(&["target temp 480"], SetTemp(480.0));
        assert_parse(&["set the temp to 450 degrees"], SetTemp(450.0));
        assert_parse(&["set temp to -5"], SetTemp(-5.0));
        assert_parse(&["set temp to minus 5"], SetTemp(-5.0));
        assert_parse(&["set temp to 2.5"], SetTemp(2.5));
    }

    #[test]
    fn set_temp_is_not_add_temp() {
        assert_eq!(parse_command("turn temp up to 500"), Some(SetTemp(500.0)));
        assert_eq!(parse_command("add 10 degrees to the temp"), Some(AddTemp(10.0)));
        assert_eq!(parse_command("turn down the temp to 400"), Some(SetTemp(400.0)));
    }

    #[test]
    fn temp_false_positives() {
        assert_none(&[
            "the temperature is 70 degrees",
            "its ten degrees outside",
            "add 10",
            "turn up the volume by 10",
            "add 10 minutes to the temp",
        ]);
    }

    #[test]
    fn add_time_variants() {
        assert_parse(&["add 15 seconds"], AddTime(15.0));
        assert_parse(&["add two minutes"], AddTime(120.0));
        assert_parse(&["add a minute"], AddTime(60.0));
        assert_parse(&["add one minute thirty seconds"], AddTime(90.0));
        assert_parse(&["add 1 minute and 30 seconds"], AddTime(90.0));
        assert_parse(&["add half a minute"], AddTime(30.0));
        assert_parse(&["add 2.5 minutes"], AddTime(150.0));
        assert_parse(&["add two point five minutes"], AddTime(150.0));
        assert_parse(&["more time", "add time", "give me more time", "i need more time", "a little more time", "give me 30 more seconds", "add 30 seconds to the timer"], AddTime(30.0));
        assert_parse(&["another minute", "one more minute"], AddTime(60.0));
        assert_parse(&["a minute and a half"], AddTime(90.0));
    }

    #[test]
    fn subtract_time_variants() {
        assert_parse(&["subtract 10 seconds", "take 10 seconds off", "10 seconds shorter"], AddTime(-10.0));
        assert_parse(&["remove 30 seconds"], AddTime(-30.0));
        assert_parse(&["two minutes less"], AddTime(-120.0));
        assert_parse(&["minus 5 seconds"], AddTime(-5.0));
        assert_parse(&["less time"], AddTime(-30.0));
    }

    #[test]
    fn set_time_variants() {
        assert_parse(&["set time to 90 seconds", "timer 1 minute 30 seconds", "set time 90", "set timer for 1 minute and 30 seconds"], SetTime(90.0));
        assert_parse(&["set timer to 2 minutes", "start a 2 minute timer"], SetTime(120.0));
        assert_parse(&["set a timer for 5 minutes", "timer to 5 minutes"], SetTime(300.0));
        assert_parse(&["set time to 2 minutes and 30 seconds"], SetTime(150.0));
        assert_parse(&["set time to 45"], SetTime(45.0));
        assert_parse(&["set the timer to one hour"], SetTime(3600.0));
    }

    #[test]
    fn time_false_positives() {
        assert_none(&["time", "what time is it", "stop the timer", "timer", "set time", "time flies"]);
    }

    #[test]
    fn slot_variants() {
        assert_parse(&["profile one", "select profile number one", "first profile", "load the first slot", "slot 1", "profile 1st"], SelectSlot(0));
        assert_parse(&["Profile two", "second profile", "select profile 2", "profile number two", "slot 2"], SelectSlot(1));
        assert_parse(&["select profile number three", "third slot", "profile 3", "switch to profile three"], SelectSlot(2));
        assert_parse(&["switch to profile 4", "fourth profile", "load slot four", "use profile four"], SelectSlot(3));
    }

    #[test]
    fn slot_invalid() {
        assert_none(&["profile five", "profile zero", "profile", "slot 5"]);
    }

    #[test]
    fn run_curve_variants() {
        assert_parse(
            &["run curve step down", "run the step down curve", "start the step down curve", "run curve: Step Down!"],
            RunCurve(Some("step down".into())),
        );
        assert_parse(&["run the cold start curve", "play the cold start curve", "run cold start curve"], RunCurve(Some("cold start".into())));
        assert_parse(
            &["run curve", "run the curve", "run active curve", "run the active curve", "run current curve", "start the curve"],
            RunCurve(None),
        );
    }

    #[test]
    fn stop_curve_variants() {
        assert_parse(
            &[
                "stop curve",
                "stop the curve",
                "stop the active curve",
                "stop the running curve",
                "halt curve",
                "kill the curve",
                "end the curve",
                "cancel curve",
            ],
            StopCurve,
        );
    }

    #[test]
    fn lantern_on_variants() {
        assert_parse(
            &[
                "lantern on",
                "lantern",
                "turn on the lantern",
                "turn the lantern on",
                "enable the lantern",
                "switch on the lantern",
                "lights on",
                "lantern on please",
            ],
            LanternOn,
        );
    }

    #[test]
    fn lantern_off_variants() {
        assert_parse(
            &[
                "lantern off",
                "turn off the lantern",
                "turn the lantern off",
                "kill the lantern",
                "stop the lantern",
                "shut off the lantern",
                "lights out",
                "disable the lantern",
            ],
            LanternOff,
        );
    }

    #[test]
    fn lantern_effect_variants() {
        assert_parse(
            &["lantern rainbow", "lantern mode rainbow", "set the lantern to rainbow", "turn on the rainbow lantern", "lantern: rainbow"],
            LanternSelect("rainbow".into()),
        );
        assert_parse(&["lantern disco", "switch lantern to disco"], LanternSelect("disco".into()));
        assert_parse(&["lantern campfire", "lantern camp fire", "lantern effect campfire"], LanternSelect("campfire".into()));
        assert_parse(&["lantern night light", "lantern nightlight", "set the lantern to night light"], LanternSelect("night_light".into()));
        assert_parse(&["lantern breathing", "lantern breathe"], LanternSelect("breathing".into()));
        assert_parse(&["lantern flicker", "lantern flickering"], LanternSelect("flicker".into()));
        assert_parse(&["lantern static", "lantern steady"], LanternSelect("static".into()));
        assert_parse(&["lantern waterfall", "lantern water fall"], LanternSelect("waterfall".into()));
        assert_parse(&["lantern aurora"], LanternSelect("aurora".into()));
    }

    #[test]
    fn lantern_false_positives() {
        assert_none(&["rainbow", "disco", "the lantern is pretty", "lantern effect", "set the lantern", "campfire stories are fun"]);
    }

    #[test]
    fn scan_and_disconnect() {
        assert_parse(&["scan", "scan for devices", "rescan", "re scan", "scan again", "find my dab", "start scan", "look for devices"], Scan);
        assert_parse(&["disconnect", "Disconnect the device", "disconnect from dab", "disconnect bluetooth", "disconnect the lantern"], Disconnect);
        assert_none(&["scan the room", "scanner", "disconnect the call", "reconnect"]);
    }

    #[test]
    fn open_tab_variants() {
        assert_parse(
            &["open dashboard", "open the dashboard tab", "dashboard", "go to dashboard", "show me the dashboard", "take me to dashboard"],
            OpenTab("dashboard".into()),
        );
        assert_parse(
            &["open curves", "show me the curves", "navigate to curves", "open curve studio", "open the curve studio", "curves", "switch to curves"],
            OpenTab("curves".into()),
        );
        assert_parse(&["open profiles", "switch to profiles", "show profiles", "profiles", "pull up profiles"], OpenTab("profiles".into()));
        assert_parse(&["open the lantern tab", "show the lantern", "open lantern", "go to the lantern page"], OpenTab("lantern".into()));
        assert_parse(&["open sessions", "open session history", "sessions", "open the sessions tab"], OpenTab("sessions".into()));
        assert_parse(&["open achievements", "show achievements", "achievements"], OpenTab("achievements".into()));
        assert_parse(
            &["open settings", "go to settings", "show me settings", "settings", "open preferences", "Can you please open settings?"],
            OpenTab("settings".into()),
        );
        assert_parse(&["open appearance", "show the appearance tab", "open themes", "go to the theme page"], OpenTab("appearance".into()));
    }

    #[test]
    fn open_tab_false_positives() {
        assert_none(&[
            "open the pod bay doors",
            "open profiles and settings",
            "settings are weird",
            "history of dabs",
            "profile",
            "open the music",
            "close the tab",
        ]);
    }

    #[test]
    fn hud_variants() {
        assert_eq!(parse_command("close hud"), Some(VoiceCommand::CloseHud));
        assert_eq!(parse_command("show hud"), Some(VoiceCommand::OpenHud));
        assert_eq!(parse_command("open hud"), Some(VoiceCommand::OpenHud));
        assert_eq!(parse_command("put the hud in the top left"), Some(VoiceCommand::MoveHud(HudPosition::TopLeft)));
        assert_eq!(parse_command("open hud in the bottom left"), Some(VoiceCommand::MoveHud(HudPosition::BottomLeft)));
        assert_eq!(parse_command("move hud to the top right"), Some(VoiceCommand::MoveHud(HudPosition::TopRight)));
        assert_eq!(parse_command("move hud to center"), Some(VoiceCommand::MoveHud(HudPosition::Center)));
        assert_eq!(parse_command("center hud"), Some(VoiceCommand::MoveHud(HudPosition::Center)));
    }

    #[test]
    fn hud_variants_legacy() {
        assert_parse(
            &["show hud", "open the hud", "show overlay", "show the overlay", "show heads up display", "hud on", "turn on the hud", "hud"],
            OpenHud,
        );
        assert_parse(
            &[
                "close hud",
                "hide the hud",
                "close the overlay",
                "hide overlay",
                "hud off",
                "turn off the hud",
                "dismiss overlay",
                "hide stats",
                "close the hud please",
            ],
            CloseHud,
        );
    }

    #[test]
    fn scores_variants() {
        assert_parse(
            &["show scores", "show the scores", "show live score", "live scores", "show the score", "what's the score", "display scores", "scores"],
            ShowScores,
        );
    }

    #[test]
    fn power_and_sleep() {
        assert_parse(
            &["power off", "turn off", "shut down", "shut down the device", "turn off the dab", "power down", "switch off", "turn it off"],
            PowerOff,
        );
        assert_parse(&["sleep", "go to sleep", "goodnight", "good night", "sleep mode", "put it to sleep", "enter sleep mode", "sleep dab"], Sleep);
        assert_none(&["turn off the music", "i need some sleep", "sleepy", "power", "shutdown the music"]);
    }

    #[test]
    fn mute_and_unmute_variants() {
        assert_parse(
            &["mute", "mute the mic", "mute yourself", "mute microphone", "stop listening", "mic off", "be quiet", "turn off the mic"],
            Mute,
        );
        assert_parse(
            &["unmute", "un mute", "unmute the microphone", "resume listening", "start listening", "turn on the mic", "microphone on"],
            Unmute,
        );
        assert_none(&["mute button is broken", "the microphone is expensive"]);
    }

    #[test]
    fn fillers_and_wake_words() {
        assert_parse(&["Hey Puffco, stop the session please!", "Puffco, stop the session"], StopSession);
        assert_parse(&["Puffco, open dashboard", "hey Carta open dashboard"], OpenTab("dashboard".into()));
        assert_parse(&["OK Carta, boost", "hey carta, boost"], Boost);
        assert_parse(&["Carta, add ten degrees", "Puffco add 10 degrees"], AddTemp(10.0));
        assert_parse(&["I want to stop the curve", "hey puffco stop the curve"], StopCurve);
        assert_parse(&["Carta, lantern rainbow"], LanternSelect("rainbow".into()));
        assert_parse(&["dab start session"], StartSession);
    }

    #[test]
    fn case_and_punctuation() {
        assert_parse(&["STOP!", "Stop."], StopSession);
        assert_parse(&["Add 10 degrees.", "ADD TEN DEGREES!"], AddTemp(10.0));
        assert_parse(&["add 500\u{00b0}"], AddTemp(500.0));
        assert_parse(&["set temp to 500\u{00b0}F"], SetTemp(500.0));
        assert_parse(&["Puffco... mute?"], Mute);
        assert_none(&["", "   ", "...", "please", "hey Puffco", "thank you"]);
    }

    #[test]
    fn unrecognized_chatter_is_ignored() {
        assert_none(&[
            "what's the weather",
            "hello",
            "how are the curves",
            "one two three",
            "add a profile",
            "play some music",
            "open the window",
            "turn it up",
            "the dab was great",
            "i love this lamp",
            "can we talk later",
            "five",
        ]);
    }

    #[test]
    fn temp_and_time_units_do_not_cross() {
        assert_eq!(parse_command("add 10 degrees"), Some(AddTemp(10.0)));
        assert_eq!(parse_command("add 10 seconds"), Some(AddTime(10.0)));
        assert_eq!(parse_command("add 2 minutes"), Some(AddTime(120.0)));
        assert_none(&["add 10 minutes to the temp"]);
    }

    #[test]
    fn negative_and_decimal_temps() {
        assert_parse(&["add -5 degrees"], AddTemp(-5.0));
        assert_parse(&["set temp to -5"], SetTemp(-5.0));
        assert_parse(&["set temp to minus 5"], SetTemp(-5.0));
        assert_parse(&["add 2.5 degrees"], AddTemp(2.5));
        assert_parse(&["add 1.5 degrees"], AddTemp(1.5));
    }

    #[test]
    fn number_words_basic() {
        assert_eq!(parse_number_words("ten"), Some(10.0));
        assert_eq!(parse_number_words("zero"), Some(0.0));
        assert_eq!(parse_number_words("twenty five"), Some(25.0));
        assert_eq!(parse_number_words("twenty-five"), Some(25.0));
        assert_eq!(parse_number_words("ninety nine"), Some(99.0));
        assert_eq!(parse_number_words("forty two"), Some(42.0));
        assert_eq!(parse_number_words("nineteen"), Some(19.0));
        assert_eq!(parse_number_words("Fifteen"), Some(15.0));
    }

    #[test]
    fn number_words_large() {
        assert_eq!(parse_number_words("five hundred"), Some(500.0));
        assert_eq!(parse_number_words("one hundred and five"), Some(105.0));
        assert_eq!(parse_number_words("one hundred five"), Some(105.0));
        assert_eq!(parse_number_words("two hundred fifty"), Some(250.0));
        assert_eq!(parse_number_words("one thousand nine hundred ninety nine"), Some(1999.0));
        assert_eq!(parse_number_words("two thousand five"), Some(2005.0));
        assert_eq!(parse_number_words("five thousand"), Some(5000.0));
        assert_eq!(parse_number_words("a hundred"), Some(100.0));
        assert_eq!(parse_number_words("hundred"), Some(100.0));
        assert_eq!(parse_number_words("five hundred thousand"), Some(500_000.0));
    }

    #[test]
    fn number_words_decimals_and_fractions() {
        assert_eq!(parse_number_words("half"), Some(0.5));
        assert_eq!(parse_number_words("a half"), Some(0.5));
        assert_eq!(parse_number_words("quarter"), Some(0.25));
        assert_eq!(parse_number_words("two and a half"), Some(2.5));
        assert_eq!(parse_number_words("one and a quarter"), Some(1.25));
        assert_eq!(parse_number_words("point five"), Some(0.5));
        assert_eq!(parse_number_words("two point five"), Some(2.5));
        assert_eq!(parse_number_words("zero point two five"), Some(0.25));
        assert_eq!(parse_number_words("2.5"), Some(2.5));
        assert_eq!(parse_number_words("42"), Some(42.0));
        assert_eq!(parse_number_words("1,000"), Some(1000.0));
    }

    #[test]
    fn number_words_signed() {
        assert_eq!(parse_number_words("minus five"), Some(-5.0));
        assert_eq!(parse_number_words("negative ten"), Some(-10.0));
        assert_eq!(parse_number_words("-5"), Some(-5.0));
        assert_eq!(parse_number_words("-2.5"), Some(-2.5));
        assert_eq!(parse_number_words("minus negative ten"), None);
        assert_eq!(parse_number_words("minus -5"), None);
        assert_eq!(parse_number_words("50%"), None);
        assert!(parse_number_words(&"9".repeat(400)).is_none());
    }

    #[test]
    fn number_words_rejects_non_numbers() {
        assert_eq!(parse_number_words(""), None);
        assert_eq!(parse_number_words("ten degrees"), None);
        assert_eq!(parse_number_words("five six"), None);
        assert_eq!(parse_number_words("abc"), None);
        assert_eq!(parse_number_words("million"), None);
        assert_eq!(parse_number_words("minus"), None);
        assert_eq!(parse_number_words("point"), None);
        assert_eq!(parse_number_words("1st"), None);
        assert_eq!(parse_number_words("a"), None);
    }

    #[test]
    fn default_time_step_constant() {
        assert_eq!(DEFAULT_TIME_STEP, 30.0);
        assert_eq!(parse_command("more time"), Some(AddTime(DEFAULT_TIME_STEP)));
        assert_eq!(parse_command("less time"), Some(AddTime(-DEFAULT_TIME_STEP)));
    }

    #[test]
    fn specified_start_is_complete_review_only_without_clamping_or_unit_confusion() {
        assert_parse(&["start a dab at five fifty for two minutes", "start dab at 550 F for 120 seconds", "start a sesh at 550f for one minute sixty seconds"], StartDabSpecified { temp_f: 550.0, duration_s: 120 });
        assert_parse(&["start a session at 290 C for one and a half minutes", "begin a dab at 290 degrees Celsius for ninety seconds", "start dab at 290c for 90 seconds"], StartDabSpecified {temp_f: 554.0, duration_s: 90});
        assert_parse(&["start dab at five fifty five degrees Fahrenheit for 60 seconds"], StartDabSpecified {temp_f: 555.0, duration_s: 60});
        assert_none(&["start dab at 600 F for 30 seconds", "start dab at 399 F for 30 seconds", "start dab at 290 for 30 seconds", "start dab at 550 F and C for 30 seconds", "start dab at 550 F for 121 seconds", "start dab at 550 F for 14 seconds", "start dab at 550 F for 30.5 seconds", "start dab at 550 F for 90", "start dab at 550 F for one minute one minute", "start dab at 550 F for 60 seconds or stop", "don't start dab at 550 F for 60 seconds", "start dab at 550 F for minus 30 seconds"]);
    }

    #[test]
    fn status_questions_are_complete_read_only_intents() {
        for (phrases, query) in [
            (&["whats my battery", "how much battery is left", "check battery", "can you show my battery"][..], VoiceStatusQuery::Battery),
            (&["whats the temp", "what is the current temperature", "how hot is my device"], VoiceStatusQuery::Temperature),
            (&["time remaining", "how much time is left", "is my sesh running"], VoiceStatusQuery::Session),
            (&["device status", "am i connected", "which device is connected"], VoiceStatusQuery::Device),
            (&["active profile", "what slot am i on", "what profile am i on"], VoiceStatusQuery::Profile),
        ] {
            assert_parse(phrases, ReadStatus(query));
        }
        assert_none(&["battery and temp", "my battery sounds good", "what profile should i use", "show device status and disconnect", "don't check battery", "check the temperature of the oven"]);
        assert_eq!(parse_wake_phrase("Puffco, whats my battery", "puffco"), WakePhrase::Command(ReadStatus(VoiceStatusQuery::Battery)));
        assert_eq!(parse_wake_phrase("Carta, whats my battery", "puffco"), WakePhrase::NoWake);
    }

    #[test]
    fn natural_complete_aliases_cover_app_pages_hud_lights_and_status_without_substrings() {
        let pages = [
            ("take me home", "dashboard"), ("bring me back to the dashboard", "dashboard"),
            ("let me see my profiles", "profiles"), ("where are my flash profiles", "profiles"),
            ("let me edit my curves", "curves"), ("show me my heat curves", "curves"),
            ("show the light settings", "lantern"), ("show the mood lighting settings", "lantern"),
            ("show me my past sessions", "sessions"), ("show me my session history", "sessions"),
            ("show me my progress", "achievements"), ("show me what I've unlocked", "achievements"),
            ("where are the settings", "settings"), ("let me change my settings", "settings"),
            ("where are the themes", "appearance"), ("let me change the look", "appearance"),
        ];
        for (phrase, tab) in pages { assert_parse(&[phrase], OpenTab(tab.into())); }
        assert_parse(&["show the floating overlay", "bring back the HUD", "put the HUD back on screen"], OpenHud);
        assert_parse(&["get the overlay out of the way", "take the HUD off the screen"], CloseHud);
        assert_parse(&["put the HUD back in its default spot", "restore the default HUD position"], ResetHudPosition);
        assert_parse(&["put the HUD in the middle of the screen", "center the floating overlay"], MoveHud(HudPosition::Center));
        assert_parse(&["turn the LEDs on", "turn on the mood lighting"], LanternOn);
        assert_parse(&["turn off the LEDs", "turn off the mood lighting"], LanternOff);
        assert_parse(&["make the mood lighting brighter", "give me brighter lights"], BrightnessUp);
        assert_parse(&["give me dimmer lights", "make the mood lighting dimmer"], BrightnessDown);
        assert_parse(&["make the lights rainbow", "give me rainbow lights", "set the mood lighting to rainbow"], LanternSelect("rainbow".into()));
        assert_parse(&["speed the lights up a little", "make the light animation go faster"], LedSpeedUp);
        assert_parse(&["slow the lights down a little", "make the light animation go slower"], LedSpeedDown);
        for (phrase, query) in [("how's my battery", VoiceStatusQuery::Battery), ("how hot is the chamber", VoiceStatusQuery::Temperature), ("how much longer on my sesh", VoiceStatusQuery::Session), ("which device am I using", VoiceStatusQuery::Device), ("which slot is selected", VoiceStatusQuery::Profile)] { assert_parse(&[phrase], ReadStatus(query)); }
        assert_none(&["I said take me home yesterday", "don't take me home", "show me the floating overlay and start", "do not turn the leds on", "light it up", "give me a hit", "make the lights rainbow or blue", "I had a dab", "how much more juice should i buy", "how hot is my oven", "turn on the mood lighting and start"]);
    }

    #[test]
    fn small_explicit_hud_relative_moves_are_bounded_and_targeted() {
        assert_parse(&["nudge hud up", "move overlay up a bit", "move HUD up a little"], NudgeHud { dx: 0, dy: -24 });
        assert_parse(&["nudge overlay right", "move HUD right a bit"], NudgeHud { dx: 24, dy: 0 });
        assert_none(&["move the window up", "move HUD up and down", "move HUD up a ton", "don't move HUD up", "move HUD left", "move HUD up", "nudge HUD left by"]);
        assert_parse(&["reset overlay position"], ResetHudPosition);
    }

    #[test]
    fn set_brightness_variants() {
        assert_parse(
            &[
                "set brightness to 150",
                "Set Brightness To 150!",
                "set the brightness to one hundred fifty",
                "change the led brightness to 150",
                "adjust brightness 150",
            ],
            SetBrightness(150),
        );
        assert_parse(&["brightness 80", "Brightness 80!", "set brightness to 80", "led brightness 80", "set the brightness to eighty"], SetBrightness(80));
        assert_parse(&["brightness 38", "set brightness to 38"], SetBrightness(38));
        assert_parse(&["brightness 255", "set brightness 255"], SetBrightness(255));
        assert_parse(&["brightness 0"], SetBrightness(0));
        assert_parse(&["brightness 50 percent", "brightness 50%", "brightness fifty per cent", "half brightness"], SetBrightness(128));
        assert_parse(&["brightness 100 percent", "max brightness", "full brightness"], SetBrightness(255));
        assert_parse(&["brightness zero percent", "minimum brightness"], SetBrightness(0));
        assert_parse(&["brightness 20 percent"], SetBrightness(51));
    }

    #[test]
    fn set_brightness_false_positives() {
        assert_none(&["brightness", "set brightness", "the brightness is nice", "brightness 300", "brightness -5", "brightness 80 degrees", "brightness 150 percent", "brightness percent 50", "brightness 20 percent percent", "brightness 50 out of", "brightness -10%", "set temp to 50%"]);
        assert_eq!(parse_command("brightness up"), Some(BrightnessUp));
        assert_eq!(parse_command("brightness down"), Some(BrightnessDown));
        assert_eq!(parse_command("set temp to 500"), Some(SetTemp(500.0)));
    }

    #[test]
    fn brightness_up_variants() {
        assert_parse(
            &["brighter", "brightness up", "brighten", "make it brighter", "turn up the lights", "increase brightness", "raise the brightness", "a little brighter now"],
            BrightnessUp,
        );
    }

    #[test]
    fn brightness_down_variants() {
        assert_parse(
            &["dimmer", "brightness down", "dim the lights", "turn the lights down", "lower brightness", "decrease brightness", "make the lights dimmer", "take the lights down"],
            BrightnessDown,
        );
        assert_parse(&["dim", "dim it"], BrightnessDown);
        assert_none(&["the lights", "lower the heat", "turn down the temperature"]);
    }

    #[test]
    fn led_speed_variants() {
        assert_parse(
            &["faster", "speed up the lights", "speed up", "make the lights faster", "faster lights", "turn up the speed on the lantern", "quicker"],
            LedSpeedUp,
        );
        assert_parse(
            &["slower", "slow down the lights", "slow the lights down", "speed down the lights", "slow down", "make the lantern slower", "reduce the led speed"],
            LedSpeedDown,
        );
    }

    #[test]
    fn led_speed_false_positives() {
        assert_none(&["slow", "speed", "the lights", "quick", "fast", "run faster to the store"]);
        assert_eq!(parse_command("boost"), Some(Boost));
        assert_eq!(parse_command("temp up 10"), Some(AddTemp(10.0)));
    }

    #[test]
    fn run_led_show_variants() {
        assert_parse(&["run show chill vibe", "run the chill vibe show", "play chill vibe show", "Run Show: Chill Vibe!"], RunLedShow(Some("chill vibe".into())));
        assert_parse(&["start led show party mode", "run led show party mode", "play the party mode show", "run the led show party mode"], RunLedShow(Some("party mode".into())));
        assert_parse(&["play the aurora show", "run aurora show"], RunLedShow(Some("aurora".into())));
        assert_parse(
            &["run led show", "run the led show", "start show", "play show", "put on a light show", "run active show", "run the current led show"],
            RunLedShow(None),
        );
    }

    #[test]
    fn run_led_show_false_positives() {
        assert_none(&["at the show", "the show was great", "run the lights", "show me the show", "the show"]);
        assert_eq!(parse_command("show hud"), Some(OpenHud));
        assert_eq!(parse_command("show scores"), Some(ShowScores));
        assert_eq!(parse_command("show me the lantern"), Some(OpenTab("lantern".into())));
    }

    #[test]
    fn stop_led_show_variants() {
        assert_parse(
            &["stop the led show", "stop show", "stop the light show", "end the show", "halt led show", "cancel the running show", "stop the lantern sequence"],
            StopLedShow,
        );
        assert_eq!(parse_command("stop the lantern"), Some(LanternOff));
        assert_eq!(parse_command("stop"), Some(StopSession));
        assert_none(&["stop the music", "pause the music", "show"]);
    }

    #[test]
    fn auto_session_glow_variants() {
        assert_parse(
            &["session glow on", "turn session glow on", "auto session glow on", "enable session glow", "turn on the session glow", "automatic session glow on"],
            AutoSessionGlow(true),
        );
        assert_parse(
            &["session glow off", "turn the session glow off", "auto session glow off", "disable session glow", "switch off session glow", "auto session glow disable"],
            AutoSessionGlow(false),
        );
    }

    #[test]
    fn auto_session_glow_false_positives() {
        assert_none(&["session glow", "glow", "toggle session glow", "the glow is nice"]);
        assert_eq!(parse_command("turn on the lights"), Some(LanternOn));
        assert_eq!(parse_command("lights on"), Some(LanternOn));
        assert_eq!(parse_command("turn off the lights"), Some(LanternOff));
        assert_eq!(parse_command("stop the session"), Some(StopSession));
    }

    #[test]
    fn set_palette_variants() {
        assert_parse(&["lantern palette ocean", "set palette to ocean", "palette ocean", "led palette ocean", "lantern palette ocean mode"], SetPalette("ocean".into()));
        assert_parse(&["set palette to neon", "lantern palette neon", "change the palette to neon", "set the lantern palette to neon"], SetPalette("neon".into()));
        assert_parse(&["set the lantern palette to deep sea", "lantern palette deep sea"], SetPalette("deep sea".into()));
        assert_parse(&["set color palette to fire"], SetPalette("fire".into()));
    }

    #[test]
    fn set_palette_false_positives() {
        assert_none(&["palette", "set palette", "the palette is nice", "set palette to the", "lantern palette to the"]);
        assert_eq!(parse_command("set the lantern to rainbow"), Some(LanternSelect("rainbow".into())));
        assert_eq!(parse_command("lantern rainbow"), Some(LanternSelect("rainbow".into())));
    }

    #[test]
    fn lantern_new_effect_variants() {
        assert_parse(&["lantern pulse", "lantern pulsing", "set the lantern to pulse"], LanternSelect("pulse".into()));
        assert_parse(&["lantern strobe", "lantern strobing", "switch the lights to strobe"], LanternSelect("strobe".into()));
        assert_parse(&["lantern fireworks", "lantern firework", "lantern fire works"], LanternSelect("fireworks".into()));
        assert_parse(&["lantern meteor", "lantern meteors", "lantern shooting star", "turn on the meteor lantern"], LanternSelect("meteor".into()));
        assert_parse(&["lantern tide", "lantern tidal", "lantern wave", "lantern waves"], LanternSelect("tide".into()));
        assert_parse(&["lantern glitter", "lantern sparkle", "lantern shimmer", "lantern glittering"], LanternSelect("glitter".into()));
    }

    #[test]
    fn lantern_effect_covers_all_fifteen_kinds() {
        let expected = [
            ("static", "lantern static"),
            ("breathing", "lantern breathing"),
            ("flicker", "lantern flicker"),
            ("campfire", "lantern campfire"),
            ("night_light", "lantern night light"),
            ("rainbow", "lantern rainbow"),
            ("waterfall", "lantern waterfall"),
            ("disco", "lantern disco"),
            ("aurora", "lantern aurora"),
            ("pulse", "lantern pulse"),
            ("strobe", "lantern strobe"),
            ("fireworks", "lantern fireworks"),
            ("meteor", "lantern meteor"),
            ("tide", "lantern tide"),
            ("glitter", "lantern glitter"),
        ];
        assert_eq!(expected.len(), 15);
        for (id, phrase) in expected {
            assert_eq!(parse_command(phrase), Some(LanternSelect(id.to_string())), "phrase: {phrase}");
            let spaced = format!("lantern {}", id.replace('_', " "));
            assert_eq!(parse_command(&spaced), Some(LanternSelect(id.to_string())), "phrase: {spaced}");
        }
    }

    #[test]
    fn led_commands_keep_existing_priorities_and_are_deterministic() {
        let cases = [
            ("turn off the lights", LanternOff),
            ("stop the lantern", LanternOff),
            ("turn on the lantern", LanternOn),
            ("stop the curve", StopCurve),
            ("run the active curve", RunCurve(None)),
            ("run curve step down", RunCurve(Some("step down".into()))),
            ("boost", Boost),
            ("show scores", ShowScores),
            ("show hud", OpenHud),
        ];
        for (phrase, expected) in cases {
            assert_eq!(parse_command(phrase), Some(expected), "phrase: {phrase}");
        }
        for phrase in [
            "brightness 80",
            "brighter",
            "dimmer",
            "faster",
            "slower",
            "run show chill vibe",
            "stop the led show",
            "session glow on",
            "lantern palette ocean",
            "lantern pulse",
        ] {
            let first = parse_command(phrase);
            assert!(first.is_some(), "phrase: {phrase}");
            for _ in 0..3 {
                assert_eq!(parse_command(phrase), first, "non-deterministic phrase: {phrase}");
            }
        }
        assert_eq!(parse_command("Puffco, set brightness to 150 please!"), Some(SetBrightness(150)));
        assert_eq!(parse_command("Hey Carta, run show chill vibe"), Some(RunLedShow(Some("chill vibe".into()))));
        assert_eq!(parse_command("OK Puffco, session glow off"), Some(AutoSessionGlow(false)));
        assert_eq!(parse_command("Puffco, set palette to neon"), Some(SetPalette("neon".into())));
    }
    #[test]
    fn wake_catalog_exposes_selectable_words() {
        assert_eq!(wake_word(DEFAULT_WAKE_WORD).unwrap().label, "Puffco");
        assert_eq!(wake_word("carta").unwrap().label, "Carta");
        assert!(wake_word("nope").is_none());
        // Every selectable wake word is also recognized by the ungated legacy parser.
        for wake in WAKE_WORDS {
            assert!(WAKE_NAMES.contains(&wake.id) || wake.aliases.contains(&wake.id));
            for alias in wake.aliases {
                assert!(WAKE_NAMES.contains(alias), "alias {alias} missing from WAKE_NAMES");
                assert!(parse_command(&format!("{alias} boost")).is_some(), "alias {alias}");
            }
        }
    }

    #[test]
    fn wake_gate_requires_the_leading_wake_word() {
        use WakePhrase::*;
        // Commands without the wake word never pass the gate, even valid ones.
        for phrase in ["boost", "stop", "start session", "mute", "open dashboard", "Puffco", "stop the music"] {
            assert_eq!(parse_wake_phrase(phrase, "Puffco"), if phrase == "Puffco" { WakeOnly } else { NoWake }, "phrase: {phrase}");
        }
        assert_eq!(parse_wake_phrase("Puffco, boost", "Puffco"), Command(Boost));
        assert_eq!(parse_wake_phrase("Hey Puffco, stop the session please!", "Puffco"), Command(StopSession));
        assert_eq!(parse_wake_phrase("okay puffco add ten degrees", "Puffco"), Command(AddTemp(10.0)));
        assert_eq!(parse_wake_phrase("hey puffco stop the curve", "Puffco"), Command(StopCurve));
        assert_eq!(parse_wake_phrase("Puffco please open dashboard", "Puffco"), Command(OpenTab("dashboard".into())));
        assert_eq!(parse_wake_phrase("Puffco, um, boost", "Puffco"), Command(Boost));
        // The speech after the wake word is parsed on its own, not by finding keywords anywhere.
        assert_eq!(parse_wake_phrase("Puffco stop the music", "Puffco"), Unparsed);
        assert_eq!(parse_wake_phrase("Puffco, add a profile", "Puffco"), Unparsed);
    }

    #[test]
    fn strict_brand_split_words_and_visible_page_names() {
        use VoiceCommand::OpenTab;
        use WakePhrase::{Command, NoWake, Unparsed, WakeOnly};
        for spelling in ["Puffco", "puff co", "puff-co", "Puff Coo"] {
            assert_eq!(parse_wake_phrase(spelling, "puffco"), WakeOnly, "{spelling}");
            assert_eq!(parse_wake_phrase(&format!("hey {spelling}, open control deck"), "puffco"), Command(OpenTab("dashboard".into())));
            assert_eq!(parse_wake_phrase(&format!("{spelling}, open HUD"), "carta"), NoWake);
        }
        for spelling in ["Carta", "car ta", "car tah"] {
            assert_eq!(parse_wake_phrase(spelling, "carta"), WakeOnly, "{spelling}");
            assert_eq!(parse_wake_phrase(&format!("{spelling}, open mood lights"), "carta"), Command(OpenTab("lantern".into())));
            assert_eq!(parse_wake_phrase(&format!("{spelling}, open HUD"), "puffco"), NoWake);
        }
        assert_eq!(parse_command("open heat curve studio"), Some(OpenTab("curves".into())));
        assert_eq!(parse_command("open flash profiles"), Some(OpenTab("profiles".into())));
        for invalid in ["puff", "puff company open hud", "car", "car talk open hud", "puffin open hud"] {
            assert_eq!(parse_wake_phrase(invalid, "puffco"), NoWake, "{invalid}");
            assert_eq!(parse_wake_phrase(invalid, "carta"), NoWake, "{invalid}");
        }
        assert_eq!(parse_wake_phrase("Puffco open control deck and start", "puffco"), Unparsed);
    }

    #[test]
    fn wake_gate_respects_the_selected_wake_word() {
        use WakePhrase::*;
        assert_eq!(parse_wake_phrase("Carta, boost", "carta"), Command(Boost));
        assert_eq!(parse_wake_phrase("Puffco, boost", "carta"), NoWake);
        assert_eq!(parse_wake_phrase("Carta, boost", "puffco"), NoWake);
        assert_eq!(parse_wake_phrase("Hey Carta, boost", "carta"), Command(Boost));
        assert_eq!(parse_wake_phrase("carta start session", "carta"), Command(StartSession));
        assert_eq!(parse_wake_phrase("Puffco, boost", "carta"), NoWake);
        assert_eq!(parse_wake_phrase("Carta, boost", "puffco"), NoWake);
        // Unknown ids are treated as custom wake words.
        assert_eq!(parse_wake_phrase("missing, boost", "missing"), Command(Boost));
        assert_eq!(parse_wake_phrase("Puffco, boost", "missing"), NoWake);
    }

    #[test]
    fn wake_gate_wake_only_phrases_with_fillers() {
        use WakePhrase::*;
        for phrase in ["Puffco", "Puffco!", "Hey Puffco", "Hey, Puffco...", "please Puffco", "OK Puffco please", "hey puffco"] {
            assert_eq!(parse_wake_phrase(phrase, "Puffco"), WakeOnly, "phrase: {phrase}");
        }
        for phrase in ["Carta", "okay carta"] {
            assert_eq!(parse_wake_phrase(phrase, "carta"), WakeOnly, "phrase: {phrase}");
        }
        assert_eq!(parse_wake_phrase("Puffco", "dab"), NoWake);
        assert_eq!(parse_wake_phrase("hello", "Puffco"), NoWake);
        assert_eq!(parse_wake_phrase("", "Puffco"), NoWake);
    }
    #[test]
    fn all_nine_hud_anchors_are_exact_and_conflicts_rejected() {
        use HudPosition::*;
        for (phrase, anchor) in [("top left", TopLeft), ("top center", TopCenter),
            ("top right", TopRight), ("middle left", MiddleLeft), ("center", Center),
            ("middle right", MiddleRight), ("bottom left", BottomLeft),
            ("bottom center", BottomCenter), ("bottom right", BottomRight)] {
            let command = VoiceCommand::MoveHud(anchor);
            for prefix in ["move hud to the ", "open hud in the ", "put the hud in the "] {
                let input = format!("{prefix}{phrase}");
                assert_eq!(parse_command(&input), Some(command.clone()));
                assert_eq!(parse_wake_phrase(&format!("Puffco, {input}"), "Puffco"), WakePhrase::Command(command.clone()));
            }
        }
        for ambiguous in ["move hud left", "move hud to upper bottom center", "move hud left right center", "move hud top center left", "move hud center and start"] {
            assert_eq!(parse_command(ambiguous), None, "{ambiguous}");
        }
        assert_eq!(parse_command("move the hud to the center left"), Some(VoiceCommand::MoveHud(MiddleLeft)));
        assert_eq!(parse_command("move the hud two pixels to the left"), Some(VoiceCommand::NudgeHud { dx:-2, dy:0 }));
    }

    #[test]
    fn hud_pixel_movement_variants() {
        assert_parse(
            &[
                "move the hud 2 pixels to the left",
                "move the hud 2 pixels left",
                "move hud left 2 pixels",
                "move the hud to the left 2 pixels",
                "move the hud left by 2 pixels",
                "nudge hud left 2",
                "shift the hud two pixels leftwards",
                "push hud 2 px to the left",
                "slide the hud 2 pixels to the left",
                "Puffco, move the HUD 2 pixels to the left",
            ],
            NudgeHud { dx: -2, dy: 0 },
        );
        assert_parse(&["move hud up 5 pixels", "nudge the hud up 5", "Puffco, move hud up 5 pixels", "move hud 5 pixels up"], NudgeHud { dx: 0, dy: -5 });
        assert_parse(&["nudge hud right 10", "move the hud 10 pixels to the right"], NudgeHud { dx: 10, dy: 0 });
        assert_parse(&["move hud down 25 pixels", "shift the hud downward twenty five pixels"], NudgeHud { dx: 0, dy: 25 });
        assert_parse(&["Puffco, reset hud position", "reset hud", "reset the hud placement"], ResetHudPosition);
        // Pixel moves never steal preset placement phrases or unrelated speech.
        assert_parse(&["move the hud to the top left", "put the hud in the top left"], MoveHud(HudPosition::TopLeft));
        assert_parse(&["put the hud in the bottom right"], MoveHud(HudPosition::BottomRight));
        assert_parse(&["open hud in the bottom left"], MoveHud(HudPosition::BottomLeft));
        assert_none(&[
            "move hud 0 pixels left",
            "move hud 5000 pixels left",
            "move hud 2.5 pixels left",
            "move hud left",
            "move the map 2 pixels left",
            "reset hud and start",
            "move hud 2 pixels left and up",
        ]);
        assert_eq!(parse_wake_phrase("Puffco move the hud 2 pixels to the left", "Puffco"), WakePhrase::Command(NudgeHud { dx: -2, dy: 0 }));
        assert_eq!(parse_wake_phrase("move the hud 2 pixels to the left", "Puffco"), WakePhrase::NoWake);
    }

    #[test]
    fn timed_dab_variants_and_limits() {
        assert_parse(
            &[
                "start a dab for 2 minutes",
                "start dab for 2 minutes",
                "start a dab for two minutes",
                "start the session for 2 minutes",
                "start a session for 120 seconds",
                "Puffco, start a dab for 2 minutes",
            ],
            StartDabTimed { duration_s: 120 },
        );
        assert_parse(&["start a dab for 90 seconds", "start dab for ninety seconds", "begin a session for 1 minute 30 seconds"], StartDabTimed { duration_s: 90 });
        assert_parse(&["start a dab for 1 minute", "heat up for 60 seconds", "start dabbing for one minute"], StartDabTimed { duration_s: 60 });
        // Out-of-range lengths parse; the label and host clamp them to 15..=120 s.
        assert_parse(&["start a dab for 10 seconds"], StartDabTimed { duration_s: 10 });
        assert_parse(&["start a dab for 30 seconds"], StartDabTimed { duration_s: 30 });
        assert_eq!(parse_command("start a dab for 5 minutes"), Some(StartDabTimed { duration_s: 300 }));
        assert_eq!(crate::clamp_dab_duration(300), 120);
        // Plain start commands are unchanged and never carry a duration.
        assert_parse(&["start", "start a dab", "start session", "start heating", "heat it up", "heat up", "start it up", "start it up now"], StartSession);
        assert_none(&[
            "start a dab for",
            "start a dab for long",
            "start a dab for 2",
            "for 2 minutes",
            "start a dab for 4 hours",
            "start a dab for 0 seconds",
        ]);
    }
    #[test]
    fn bare_quick_corrections_parse_as_bounded_review_deltas() {
        assert_eq!(parse_command("cooler"), Some(VoiceCommand::AddTemp(-5.0)));
        assert_eq!(parse_command("make it a little cooler"), Some(VoiceCommand::AddTemp(-5.0)));
        assert_eq!(parse_command("shorter"), Some(VoiceCommand::AddTime(-DEFAULT_TIME_STEP)));
        assert_eq!(parse_command("make it shorter"), Some(VoiceCommand::AddTime(-DEFAULT_TIME_STEP)));
        assert_eq!(parse_command("use the second profile"), Some(VoiceCommand::SelectSlot(1)));
        assert_eq!(parse_command("cooler please"), Some(VoiceCommand::AddTemp(-5.0)));
    }


    #[test]
    fn dialect_slang_and_looser_phrasings_expand_commands() {
        assert_parse(&[
            "fire it up", "kick it off", "warm it up", "preheat the dab", "start a sesh",
            "could you go ahead and fire it up", "let's do a dab", "turn on the heat", "crank up a session",
            "ignite the heater",
        ], StartSession);
        assert_parse(&[
            "cut the heat", "kill the sesh", "shut off the heater", "turn everything off", "cease the dab",
            "douse the heater", "extinguish the dab", "drop it", "pause the session",
        ], StopSession);
        assert_parse(&[
            "send it", "full send", "send it to the moon", "max it out", "nuke it", "crank it to eleven",
            "give it everything", "full beans", "all the way up", "redline it", "full turbo",
        ], Boost);
        assert_parse(&["kill the power", "flip the device off", "shut it down", "power it down"], PowerOff);
        assert_parse(&["nighty night", "go to bed", "rest mode", "put the dab to bed"], Sleep);
        assert_parse(&["hunt for devices", "seek nearby devices", "kick off a scan", "pair new device", "find my rig"], Scan);
        assert_parse(&["unpair the device", "sever the link", "cut the connection", "turn off bluetooth", "drop the bluetooth link", "kill the pairing"], Disconnect);
        assert_parse(&["switch over to preset two"], SelectSlot(1));
        assert_parse(&["grab loadout three"], SelectSlot(2));
        assert_parse(&["flip to slot 4"], SelectSlot(3));
        assert_parse(&["jump to profile one"], SelectSlot(0));
        assert_parse(&["engage the step down curve"], RunCurve(Some("step down".into())));
        assert_parse(&["kick the cold start curve"], RunCurve(Some("cold start".into())));
        assert_parse(&["spin the active curve", "trigger the curve"], RunCurve(None));
        assert_parse(&["cease the curve", "cut the curve", "ditch the curve"], StopCurve);
        for (phrase, tab) in [
            ("take me over to settings", "settings"),
            ("hop on over to history", "sessions"),
            ("open prefs", "settings"),
            ("show awards", "achievements"),
            ("bring up the theme page", "appearance"),
            ("open lighting", "lantern"),
            ("show the color page", "appearance"),
            ("find options", "settings"),
            ("check the logs please", "sessions"),
            ("view the control deck tab", "dashboard"),
        ] {
            assert_eq!(parse_command(phrase), Some(OpenTab(tab.into())), "phrase: {phrase}");
        }
    }

    #[test]
    fn dialect_slang_and_looser_phrasings_expand_controls() {
        assert_parse(&["turn temp up to 500", "take the temp up to 500"], SetTemp(500.0));
        assert_eq!(parse_command("crank the temperature to 480"), Some(SetTemp(480.0)));
        assert_eq!(parse_command("bring the heat to 450"), Some(SetTemp(450.0)));
        assert_eq!(parse_command("keep the temp at 460"), Some(SetTemp(460.0)));
        assert_parse(&["crank the heat up by ten", "push the temp up 10"], AddTemp(10.0));
        assert_eq!(parse_command("kick it up 15 degrees"), Some(AddTemp(15.0)));
        assert_parse(&["pull the temp down 10", "chill the heat by 10"], AddTemp(-10.0));
        assert_eq!(parse_command("pull the temp down 10"), Some(AddTemp(-10.0)));
        assert_eq!(parse_command("dial back the heat by 5"), Some(AddTemp(-5.0)));
        assert_eq!(parse_command("trim 5 degrees off the temp"), Some(AddTemp(-5.0)));
    }

    #[test]
    fn dialect_time_and_light_phrasings_are_bounded() {
        assert_eq!(parse_command("warm up for two minutes"), Some(StartDabTimed { duration_s: 120 }));
        assert_eq!(parse_command("fire it up for 90 seconds"), Some(StartDabTimed { duration_s: 90 }));
        assert_eq!(parse_command("start a 2 minute dab"), Some(StartDabTimed { duration_s: 120 }));
        assert_eq!(parse_command("run a two minute session"), Some(StartDabTimed { duration_s: 120 }));
        assert_eq!(parse_command("start a dab for 90 seconds at 500"), Some(StartDabSpecified { temp_f: 500.0, duration_s: 90 }));
        assert_eq!(parse_command("start a dab at 500 for 90 seconds"), Some(StartDabSpecified { temp_f: 500.0, duration_s: 90 }));
        assert_eq!(parse_command("fire it up to 550 for two minutes"), Some(StartDabSpecified { temp_f: 550.0, duration_s: 120 }));
        assert_eq!(parse_command("heat it at 290 c for 90 seconds"), Some(StartDabSpecified { temp_f: 554.0, duration_s: 90 }));
        assert_eq!(parse_command("throw on a five minute timer"), Some(SetTime(300.0)));
        assert_eq!(parse_command("set a countdown for 90 seconds"), Some(SetTime(90.0)));
        assert_eq!(parse_command("give me 30 extra seconds"), Some(AddTime(30.0)));
        assert_eq!(parse_command("lend me two more minutes"), Some(AddTime(120.0)));
        assert_eq!(parse_command("knock 20 seconds off"), Some(AddTime(-20.0)));
        assert_eq!(parse_command("chop a minute off the timer"), Some(AddTime(-60.0)));
        assert_eq!(parse_command("extend the timer"), Some(AddTime(DEFAULT_TIME_STEP)));
        assert_eq!(parse_command("can i get a little more time"), Some(AddTime(DEFAULT_TIME_STEP)));
        assert_parse(&["crank the lights up", "make the glow brighter"], BrightnessUp);
    }

    #[test]
    fn led_and_hud_dialect_variants_match_without_false_triggers() {
        assert_parse(&["lights to max", "lights at full", "max the lights"], SetBrightness(255));
        assert_parse(&["lights at half", "dim the lights to half"], SetBrightness(128));
        assert_parse(&["lights to zero", "lights at minimum"], SetBrightness(0));
        assert_parse(&["set the lights to 50 percent"], SetBrightness(128));
        assert_parse(&["crank the lights up", "make the glow brighter"], BrightnessUp);
        assert_parse(&["turn the lights down a notch", "dim the glow", "take the lights down"], BrightnessDown);
        assert_parse(&["speed up the glow", "get the lights moving faster", "make the glow quicker"], LedSpeedUp);
        assert_parse(&["slow the glow down", "ease the animation back"], LedSpeedDown);
        assert_parse(&["fire up the strobe lights"], LanternSelect("strobe".into()));
        assert_parse(&["set the lantern to aurora borealis"], LanternSelect("aurora".into()));
        assert_parse(&["northern lights mode"], LanternSelect("aurora".into()));
        assert_eq!(parse_command("make it twinkle"), Some(LanternSelect("glitter".into())));
        assert_eq!(parse_command("party lights"), Some(LanternSelect("disco".into())));
        assert_eq!(parse_command("give me bonfire vibes"), Some(LanternSelect("campfire".into())));
        assert_eq!(parse_command("lantern ripples"), Some(LanternSelect("tide".into())));
        assert_eq!(parse_command("lantern flames"), Some(LanternSelect("campfire".into())));
        assert_parse(&["cut the lights", "lantern down"], LanternOff);
        assert_parse(&["bring the lights back", "fire up the lantern", "wake the lights"], LanternOn);
        assert_eq!(parse_command("change the color scheme to neon"), Some(SetPalette("neon".into())));
        assert_eq!(parse_command("flip the palette to sunset"), Some(SetPalette("sunset".into())));
        assert_parse(&["sync the lights with the session", "lights follow the dab"], AutoSessionGlow(true));
        assert_eq!(parse_command("sync the lights with the session"), Some(AutoSessionGlow(true)));
        assert_eq!(parse_command("lights follow the dab"), Some(AutoSessionGlow(true)));
        assert_parse(&["cut session glow", "stop session glow"], AutoSessionGlow(false));
        assert_parse(&["kick off the chill vibe show"], RunLedShow(Some("chill vibe".into())));
        assert_parse(&["put on a light show"], RunLedShow(None));
        assert_parse(&["cut the light show", "turn off the show", "kill the light show"], StopLedShow);
        assert_parse(&["minimize the hud", "take down the hud", "kill the overlay"], CloseHud);
        assert_parse(&["summon the hud", "put the hud back", "reveal the stats"], OpenHud);
        assert_parse(&["restore the floating hud", "recenter the hud"], ResetHudPosition);
        assert_parse(&["dock the hud bottom left"], MoveHud(HudPosition::BottomLeft));
        assert_parse(&["tuck the overlay into the upper right corner"], MoveHud(HudPosition::TopRight));
        assert_eq!(parse_command("nudge the hud up a touch"), Some(NudgeHud { dx: 0, dy: -24 }));
        assert_eq!(parse_command("move the overlay 10 pixels toward the right"), Some(NudgeHud { dx: 10, dy: 0 }));
        assert_parse(&["check my points", "read the score", "what's my score"], ShowScores);
        assert_parse(&["cut the mic", "shut up", "hush", "zip it"], Mute);
        assert_parse(&["turn your mic back on", "bring the voice back", "wake up the mic"], Unmute);
    }

    #[test]
    fn flexible_status_questions_accept_dialect_wording_only() {
        for (phrase, query) in [
            ("tell me my battery percentage", VoiceStatusQuery::Battery),
            ("what's my charge left", VoiceStatusQuery::Battery),
            ("gimme the battery status", VoiceStatusQuery::Battery),
            ("battery check", VoiceStatusQuery::Battery),
            ("how warm is the atomizer", VoiceStatusQuery::Temperature),
            ("what temp is it at", VoiceStatusQuery::Temperature),
            ("how long left on the sesh", VoiceStatusQuery::Session),
            ("how much time is left on the clock", VoiceStatusQuery::Session),
            ("am i connected to bluetooth", VoiceStatusQuery::Device),
            ("is bluetooth on", VoiceStatusQuery::Device),
            ("which preset am i on", VoiceStatusQuery::Profile),
            ("what was my top dab this week", VoiceStatusQuery::WeekBest),
            ("what preset was i just on", VoiceStatusQuery::PreviousProfile),
            ("how did my last dab go", VoiceStatusQuery::LatestScore),
        ] {
            assert_eq!(parse_command(phrase), Some(ReadStatus(query)), "phrase: {phrase}");
        }
        assert_none(&[
            "how much more juice should i buy", "the temperature is 70 degrees", "show device status and disconnect",
            "check the temperature of the oven", "how hot is my oven", "my battery sounds good", "what profile should i use",
            "battery and temp", "time flies",
        ]);
    }

    #[test]
    fn negation_and_new_filler_words_never_flip_a_command() {
        assert_none(&[
            "do not send it", "don't fire it up", "never crank the lights up", "dont boost",
            "nah don't boost", "no way stop the dab", "no more time", "if you can't start a dab",
            "don't cut the heat", "not so fast", "won't shut it down", "never mind the lights",
        ]);
        assert_eq!(parse_command("okay so like fire it up please thanks"), Some(StartSession));
        assert_eq!(parse_command("alright mate go ahead and send it"), Some(Boost));
        assert_eq!(parse_wake_phrase("Hey Puffco, could you please fire it up?", "puffco"), WakePhrase::Command(StartSession));
    }

    #[test]
    fn ai_phrasebook_fallback_handles_novel_phrasings() {
        assert_eq!(parse_command("Let's get started"), Some(StartSession));
        assert_eq!(parse_command("Get the session going"), Some(StartSession));
        assert_eq!(parse_command("reveal the dashboard screen"), Some(OpenTab("dashboard".into())));
        assert_eq!(parse_command("send it to the moon"), Some(Boost));
        assert_none(&["don't let's get started", "never get the session going", "not reveal the dashboard screen", "do not send it to the moon"]);
    }

    #[test]
    fn themes_status_and_catalog_aliases_parse() {
        for (phrase, id) in [
            ("set theme to nord", "nord"), ("switch to nord theme", "nord"),
            ("change the theme to tokyo night", "tokyo-night"), ("use the dracula theme", "dracula"),
            ("make it the graphite theme", "graphite"), ("set appearance to rose quartz", "rose"),
            ("go back to the default theme", "aurora"), ("reset the theme", "aurora"),
            ("use forest mist theme", "forest"), ("switch appearance to vaporwave", "vaporwave"),
        ] {
            assert_eq!(parse_command(phrase), Some(SetTheme(id.into())), "phrase: {phrase}");
        }
        assert_parse(&["next theme", "cycle the theme", "change the theme", "next color theme"], NextTheme);
        assert_parse(&["previous theme", "last theme", "go back a theme", "previous appearance"], PreviousTheme);
        assert_none(&["theme park", "set theme to banana", "open the theme page and start"]);
        assert_eq!(parse_command("open themes"), Some(OpenTab("appearance".into())));
        assert_eq!(parse_command("open the theme page"), Some(OpenTab("appearance".into())));
        assert_parse(&["what theme is this", "whats my theme", "which theme am i using", "show current theme"], ReadStatus(VoiceStatusQuery::Theme));
    }

    #[test]
    fn app_preferences_and_accessibility_commands_parse() {
        use AppPreference as P;
        let pref = |option, on| SetPreference { option, on };
        assert_parse(&["turn on captions", "enable subtitles", "captions on"], pref(P::Captions, Some(true)));
        assert_parse(&["turn off captions", "disable subtitles", "captions off"], pref(P::Captions, Some(false)));
        assert_parse(&["captions", "toggle captions", "switch captions"], pref(P::Captions, None));
        assert_parse(&["turn on high contrast", "high contrast on", "high contrast", "enable high contrast"], pref(P::HighContrast, Some(true)));
        assert_parse(&["turn off high contrast", "disable high contrast", "low contrast"], pref(P::HighContrast, Some(false)));
        assert_parse(&["toggle high contrast", "contrast"], pref(P::HighContrast, None));
        assert_parse(&["turn on reduced motion", "enable reduced motion", "reduced motion", "reduce motion", "less motion"], pref(P::ReducedMotion, Some(true)));
        assert_parse(&["turn off reduced motion", "disable reduced motion"], pref(P::ReducedMotion, Some(false)));
        assert_parse(&["toggle reduced motion", "motion"], pref(P::ReducedMotion, None));
        assert_parse(&["turn off animations", "disable animations", "stop animations", "reduce animations"], pref(P::ReducedMotion, Some(true)));
        assert_parse(&["turn on animations", "enable animations"], pref(P::ReducedMotion, Some(false)));
        assert_parse(&["toggle animations"], pref(P::ReducedMotion, None));
        assert_parse(&["turn on large hud", "make the hud bigger", "large hud", "big hud"], pref(P::LargeHud, Some(true)));
        assert_parse(&["turn off large hud", "make the hud smaller", "compact hud"], pref(P::LargeHud, Some(false)));
        assert_parse(&["toggle large hud"], pref(P::LargeHud, None));
        assert_parse(&["turn on ambient particles", "enable particles", "ambient on"], pref(P::Ambient, Some(true)));
        assert_parse(&["turn off ambient particles", "particles off"], pref(P::Ambient, Some(false)));
        assert_parse(&["toggle ambient", "ambient"], pref(P::Ambient, None));
        assert_parse(&["be funny", "turn on humor", "tell jokes", "more humor", "make me laugh"], pref(P::Humor, Some(true)));
        assert_parse(&["stop jokes", "turn off humor", "be serious", "less humor"], pref(P::Humor, Some(false)));
        assert_parse(&["toggle humor", "humor", "jokes"], pref(P::Humor, None));
        assert_none(&["the captions were funny", "stop talking", "move the hud up", "light it up", "do not turn on captions", "never be funny", "turn on captions and humor"]);
    }

    #[test]
    fn text_reply_style_and_utility_app_actions_parse() {
        use HistoryFilterVoice as F;
        assert_parse(&["small text", "compact text", "make the text smaller", "decrease text size", "compact typography"], SetTextSize(1));
        assert_parse(&["large text", "bigger text", "increase text size", "make my text bigger", "large font"], SetTextSize(2));
        assert_parse(&["normal text", "reset text size", "standard text", "default typography"], SetTextSize(0));
        assert_parse(&["short replies", "keep it brief", "give short answers", "make replies shorter", "concise replies"], SetReplyLength(1));
        assert_parse(&["normal replies", "reset reply length", "standard answers"], SetReplyLength(0));
        assert_parse(&["detailed replies", "more detail", "longer answers", "full answers", "verbose replies"], SetReplyLength(2));
        assert_none(&["shortest", "text", "reply"]);
        assert_eq!(parse_command("make it shorter"), Some(AddTime(-DEFAULT_TIME_STEP)));
        assert_parse(&["open the device picker", "show device picker", "change device", "switch devices", "choose a device", "connect device", "manage devices"], OpenDevicePicker);
        assert_parse(&["show shortcuts", "keyboard shortcuts", "what can i say", "help", "voice help", "list commands", "shortcut sheet", "what commands can i use"], ShowShortcuts);
        assert_parse(&["open the command palette", "command palette", "quick actions", "search commands", "show quick actions"], OpenCommandPalette);
        assert_parse(&["close dialog", "dismiss the popup", "close the modal", "dismiss this dialog"], CloseDialog);
        assert_parse(&["show daily challenge", "open daily challenge", "daily challenge", "daily", "check daily progress", "open challenges", "show weekly challenge", "monthly challenges"], ShowDailyChallenge);
        assert_parse(&["replay last session", "open last session", "show latest session", "replay last dab", "last session replay", "open recent dab"], OpenLastSession);
        assert_parse(&["show profile sessions", "profile history", "show history for profiles", "filter history to profiles"], FilterHistory(F::Profiles));
        assert_parse(&["show curve sessions", "curve history", "show history for curves", "filter history to curves"], FilterHistory(F::Curves));
        assert_parse(&["show all sessions", "all history", "show all history", "all sessions"], FilterHistory(F::All));
        assert_eq!(parse_command("show history"), Some(OpenTab("sessions".into())));
        assert_eq!(parse_command("show sessions"), Some(OpenTab("sessions".into())));
        assert_eq!(parse_command("show profiles"), Some(OpenTab("profiles".into())));
        assert_none(&["open the pod bay doors", "scan the room", "disconnect the call", "the show was great", "daily bread"]);
    }


}
