use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HandsFree {
    Help,
    Numbers,
    ReadPage,
    Repeat,
    Page(u8),
    Progress,
    Next,
    Previous,
    Back,
    Cancel,
    Top,
    Bottom,
    Down,
    Up,
    FindSetting(String),
    Setting(crate::local_settings::SettingRequest),
    Pause,
    Resume,
}

impl HandsFree {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Help => "Hands-Free help",
            Self::Numbers => "List numbered pages",
            Self::ReadPage => "Read current page",
            Self::Repeat => "Repeat previous reply",
            Self::Page(_) => "Navigate to numbered page",
            Self::Progress => "Open Progress",
            Self::Next => "Next page",
            Self::Previous => "Previous page",
            Self::Back => "Go back",
            Self::Cancel => "Cancel pending review or dialog",
            Self::Top => "Scroll to top",
            Self::Bottom => "Scroll to bottom",
            Self::Down => "Scroll down",
            Self::Up => "Scroll up",
            Self::FindSetting(_) => "Find setting",
            Self::Setting(crate::local_settings::SettingRequest::Read(_)) => "Read local setting",
            Self::Setting(_) => "Change local setting",
            Self::Pause => "Pause Hands-Free",
            Self::Resume => "Resume Hands-Free",
        }
    }

    pub fn parse(phrase: &str) -> Option<Self> {
        let action = match phrase {
            "help" | "hands free help" | "hands-free help" | "voice help" | "what can i say" | "list commands" => Self::Help,
            "show numbers" | "list pages" | "read pages" | "show pages" => Self::Numbers,
            "where am i" | "read page" | "read this page" | "read screen" | "read this screen" => Self::ReadPage,
            "repeat" | "repeat that" | "say that again" | "repeat last reply" => Self::Repeat,
            "next page" | "next tab" => Self::Next,
            "previous page" | "previous tab" => Self::Previous,
            "go back" | "back" => Self::Back,
            "cancel" | "never mind" | "nevermind" => Self::Cancel,
            "scroll down" | "page down" => Self::Down,
            "scroll up" | "page up" => Self::Up,
            "scroll to top" | "scroll to the top" | "top of page" => Self::Top,
            "scroll to bottom" | "scroll to the bottom" | "bottom of page" => Self::Bottom,
            "pause hands free" | "pause hands-free" | "pause commands" => Self::Pause,
            "resume hands free" | "resume hands-free" | "resume commands" => Self::Resume,
            "open hands free" | "open hands-free" | "open hands free settings" | "open hands-free settings" | "open microphone" | "open voice settings" => Self::FindSetting("microphone".into()),
            "open spoken replies" | "open speech output" => Self::FindSetting("spoken replies".into()),
            "open local ai" | "open local a i" | "open voice hardware" => Self::FindSetting("local ai".into()),
            "open connection diagnostics" | "open diagnostics" => Self::FindSetting("connection diagnostics".into()),
            "open device care" => Self::FindSetting("device care".into()),
            "open data and updates" | "open backups" => Self::FindSetting("data updates".into()),
            "open general settings" => Self::FindSetting("general".into()),
            "open progress" | "show progress" | "show my progress" | "open achievement progress" => Self::Progress,
            "open progress settings" => Self::FindSetting("progress".into()),
            "open hud settings" => Self::FindSetting("dashboard hud".into()),
            "open local api" => Self::FindSetting("local api".into()),
            "open accessibility" | "open accessibility settings" => Self::FindSetting("accessibility".into()),
            "open session cards" | "open share cards" | "open session ratings" => Self::FindSetting("session cards".into()),
            "open profile settings" => Self::FindSetting("profiles themes".into()),
            _ => {
                // The pinned Base file-only acoustic fixture heard "find
                // setting GPU" as "fine setting GPU". This exact correction
                // only enters the existing bounded read-only navigation query;
                // the same-utterance addressed wake and command exclusions
                // still apply in the production local intent parser.
                if let Some(query) = phrase.strip_prefix("find setting ")
                    .or_else(|| phrase.strip_prefix("fine setting "))
                    .or_else(|| phrase.strip_prefix("fine-setting "))
                    .or_else(|| phrase.strip_prefix("find-setting "))
                    .or_else(|| phrase.strip_prefix("search settings for ")) {
                    if query.len() > 60 || query.trim().is_empty() || !query.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-')) || query.split_whitespace().any(|word|
                        matches!(word, "stop" | "start" | "confirm" | "cancel" | "heat" | "then" | "or")) {
                        return None;
                    }
                    return Some(Self::FindSetting(query.to_owned()));
                }
                if let Some(setting)=crate::local_settings::parse_local_setting(phrase) { return Some(Self::Setting(setting)); }
                let number = phrase.strip_prefix("page ").or_else(|| phrase.strip_prefix("open page "))
                    .or_else(|| phrase.strip_prefix("go to page "))?;
                let index = ["one", "two", "three", "four", "five", "six", "seven", "eight"]
                    .iter().position(|word| *word == number).map(|n| n as u8)
                    .or_else(|| match number.as_bytes() {
                        [n @ b'1'..=b'8'] => Some(*n - b'1'),
                        _ => None,
                    })?;
                Self::Page(index)
            }
        };
        Some(action)
    }
}


#[cfg(test)]
mod tests {
    use super::HandsFree;

    #[test]
    fn typed_settings_never_become_device_commands() {
        use crate::local_settings::{SettingId,SettingRequest,SettingValue};
        assert_eq!(HandsFree::parse("set atmosphere intensity to 150 percent"),Some(HandsFree::Setting(SettingRequest::Set{id:SettingId::Atmosphere,value:SettingValue::Percent(150)})));
        assert!(crate::practice("Puffco, set atmosphere intensity to 150 percent.","puffco").contains("HandsFree(Setting"));
        assert!(crate::practice("set atmosphere intensity to 150 percent.","puffco").contains("Missing wake"));
        assert!(HandsFree::parse("set chamber temperature to five fifty").is_none());
    }
    #[test]
    fn session_cards_navigation_replaces_removed_annotation_route() {
        assert_eq!(HandsFree::parse("open session cards"), Some(HandsFree::FindSetting("session cards".into())));
        assert_eq!(HandsFree::parse("open share cards"), Some(HandsFree::FindSetting("session cards".into())));
        assert_eq!(HandsFree::parse("open journal settings"), None);
    }

    #[test]
    fn fine_setting_is_only_an_exact_navigation_alias() {
        let expected = Some(HandsFree::FindSetting("gpu".into()));
        assert_eq!(HandsFree::parse("find setting gpu"), expected);
        assert_eq!(HandsFree::parse("fine setting gpu"), expected);
        assert_eq!(HandsFree::parse("fine-setting gpu"), expected);
        assert_eq!(HandsFree::parse("find-setting gpu"), expected);
        assert_eq!(HandsFree::parse("search settings for gpu"), expected);
        for invalid in ["fine gpu", "fine settings gpu", "fine setting",
            "fine setting start", "fine setting gpu then stop",
            "fine setting heat", "fine setting cancel", "fine setting gpu or confirm"] {
            assert_eq!(HandsFree::parse(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn actual_misheard_fine_setting_transcript_keeps_exact_wake_and_no_physical_route() {
        let expected = "Recognized HandsFree(FindSetting(\"gpu\")). Nothing executed.";
        assert_eq!(crate::practice("Puffco, find setting GPU.", "puffco"), expected);
        assert_eq!(crate::practice("Puffco, fine setting GPU.", "puffco"), expected);
        let no_wake = "Missing wake phrase. Say puffco first.";
        for invalid in ["Carta, fine setting GPU.", "fine setting GPU.",
            "Hey puppy, fine setting GPU."] {
            assert_eq!(crate::practice(invalid, "puffco"), no_wake, "{invalid}");
        }
        for invalid in ["Puffco, fine setting Start.", "Puffco, fine setting GPU then stop.",
            "Puffco, fine setting Heat.", "Puffco, fine setting GPU or confirm."] {
            assert_eq!(crate::practice(invalid, "puffco"), "Unrecognized. Try: puffco, battery.", "{invalid}");
        }
    }
}
