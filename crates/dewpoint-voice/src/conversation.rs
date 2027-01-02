use crate::whisper_live::{local_intent, LocalIntent};
use crate::{HandsFree as H, VoiceCommand as V, VoicePrefs, VoiceStatusQuery as Q};

const DESTINATIONS: &[(&str, &[&str])] = &[
    ("dashboard", &["home", "dashboard", "dash board", "control deck", "main screen"]),
    ("curves", &["curves", "heat curves", "curve studio", "heat curve studio", "curve editor"]),
    ("profiles", &["profiles", "pro files", "heat profiles", "flash profiles"]),
    ("lantern", &["lantern", "lights", "mood lights", "mood lighting"]),
    (
        "sessions",
        &[
            "history",
            "sessions",
            "recent sessions",
            "previous sessions",
            "session history",
            "session histories",
            "session log",
        ],
    ),
    ("achievements", &["achievements", "badges", "awards"]),
    ("settings", &["settings", "preferences", "set things", "set tings", "sittings"]),
    ("appearance", &["appearance", "appearance settings", "themes"]),
];

const TOPICS: &[(&str, &[&str])] = &[
    (
        "microphone",
        &["hands free", "hands-free", "voice", "voice control", "voice controls", "microphone", "mic"],
    ),
    ("spoken replies", &["spoken replies", "speech output", "voice replies"]),
    ("local ai", &["local ai", "local a i", "ai", "voice hardware", "gpu", "g p u"]),
    ("connection diagnostics", &["diagnostics", "connection diagnostics"]),
    ("session cards", &["session cards", "share cards", "session ratings"]),
    ("accessibility", &["accessibility"]),
    ("device care", &["device care"]),
    ("dashboard hud", &["hud settings", "overlay settings"]),
    ("data updates", &["backups", "updates", "data and updates"]),
];

fn without_prefix<'a>(text: &'a str, options: &[&str]) -> &'a str {
    options.iter().find_map(|prefix| text.strip_prefix(prefix)).unwrap_or(text)
}

fn without_suffix<'a>(text: &'a str, options: &[&str]) -> &'a str {
    options.iter().find_map(|suffix| text.strip_suffix(suffix)).unwrap_or(text)
}

fn polite_request(phrase: &str) -> &str {
    let body = without_prefix(
        phrase,
        &["could you ", "would you ", "can you ", "can we ", "could we ", "let's ", "lets "],
    );
    let body = without_prefix(body, &["please ", "just ", "kindly "]);
    without_suffix(body, &[" for me", " please", " real quick"])
}

fn close_word(word: &str, expected: &str) -> bool {
    word.len() >= 5
        && expected.len() >= 6
        && word.len().abs_diff(expected.len()) <= 1
        && word.as_bytes().first() == expected.as_bytes().first()
        && word.bytes().all(|ch| ch.is_ascii_lowercase())
        && strsim::osa_distance(word, expected) == 1
}

fn destination(request: &str) -> Option<V> {
    let rest = without_prefix(
        request,
        &[
            "take me back to ",
            "take me to ",
            "take me ",
            "bring me to ",
            "bring up ",
            "pull up ",
            "open up ",
            "open ",
            "go to ",
            "go back to ",
            "back to ",
            "go ",
            "jump to ",
            "switch over to ",
            "switch to ",
            "show me ",
            "show ",
            "let me see ",
            "find ",
            "can i see ",
            "could i see ",
            "i want to see ",
            "where do i change ",
            "where can i find ",
            "where are ",
            "where is ",
            "where's ",
            "how do i get to ",
            "what about ",
        ],
    );
    let explicit = rest != request;
    let target = without_prefix(rest, &["the ", "my "]);
    let name = without_suffix(target, &[" page", " tab", " menu"]);
    if let Some(number) = name.strip_prefix("page ") {
        let number = number.strip_prefix("number ").unwrap_or(number);
        return H::parse(&format!("page {number}"))
            .filter(|action| matches!(action, H::Page(_)))
            .map(V::HandsFree);
    }
    if let Some((page, _)) = DESTINATIONS.iter().find(|(_, names)| names.contains(&name)) {
        return Some(V::OpenTab((*page).into()));
    }
    if matches!(name, "hud" | "h u d" | "h.u.d" | "heads up display" | "overlay")
        || (explicit && name == "hood")
    {
        return Some(V::OpenHud);
    }
    let topic = name.strip_suffix(" settings").unwrap_or(name);
    if let Some((query, _)) = TOPICS.iter().find(|(_, names)| names.contains(&name) || names.contains(&topic))
    {
        return Some(V::HandsFree(H::FindSetting((*query).into())));
    }
    if !explicit {
        return None;
    }
    let mut candidates = DESTINATIONS
        .iter()
        .filter(|(_, names)| names.iter().any(|alias| !alias.contains(' ') && close_word(name, alias)));
    let (page, _) = candidates.next()?;
    candidates.next().is_none().then(|| V::OpenTab((*page).into()))
}

fn question(phrase: &str) -> Option<V> {
    let rest = without_prefix(
        phrase,
        &[
            "what is ",
            "what's ",
            "whats ",
            "how is ",
            "how's ",
            "hows ",
            "how about ",
            "what about ",
            "tell me ",
            "check ",
            "read ",
            "show me ",
            "show ",
            "is there any ",
        ],
    );
    let subject = without_prefix(rest, &["the ", "my ", "our "]);
    let subject = without_suffix(subject, &[" right now", " now", " at the moment"]);
    let subject = if subject == "time left" {
        "time remaining"
    } else {
        without_suffix(subject, &[" sitting at", " looking", " doing", " at", " left"])
    };
    let subject = without_suffix(subject, &[" level", " percentage", " status", " life"]);
    let query = match subject {
        "battery" | "charge" => Q::Battery,
        "temp" | "temperature" | "chamber temperature" => Q::Temperature,
        "active profile" | "current profile" => Q::Profile,
        "session" | "time remaining" => Q::Session,
        "device" | "connection" => Q::Device,
        _ if rest != phrase && close_word(subject, "battery") => Q::Battery,
        _ if rest != phrase && close_word(subject, "temperature") => Q::Temperature,
        _ => return None,
    };
    Some(V::ReadStatus(query))
}

pub(crate) fn navigation_or_query(command: &V) -> bool {
    matches!(
        command,
        V::OpenTab(_)
            | V::OpenHud
            | V::CloseHud
            | V::ReadStatus(_)
            | V::ShowScores
            | V::ShowShortcuts
            | V::ShowDailyChallenge
            | V::OpenLastSession
            | V::FilterHistory(_)
            | V::HandsFree(
                H::Help
                    | H::Numbers
                    | H::ReadPage
                    | H::Repeat
                    | H::Page(_)
                    | H::Progress
                    | H::Next
                    | H::Previous
                    | H::Back
                    | H::Up
                    | H::Down
                    | H::Top
                    | H::Bottom
                    | H::FindSetting(_)
                    | H::Setting(crate::local_settings::SettingRequest::Read(_))
            )
    )
}

pub(crate) fn request(phrase: &str) -> Option<V> {
    let request = polite_request(phrase);
    let action = match request {
        "what can you do"
        | "i need help"
        | "help me"
        | "help me out"
        | "show me what i can say"
        | "how do i use voice commands"
        | "voice commands"
        | "show me the commands"
        | "give me some examples"
        | "show commands"
        | "what are the commands" => H::Help,
        "what pages are there"
        | "show me the page numbers"
        | "show page numbers"
        | "list the pages"
        | "show me the pages"
        | "show me numbers" => H::Numbers,
        "read this to me"
        | "what screen am i on"
        | "what page am i on"
        | "read the current page"
        | "read the screen"
        | "what's on the screen"
        | "what is on this page" => H::ReadPage,
        "take me back" | "go back one page" | "back up a page" => H::Back,
        "next" | "go to the next page" | "next screen" | "go forward" => H::Next,
        "previous" | "go to the previous page" | "previous screen" => H::Previous,
        "go back to the top" | "scroll to the top of the page" | "go to the top" => H::Top,
        "go to the bottom" | "scroll to the bottom of the page" => H::Bottom,
        "what did you say" | "come again" | "repeat that for me" | "say it again" => H::Repeat,
        "forget it" | "cancel that" => H::Cancel,
        "find setting g p u" | "fine setting g p u" | "find sending gpu" | "fine sending gpu"
        | "fine sending g p u" | "find sending g p u" => H::FindSetting("gpu".into()),
        _ => {
            let scroll = without_suffix(request, &[" a bit", " a little", " a little bit"]);
            match scroll {
                "go up" | "scroll up" => return Some(V::HandsFree(H::Up)),
                "go down" | "scroll down" => return Some(V::HandsFree(H::Down)),
                _ => {}
            }
            let close = without_prefix(request, &["hide ", "close ", "dismiss ", "turn off "]);
            if close != request
                && matches!(
                    without_prefix(close, &["the ", "my "]),
                    "hud" | "hood" | "h.u.d" | "h u d" | "heads up display" | "overlay"
                )
            {
                return Some(V::CloseHud);
            }
            if request != phrase {
                if let Some(command) = H::parse(request).map(V::HandsFree).filter(navigation_or_query) {
                    return Some(command);
                }
            }
            return destination(request).or_else(|| question(request));
        }
    };
    Some(V::HandsFree(action))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Followup {
    Guide,
    Settings,
    Page,
    Status,
}

impl Followup {
    pub(crate) fn after(command: &V) -> Option<Self> {
        match command {
            V::HandsFree(H::Numbers | H::Help) => Some(Self::Guide),
            V::OpenTab(name) if name == "settings" => Some(Self::Settings),
            V::OpenTab(_) | V::HandsFree(H::Page(_)) => Some(Self::Page),
            V::ReadStatus(_) => Some(Self::Status),
            _ => None,
        }
    }

    pub(crate) fn window(self, prefs: &VoicePrefs) -> std::time::Duration {
        if self == Self::Status {
            std::time::Duration::from_secs(5)
        } else {
            prefs.phrase_window()
        }
    }

    pub(crate) fn reply(self, text: &str, prefs: &VoicePrefs) -> LocalIntent {
        use crate::whisper_live::{contains_quotation, local_followup_intent};
        if contains_quotation(text) || crate::parser::starts_with_builtin_wake(text) {
            return LocalIntent::NoWake;
        }
        let normalized = text.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
        if self == Self::Guide {
            let number = without_suffix(&normalized, &[", please", " please"]);
            if let Some(page @ H::Page(_)) = H::parse(&format!("page {number}")) {
                return LocalIntent::Ui(V::HandsFree(page));
            }
        }
        let body = without_prefix(&normalized, &["and ", "then "]);
        let LocalIntent::Ui(command) = local_followup_intent(body, prefs) else {
            return LocalIntent::NoWake;
        };
        let allowed = match &command {
            V::ReadStatus(_) => true,
            V::HandsFree(
                H::ReadPage
                | H::Repeat
                | H::Up
                | H::Down
                | H::Top
                | H::Bottom
                | H::Next
                | H::Previous
                | H::Back,
            ) => self != Self::Status,
            V::HandsFree(H::FindSetting(_)) => matches!(self, Self::Settings | Self::Guide),
            V::OpenTab(_) | V::HandsFree(H::Page(_) | H::Numbers | H::Help | H::Progress) => {
                self == Self::Guide
            }
            _ => false,
        };
        if allowed {
            LocalIntent::Ui(command)
        } else {
            LocalIntent::NoWake
        }
    }
}

pub fn recording_ui_request(text: &str, prefs: &VoicePrefs) -> Option<V> {
    if text.chars().count() > 1024 || crate::whisper_live::contains_quotation(text) {
        return None;
    }
    let mut recording = prefs.clone();
    recording.wake_enabled = false;
    match local_intent(text, &recording) {
        LocalIntent::Ui(
            command @ (V::MoveHud(_)
            | V::NudgeHud { .. }
            | V::ResetHudPosition
            | V::OpenHud
            | V::CloseHud
            | V::OpenTab(_)
            | V::ShowScores),
        ) => Some(command),
        _ => None,
    }
}

pub fn retry_hint(text: &str, prefs: &VoicePrefs) -> Option<String> {
    if text.is_empty() || text.chars().count() > 1024 {
        return None;
    }
    match local_intent(text, prefs) {
        LocalIntent::Unsupported if prefs.wake_enabled => {
            Some(format!("I missed that. Try “{}, show numbers”.", prefs.wake_word))
        }
        LocalIntent::Unsupported => Some("I missed that. Try “show numbers”.".into()),
        LocalIntent::NoWake
            if matches!(crate::whisper_live::local_followup_intent(text, prefs), LocalIntent::Ui(_)) =>
        {
            Some(format!("Say “{}” first, then your request.", prefs.wake_word))
        }
        _ => None,
    }
}

pub fn preview_request(text: &str, prefs: &VoicePrefs) -> String {
    if text.chars().count() > 1024 {
        return "Try a shorter request.".into();
    }
    let addressed = |body: &str| {
        if prefs.wake_enabled {
            format!("{}, {body}", prefs.wake_word)
        } else {
            body.to_owned()
        }
    };
    use crate::local_settings::{SettingRequest as R, SettingValue as Value};
    match local_intent(text, prefs) {
        LocalIntent::Ui(command) => match command {
            V::OpenTab(tab) if tab == "dashboard" => "Open Home".into(),
            V::OpenTab(tab) if tab == "lantern" => "Open Mood Lights".into(),
            V::OpenTab(tab) if tab == "sessions" => "Open Session History".into(),
            V::HandsFree(H::Setting(request)) => match request {
                R::Read(id) => format!("Read {}", id.label()),
                R::Adjust { id, delta } => format!("Adjust {} by {delta:+}%", id.label()),
                R::Set { id, value } => {
                    let name = match value {
                        Value::Bool(on) => if on { "on" } else { "off" }.to_owned(),
                        Value::Percent(n) => format!("{n}%"),
                        Value::Choice(i) => match id.kind() {
                            crate::local_settings::SettingKind::Choice(names) => {
                                names.get(i as usize).unwrap_or(&"").to_string()
                            }
                            _ => String::new(),
                        },
                    };
                    format!("Set {} to {name}", id.label())
                }
            },
            V::HandsFree(H::FindSetting(topic)) => format!("Find {topic} in Settings"),
            V::HandsFree(H::Page(index)) => format!("Open page {}", index + 1),
            _ => crate::command_label(&command),
        },
        LocalIntent::PhysicalReview(V::StartSession)
            if crate::whisper_live::start_evidence(text, prefs, &V::StartSession)
                != crate::VoiceStartEvidence::ExactLiteral =>
        {
            format!("Unclear start. Try “{}”.", addressed("start a dab"))
        }
        LocalIntent::PhysicalReview(command) => crate::command_label(&command),
        LocalIntent::ReviewDecision(crate::VoiceReviewDecision::ConfirmStart) => {
            "Confirm a pending start".into()
        }
        LocalIntent::ReviewDecision(_) => "Cancel a pending start".into(),
        LocalIntent::WakeOnly => "Wake word heard. Add an app request.".into(),
        LocalIntent::NoWake => {
            format!("Say “{}” first. Try “{}”.", prefs.wake_word, addressed("open settings"))
        }
        LocalIntent::Unsupported => {
            format!("Try one request at a time, like “{}”.", addressed("show numbers"))
        }
    }
}
